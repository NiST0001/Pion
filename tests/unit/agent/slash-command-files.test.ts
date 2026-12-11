import { mkdtemp, readFile, rm, stat, truncate, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'

const faults = vi.hoisted(() => ({ unlink: vi.fn(), close: vi.fn(), sync: vi.fn(), changelog: Buffer.alloc(2 * 1024 * 1024 + 1, 'x') }))
vi.mock('node:fs/promises', async (original) => {
  const actual = await original<typeof import('node:fs/promises')>()
  return { ...actual,
    readFile: (path: string, ...args: unknown[]) => path === '/mock-sdk/CHANGELOG.md'
      ? Promise.resolve(faults.changelog) : (actual.readFile as (...args: unknown[]) => unknown)(path, ...args),
    unlink: async (path: string) => { faults.unlink(); await actual.unlink(path) },
    open: async (...args: Parameters<typeof actual.open>) => {
      const handle = await actual.open(...args)
      return {
        writeFile: handle.writeFile.bind(handle),
        sync: async () => { faults.sync(); await handle.sync() },
        close: async () => { await handle.close(); faults.close() }
      }
    }
  }
})
vi.mock('../../../src/main/pi-runtime', () => ({ piPackageDir: () => '/mock-sdk' }))
vi.mock('@earendil-works/pi-coding-agent', () => ({
  VERSION: 'fixture',
  SessionManager: { inMemory: (cwd: string, options: { id: string }, entries: Array<{ id: string; parentId: string | null }>) => ({
    getHeader: () => ({ type: 'session', cwd, id: options.id }),
    getBranch: (leaf: string) => {
      const byId = new Map(entries.map(entry => [entry.id, entry]))
      const branch = []
      let entry = byId.get(leaf)
      while (entry) { branch.push(entry); entry = entry.parentId === null ? undefined : byId.get(entry.parentId) }
      return branch.reverse()
    }
  }) }
}))
import { publishSessionCommandExport, readPiChangelog, sessionCommandExportPath, sessionCommandJsonl, writeSessionCommandJsonl } from '../../../src/main/agent/slash-command-files'

const roots: string[] = []
async function root() { const dir = await mkdtemp(join(tmpdir(), 'pion-export-unit-')); roots.push(dir); return dir }
afterEach(async () => { vi.resetAllMocks(); await Promise.all(roots.splice(0).map(dir => rm(dir, { recursive: true, force: true }))) })

describe('command export with mock SDK and temporary scratch only', () => {
  it('publishes complete content with real no-replace and closes scratch descriptors', async () => {
    const destination = join(await root(), 'session.jsonl')
    const content = 'x'.repeat(1024 * 1024 + 1)
    await expect(publishSessionCommandExport(destination,
      path => writeSessionCommandJsonl(path, content, () => {}), () => {})).resolves.toBe(destination)
    expect(await readFile(destination, 'utf8')).toBe(content)
    expect(faults.close).toHaveBeenCalledTimes(2)
  })

  it('publishes a sparse scratch beyond the former 32 MiB ceiling without reading its body', async () => {
    const destination = join(await root(), 'session.html')
    const bytes = 32 * 1024 * 1024 + 1
    await expect(publishSessionCommandExport(destination, async path => {
      await writeFile(path, '')
      await truncate(path, bytes)
    }, () => {})).resolves.toBe(destination)
    expect((await stat(destination)).size).toBe(bytes)
  })

  it('reads a complete changelog beyond the former text ceiling', async () => {
    const result = await readPiChangelog(() => {})
    expect(result.markdown.length).toBe(faults.changelog.length)
  })

  it('preserves a destination appearing while the producer runs', async () => {
    const destination = join(await root(), 'session.html')
    await expect(publishSessionCommandExport(destination, async path => {
      await writeFile(path, 'export')
      await writeFile(destination, 'user file')
    }, () => {})).rejects.toThrow('目标文件已存在，未覆盖')
    expect(await readFile(destination, 'utf8')).toBe('user file')
  })

  it('keeps successful publication with a cleanup warning', async () => {
    const destination = join(await root(), 'session.html')
    const warning = vi.fn()
    faults.unlink.mockImplementationOnce(() => { throw new Error('cleanup failed') })
    await expect(publishSessionCommandExport(destination, path => writeFile(path, 'complete'), () => {}, warning)).resolves.toBe(destination)
    expect(await readFile(destination, 'utf8')).toBe('complete')
    expect(warning).toHaveBeenCalledWith(expect.stringContaining('已导出到'))
    expect(warning).toHaveBeenCalledWith(expect.stringContaining('cleanup failed'))
  })

  it('waits for the original producer and preserves its ordinary failure', async () => {
    const destination = join(await root(), 'session.html')
    let reject!: (reason: Error) => void
    const produce = vi.fn(() => new Promise<void>((_, fail) => { reject = fail }))
    const result = publishSessionCommandExport(destination, produce, () => {})
    const observed = result.catch(error => error)
    await vi.waitFor(() => expect(produce).toHaveBeenCalledOnce())
    reject(new Error('producer failed'))
    expect(await observed).toMatchObject({ message: expect.stringContaining('producer failed') })
    await expect(publishSessionCommandExport(destination, path => writeFile(path, 'retry'), () => {})).resolves.toBe(destination)
  })

  it('returns close failure for this attempt and permits a fresh export', async () => {
    const destination = join(await root(), 'session.html')
    faults.close.mockImplementationOnce(() => { throw new Error('reported close error') })
    await expect(publishSessionCommandExport(destination, path => writeFile(path, 'first'), () => {})).rejects.toThrow('reported close error')
    await expect(publishSessionCommandExport(destination, path => writeFile(path, 'retry'), () => {})).resolves.toBe(destination)
  })

  it('accepts paths and JSONL lines beyond former artificial character and byte limits', async () => {
    const cwd = await root()
    expect(sessionCommandExportPath(cwd, `${'x'.repeat(5000)}.html`)).toContain('x'.repeat(5000))
    const entry = { type: 'custom', id: 'id'.repeat(200), parentId: null, timestamp: 'fixture', data: 'x'.repeat(1024 * 1024 + 1) }
    const result = sessionCommandJsonl(cwd, 'fixture', { entries: [entry] as never, leafId: entry.id })
    expect(JSON.parse(result.trim().split('\n')[1]).data).toBe(entry.data)
  })

  it('accepts more than the former entry count through mock SDK serialization', async () => {
    const entries = Array.from({ length: 100001 }, (_, i) => ({ type: 'custom', id: String(i), parentId: i ? String(i - 1) : null, timestamp: 'fixture' }))
    const result = sessionCommandJsonl(await root(), 'fixture', { entries: entries as never, leafId: '100000' })
    expect(result.trim().split('\n')).toHaveLength(100002)
  })
})
