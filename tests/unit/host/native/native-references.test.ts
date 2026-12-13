import { basename, join, resolve } from 'node:path'
import { mkdtemp, writeFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { execFileSync } from 'node:child_process'
import { CommandRunner } from '../../../../src/main/command-runner'
import { describe, expect, it, vi } from 'vitest'
import { NativeReferenceService, type NativeReferenceFiles, type NativeReferenceRunner } from '../../../../src/host/native/media/references'
import { isNativeReferencePath, parseNativeReferenceParams } from '../../../../src/shared/desktop-protocol/native-references'
import type { CommandResult } from '../../../../src/main/command-runner'

const cwd = resolve('/native-reference-project')
const target = { cwd, sessionPath: null, sessionId: null, selectionRevision: 1 }
const params = (query = '', limit = 40) => ({ target, query, limit })
const raw = (query = '', limit = 40) => JSON.stringify(params(query, limit))
const guard = () => undefined
const closed: CommandResult = { exitCode: 0, cancelled: false, timedOut: false, durationMs: 1,
  closeReceipt: { version: 1, boundary: 'child-and-stdio-closed' } }
function setup(output = 'src/a.ts\0b.ts\0src/a.ts\0', result = closed) {
  const owner = {}
  let rootInode = 1n
  const files: NativeReferenceFiles = {
    realpath: vi.fn(async path => path),
    lstat: vi.fn(async path => ({ dev: 1n, ino: path === cwd ? rootInode : 2n, size: 0n, mtimeNs: 1n, ctimeNs: 1n,
      isDirectory: () => !/\.ts$/.test(path), isFile: () => /\.ts$/.test(path),
      isSymbolicLink: () => basename(path) === 'link.ts' }))
  }
  const run = vi.fn<NativeReferenceRunner['run']>(async (_id, _spec, chunk) => {
    chunk({ stream: 'stdout', text: output })
    return result
  })
  const service = new NativeReferenceService(owner, { run }, files)
  return { owner, files, run, service, replaceRoot: () => { rootInode++ } }
}

describe('native project filename candidates', () => {
  it('requires raw strict JSON, query format, target IDs and positive limit', () => {
    expect(parseNativeReferenceParams('references.list', raw('src', 1))).toEqual({ target, query: 'src', limit: 1 })
    expect(parseNativeReferenceParams('references.list', raw('x'.repeat(257), 41)).limit).toBe(41)
    expect(parseNativeReferenceParams('references.list', raw('\n\0界😀', 41)).query).toBe('\n\0界😀')
    for (const value of [raw('', 0), raw().replace('"limit":40', '"limit":40,"limit":1')]) {
      expect(() => parseNativeReferenceParams('references.list', value)).toThrow()
    }
    expect(() => parseNativeReferenceParams('references.list', { target, query: '', limit: 1 })).toThrow()
    for (const path of ['../a', '/a', 'a/./b', 'a\0.ts', 'https://host']) expect(isNativeReferencePath(path)).toBe(false)
    for (const path of ['a\\b', '.git/index', 'a\n.ts']) expect(isNativeReferencePath(path)).toBe(true)
  })
  it('uses local Git argv only and follows candidate symlinks without repeated source proof', async () => {
    const { service, owner, run, files } = setup('link.ts\0../outside.ts\0src/a.ts\0src/a.ts\0b.ts\0')
    const response = await service.list(owner, params('', 1), guard)
    expect(response).toEqual({ target, query: '', entries: [{ path: 'link.ts', label: 'link.ts' }], truncated: true })
    expect(run.mock.calls[0][1]).toMatchObject({ executable: 'git', cwd, args: ['-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false',
      'ls-files', '--cached', '--others', '--exclude-standard', '-z'] })
    expect((files.realpath as ReturnType<typeof vi.fn>).mock.calls.flat()).toContain(resolve(cwd, 'link.ts'))
    expect(files.lstat).toHaveBeenCalledTimes(2)
    expect(files.lstat).toHaveBeenCalledWith(resolve(cwd, 'link.ts'))
    await service.shutdown()
  })
  it('uses actual Git argv and preserves raw NUL separators through CommandRunner until real close', async () => {
    const root = await mkdtemp(join(tmpdir(), 'p3-reference-'))
    const runner = new CommandRunner()
    const owner = {}
    const run = vi.fn<NativeReferenceRunner['run']>((id, spec, chunk) => runner.run(id, spec, chunk))
    const service = new NativeReferenceService(owner, { run })
    try {
      execFileSync('git', ['init', '--quiet', root], { env: { ...process.env, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null' } })
      await writeFile(join(root, 'a.ts'), 'PRIVATE_CONTENT_NEVER_READ')
      await writeFile(join(root, 'space name.ts'), 'OTHER_PRIVATE_CONTENT')
      const response = await service.list(owner, { target: { ...target, cwd: root }, query: '', limit: 40 }, guard)
      expect(response.entries.map(entry => entry.path)).toEqual(['a.ts', 'space name.ts'])
      expect(JSON.stringify(response)).not.toContain('PRIVATE_CONTENT')
      expect(run.mock.calls[0][1].args).toEqual(['-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false',
        'ls-files', '--cached', '--others', '--exclude-standard', '-z'])
      expect(service.hasPending()).toBe(false)
    } finally {
      await service.shutdown()
      await rm(root, { recursive: true, force: true })
    }
  })
  it('keeps ordinary listing independent from repeated cwd stamps and honors stale owner guards', async () => {
    const { service, owner, run, replaceRoot } = setup()
    run.mockImplementationOnce(async (_id, _spec, chunk) => {
      chunk({ stream: 'stdout', text: 'a.ts\0' }); replaceRoot(); return closed
    })
    await expect(service.list(owner, params(), guard)).resolves.toMatchObject({ entries: [{ path: 'a.ts', label: 'a.ts' }] })
    expect(() => service.list(owner, params(), () => { throw new Error('stale') })).toThrow()
  })
  it('retirement and shutdown wait for actual runner close, and reject late results', async () => {
    const { service, owner, run } = setup()
    let finish!: (value: CommandResult) => void
    const closing = new Promise<CommandResult>(done => { finish = done })
    run.mockImplementationOnce(async () => closing)
    const listing = service.list(owner, params(), guard)
    const rejected = expect(listing).rejects.toThrow()
    await vi.waitFor(() => expect(run).toHaveBeenCalledOnce())
    expect(service.hasPending()).toBe(true)
    await expect(service.list(owner, params(), guard)).resolves.toMatchObject({ target })
    expect(run).toHaveBeenCalledTimes(2)
    let stopped = false
    const shutdown = service.shutdown().then(() => { stopped = true })
    await Promise.resolve()
    expect(stopped).toBe(false)
    finish(closed)
    await rejected
    await shutdown
    expect(service.hasPending()).toBe(false)
  })
  it.each(['receipt', 'rejection'])('releases a returned runner failure for explicit retry (%s)', async kind => {
    const { service, owner, run } = setup('', { ...closed, timedOut: true, closeReceipt: undefined })
    if (kind === 'rejection') run.mockRejectedValueOnce(new Error('runner failed'))
    await expect(service.list(owner, params(), guard)).rejects.toThrow(kind === 'receipt' ? 'closure unconfirmed' : 'command failed')
    expect(service.hasPending()).toBe(false)
    run.mockResolvedValueOnce(closed)
    await expect(service.list(owner, params(), guard)).resolves.toMatchObject({ entries: [] })
    await expect(service.shutdown()).resolves.toBeUndefined()
  })
  it('reports unsupported local Git and rejects truncated streams without returning an empty success', async () => {
    const failed = setup('', { ...closed, exitCode: 128 })
    await expect(failed.service.list(failed.owner, params(), guard)).rejects.toMatchObject({ code: 'unsupported' })
    const partial = setup('a.ts')
    await expect(partial.service.list(partial.owner, params(), guard)).rejects.toThrow()
    const timeout = setup('', { ...closed, timedOut: true })
    await expect(timeout.service.list(timeout.owner, params(), guard)).rejects.toThrow()
    expect(timeout.service.hasPending()).toBe(false)
  })
})
