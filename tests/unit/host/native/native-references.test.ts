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
const raw = (query = '', limit = 40) => JSON.stringify({ target, query, limit })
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
  it('requires raw strict JSON, bounded safe query, target IDs and limit', () => {
    expect(parseNativeReferenceParams('references.list', raw('src', 1))).toEqual({ target, query: 'src', limit: 1 })
    for (const value of [raw('', 41), raw('', 0), raw('\n'), raw('x'.repeat(257)),
      raw().replace('"limit":40', '"limit":40,"limit":1'),
      raw().replace('"sessionId":null', '"sessionId":"../bad"').replace('"sessionPath":null', '"sessionPath":"/session"'),
      raw().replace('"selectionRevision":1', '"selectionRevision":1.0'),
      raw().replace('"query":""', '"query":"","extra":true')]) {
      expect(() => parseNativeReferenceParams('references.list', value)).toThrow()
    }
    expect(() => parseNativeReferenceParams('references.list', { target, query: '', limit: 1 })).toThrow()
    for (const path of ['../a', '/a', 'a\\b', '.git/index', 'a/./b', 'a\n.ts', 'https://host']) expect(isNativeReferencePath(path)).toBe(false)
  })
  it('uses local Git argv only; returns bounded deduplicated text and skips symlinks', async () => {
    const { service, owner, run, files } = setup('link.ts\0../outside.ts\0src/a.ts\0src/a.ts\0b.ts\0')
    const response = await service.list(owner, raw('', 1), guard)
    expect(response).toEqual({ target, query: '', entries: [{ path: 'src/a.ts', label: 'a.ts' }], truncated: true })
    expect(run.mock.calls[0][1]).toMatchObject({ executable: 'git', cwd, args: ['-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false',
      'ls-files', '--cached', '--others', '--exclude-standard', '-z'] })
    expect((files.realpath as ReturnType<typeof vi.fn>).mock.calls.flat()).not.toContain(resolve(cwd, 'link.ts'))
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
      const response = await service.list(owner, JSON.stringify({ target: { ...target, cwd: root }, query: '', limit: 40 }), guard)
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
  it('fails closed for changed cwd identity and stale owner guards', async () => {
    const { service, owner, run, replaceRoot } = setup()
    run.mockImplementationOnce(async (_id, _spec, chunk) => {
      chunk({ stream: 'stdout', text: 'a.ts\0' }); replaceRoot(); return closed
    })
    await expect(service.list(owner, raw(), guard)).rejects.toThrow()
    expect(() => service.list(owner, raw(), () => { throw new Error('stale') })).toThrow()
  })
  it('retirement and shutdown wait for actual runner close, and reject late results', async () => {
    const { service, owner, run } = setup()
    let finish!: (value: CommandResult) => void
    const closing = new Promise<CommandResult>(done => { finish = done })
    run.mockImplementationOnce(async () => closing)
    const listing = service.list(owner, raw(), guard)
    const rejected = expect(listing).rejects.toThrow()
    await vi.waitFor(() => expect(run).toHaveBeenCalledOnce())
    expect(service.hasPending()).toBe(true)
    expect(() => service.list(owner, raw(), guard)).toThrow()
    let stopped = false
    const shutdown = service.shutdown().then(() => { stopped = true })
    await Promise.resolve()
    expect(stopped).toBe(false)
    finish(closed)
    await rejected
    await shutdown
    expect(service.hasPending()).toBe(false)
  })
  it('retains unknown-close quarantine; a timeout alone supplies no receipt', async () => {
    const { service, owner } = setup('', { ...closed, timedOut: true, closeReceipt: undefined })
    await expect(service.list(owner, raw(), guard)).rejects.toThrow('closure unconfirmed')
    expect(service.hasPending()).toBe(true)
    await expect(service.shutdown()).rejects.toThrow('closure unconfirmed')
  })
  it('reports unsupported local Git and rejects truncated streams without returning an empty success', async () => {
    const failed = setup('', { ...closed, exitCode: 128 })
    await expect(failed.service.list(failed.owner, raw(), guard)).rejects.toMatchObject({ code: 'unsupported' })
    const partial = setup('a.ts')
    await expect(partial.service.list(partial.owner, raw(), guard)).rejects.toThrow()
    const timeout = setup('', { ...closed, timedOut: true })
    await expect(timeout.service.list(timeout.owner, raw(), guard)).rejects.toThrow()
    expect(timeout.service.hasPending()).toBe(false)
  })
})
