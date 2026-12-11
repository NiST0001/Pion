import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { existsSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'

const mocks = {
  userData: '',
  git: vi.fn<(cwd: string, args: string[]) => Promise<Buffer>>(),
  publish: vi.fn<(file: string, value: unknown) => Promise<void>>()
}
let ProjectStore: typeof import('../../../src/main/projects').ProjectStore
let canonicalProjectCwd: typeof import('../../../src/main/git').canonicalProjectCwd
let publishJson: typeof import('../../../src/main/atomic-json-file').writeAtomicJson
import type { ProjectMeta } from '../../../src/shared/types'

let temporary: string
let root: string
let branch: string
let ordinary: string
let registered: Set<string>
const meta = (cwd: string, name = basename(cwd), addedAt = 1, lastUsedAt = 2): ProjectMeta => ({ cwd, name, addedAt, lastUsedAt })
const disk = () => readFileSync(join(mocks.userData, 'projects.json'), 'utf8')
const seed = (projects: ProjectMeta[]) => writeFileSync(join(mocks.userData, 'projects.json'), JSON.stringify({ projects }))

describe('project store scoped dependencies', () => {
// Load private module instances only while these non-hoisted mocks are active.
// Other suites in the coverage isolate retain their own Git imports.
beforeAll(async () => {
  vi.resetModules()
  ;({ writeAtomicJson: publishJson } = await vi.importActual<typeof import('../../../src/main/atomic-json-file')>('../../../src/main/atomic-json-file'))
  vi.doMock('../../../src/main/atomic-json-file', async (importOriginal) => ({
    ...await importOriginal<typeof import('../../../src/main/atomic-json-file')>(), writeAtomicJson: mocks.publish
  }))
  vi.doMock('../../../src/main/git/process', async (importOriginal) => ({
    ...await importOriginal<typeof import('../../../src/main/git/process')>(), runGitBuffer: mocks.git
  }))
  try {
    ;({ ProjectStore } = await import('../../../src/main/projects'))
    ;({ canonicalProjectCwd } = await import('../../../src/main/git'))
  } finally {
    vi.doUnmock('../../../src/main/git/process')
    vi.doUnmock('../../../src/main/atomic-json-file')
    vi.resetModules()
  }
})
afterAll(() => {
  vi.doUnmock('../../../src/main/atomic-json-file')
  vi.doUnmock('../../../src/main/git/process')
  vi.resetModules()
})

beforeEach(() => {
  temporary = mkdtempSync(join(tmpdir(), 'pion-projects-'))
  mocks.userData = join(temporary, 'user-data')
  root = join(temporary, 'main-repository')
  // External worktree, unrelated to Pion's directory naming convention.
  branch = join(temporary, 'elsewhere', 'feature')
  ordinary = join(temporary, '.pion-worktrees', 'ordinary')
  for (const path of [mocks.userData, root, branch, ordinary]) mkdirSync(path, { recursive: true })
  registered = new Set([root, branch])
  mocks.publish.mockReset().mockImplementation((file, value) => publishJson(file, value))
  mocks.git.mockReset()
  mocks.git.mockImplementation(async (cwd, args) => {
    if (!registered.has(cwd)) throw new Error('not a repository')
    if (args[0] === 'worktree') return Buffer.from(`worktree ${root}\0HEAD ${'a'.repeat(40)}\0branch refs/heads/main\0\0worktree ${branch}\0HEAD ${'b'.repeat(40)}\0branch refs/heads/feature\0\0`)
    throw new Error('unexpected Git command')
  })
})
afterEach(() => rmSync(temporary, { recursive: true, force: true }))

describe('injected project storage', () => {
  it('restores the most recent usable exact registration without rewriting or grouping worktrees', async () => {
    seed([meta(root, 'Main', 1, 2), meta(branch, 'Feature', 3, 4), meta(join(temporary, 'missing'), 'Missing', 5, 6)])
    const before = disk()
    expect(await new ProjectStore(mocks.userData).lastAvailableCwd()).toBe(branch)
    expect(mocks.git).not.toHaveBeenCalled()
    expect(mocks.publish).not.toHaveBeenCalled()
    expect(disk()).toBe(before)
  })

  it('captures each supplied userData directory at construction and initializes only on missing files', async () => {
    const firstDir = mocks.userData
    const secondDir = join(temporary, 'other-user-data')
    mkdirSync(secondDir)
    const first = new ProjectStore(mocks.userData)
    mocks.userData = secondDir
    const second = new ProjectStore(mocks.userData)

    expect(await first.list()).toEqual([])
    expect(await second.list()).toEqual([])
    expect(existsSync(join(firstDir, 'projects.json'))).toBe(false)
    expect(existsSync(join(secondDir, 'projects.json'))).toBe(false)
    await first.touch(root)
    await second.touch(ordinary)
    expect(JSON.parse(readFileSync(join(firstDir, 'projects.json'), 'utf8')).projects).toEqual([
      expect.objectContaining({ cwd: root })
    ])
    expect(JSON.parse(readFileSync(join(secondDir, 'projects.json'), 'utf8')).projects).toEqual([
      expect.objectContaining({ cwd: ordinary })
    ])
    expect(mocks.publish.mock.calls.map(([file]) => file)).toEqual([
      join(firstDir, 'projects.json'), join(secondDir, 'projects.json')
    ])
    await Promise.all([first.shutdown(), second.shutdown()])
  })
})

describe('canonical project registration', () => {
  it('registers main once while preserving worktree cwd as an execution concern', async () => {
    const store = new ProjectStore(mocks.userData)
    await store.touchCanonical(branch)
    await store.touchCanonical(root)
    expect(await store.list()).toHaveLength(1)
    expect((await store.list())[0]).toMatchObject({ cwd: root, name: basename(root) })
    expect(await canonicalProjectCwd(branch)).toBe(root)
    expect(mocks.git).not.toHaveBeenCalledWith(branch, ['rev-parse', '--show-toplevel'])
    expect(mocks.git).toHaveBeenCalledWith(branch, ['worktree', 'list', '--porcelain', '-z'])
    expect(await store.listGrouped()).toEqual(await store.list())
  })

  it('projects historical duplicates without rewriting metadata and keeps main name/order', async () => {
    seed([meta(branch, 'feature', 5, 40), meta(ordinary), meta(root, 'My custom project', 10, 20)])
    const before = disk()
    const store = new ProjectStore(mocks.userData)
    expect(await store.listGrouped()).toEqual([
      meta(ordinary), meta(root, 'My custom project', 5, 40)
    ])
    expect(disk()).toBe(before)
    expect(await store.list()).toHaveLength(3)
  })

  it('touching an old worktree-only entry retains its position and leaves its original record intact', async () => {
    const alias = meta(branch, 'feature', 5, 40)
    seed([alias, meta(ordinary)])
    const store = new ProjectStore(mocks.userData)
    await store.touchCanonical(branch)
    expect(await store.list()).toContainEqual(alias)
    expect(await store.listGrouped()).toEqual([
      expect.objectContaining({ cwd: root, name: basename(root), addedAt: 5 }), meta(ordinary)
    ])
  })

  it('uses main basename when the only historical record is a worktree', async () => {
    seed([meta(branch, 'feature')])
    const before = disk()
    expect(await new ProjectStore(mocks.userData).listGrouped()).toEqual([meta(root)])
    expect(disk()).toBe(before)
  })

  it('removes hidden registered aliases only on explicit removal, without removing files', async () => {
    const records = [meta(branch), meta(root), meta(ordinary)]
    seed(records)
    const store = new ProjectStore(mocks.userData)
    expect(await store.listGrouped()).toEqual([meta(root), meta(ordinary)])
    expect(JSON.parse(disk())).toEqual({ projects: records })
    await store.removeCanonical(root)
    expect(await store.listGrouped()).toEqual([meta(ordinary)])
    expect(JSON.parse(disk())).toEqual({ projects: [meta(ordinary)] })
    expect([root, branch, ordinary].every(existsSync)).toBe(true)
    expect(await canonicalProjectCwd(branch)).toBe(root)
    await store.removeCanonical(ordinary)
    expect(await store.listGrouped()).toEqual([])
  })

  it('explicitly removing a worktree removes its main and hidden list aliases', async () => {
    seed([meta(branch), meta(root), meta(ordinary)])
    const store = new ProjectStore(mocks.userData)
    await store.removeCanonical(branch)
    expect(await store.list()).toEqual([meta(ordinary)])
  })

  it('keeps a live worktree independent if its registered main directory is missing', async () => {
    rmSync(root, { recursive: true })
    seed([meta(branch)])
    const before = disk()
    expect(await new ProjectStore(mocks.userData).listGrouped()).toEqual([meta(branch)])
    expect(disk()).toBe(before)
  })

  it('preserves unavailable/deleted Git records and ordinary names without heuristic folding', async () => {
    seed([meta(root, 'custom'), meta(branch), meta(ordinary)])
    registered.delete(branch)
    rmSync(branch, { recursive: true })
    const before = disk()
    expect(await new ProjectStore(mocks.userData).listGrouped()).toEqual([meta(root, 'custom'), meta(branch), meta(ordinary)])
    expect(disk()).toBe(before)
    expect(await canonicalProjectCwd(ordinary)).toBe(ordinary)
    mocks.git.mockRejectedValue(new Error('Git unavailable'))
    expect(await canonicalProjectCwd(root)).toBe(root)
    expect(await new ProjectStore(mocks.userData).listGrouped()).toHaveLength(3)
  })

  it('does not fold a subdirectory that Git reports inside a registered worktree', async () => {
    const nested = join(branch, 'src')
    mkdirSync(nested)
    registered.add(nested)
    mocks.git.mockImplementation(async () => Buffer.from(`worktree ${root}\0HEAD ${'a'.repeat(40)}\0branch refs/heads/main\0\0worktree ${branch}\0HEAD ${'b'.repeat(40)}\0branch refs/heads/feature\0\0`))
    expect(await canonicalProjectCwd(nested)).toBe(nested)
  })

  it('serializes delayed registration, removal and later registration without replaying stale writes', async () => {
    const normal = mocks.git.getMockImplementation()!
    let release!: () => void
    const delayed = new Promise<void>((resolve) => { release = resolve })
    let first = true
    mocks.git.mockImplementation(async (cwd, args) => {
      if (first) { first = false; await delayed }
      return normal(cwd, args)
    })
    const store = new ProjectStore(mocks.userData)
    const add = store.touchCanonical(branch)
    const remove = store.removeCanonical(root)
    const later = store.touchCanonical(ordinary)
    const projection = store.listGrouped()
    release()
    await Promise.all([add, remove, later])
    expect(await projection).toEqual([])
    expect(await store.list()).toEqual([expect.objectContaining({ cwd: ordinary })])
  })

  it('keeps one committed snapshot when a mutation arrives during Git lookup', async () => {
    seed([meta(root)])
    const normal = mocks.git.getMockImplementation()!
    let release!: () => void
    let entered!: () => void
    const delayed = new Promise<void>((resolve) => { release = resolve })
    const started = new Promise<void>((resolve) => { entered = resolve })
    let first = true
    mocks.git.mockImplementation(async (cwd, args) => {
      if (first) { first = false; entered(); await delayed }
      return normal(cwd, args)
    })
    const store = new ProjectStore(mocks.userData)
    const projection = store.listGrouped()
    await started
    await store.touch(ordinary)
    release()
    expect(await projection).toEqual([meta(root)])
    expect(mocks.git.mock.calls.filter(([cwd]) => cwd === root)).toHaveLength(1)
    expect(await store.list()).toEqual([meta(root), expect.objectContaining({ cwd: ordinary })])
  })
})

describe('committed project display reads', () => {
  it('returns committed records during a held atomic publication and still drains the write', async () => {
    seed([meta(root)])
    const store = new ProjectStore(mocks.userData)
    await store.list()
    let release!: () => void
    let entered!: () => void
    const held = new Promise<void>(resolve => { release = resolve })
    const started = new Promise<void>(resolve => { entered = resolve })
    mocks.publish.mockImplementation(async (file, value) => { entered(); await held; await publishJson(file, value) })
    const write = store.touch(ordinary)
    await started
    try {
      expect(await store.list()).toEqual([meta(root)])
      expect(await store.listGrouped()).toEqual([meta(root)])
      let closed = false
      const shutdown = store.shutdown().then(() => { closed = true })
      await Promise.resolve()
      expect(closed).toBe(false)
      release()
      await Promise.all([write, shutdown])
      expect(JSON.parse(disk()).projects).toHaveLength(2)
    } finally { release(); await write }
  })

  it('starts independent owners together and shares same-cwd lookups only while pending', async () => {
    const paths = Array.from({ length: 6 }, (_, index) => join(temporary, `project-${index}`))
    seed(paths.map(cwd => meta(cwd)))
    const store = new ProjectStore(mocks.userData)
    let release!: () => void
    const held = new Promise<void>(resolve => { release = resolve })
    mocks.git.mockImplementation(async cwd => { await held; return Buffer.from(`worktree ${cwd}\0HEAD ${'a'.repeat(40)}\0branch refs/heads/main\0\0`) })
    const first = store.listGrouped()
    const second = store.listGrouped()
    try {
      await vi.waitFor(() => expect(mocks.git).toHaveBeenCalledTimes(paths.length))
      release()
      expect(await first).toEqual(paths.map(cwd => meta(cwd)))
      expect(await second).toEqual(await first)
      await store.listGrouped()
      expect(mocks.git).toHaveBeenCalledTimes(paths.length * 2)
    } finally { release(); await Promise.all([first, second]) }
  })
})

describe('project persistence failures', () => {
  it.each(['{broken', '{"projects":{}}', '{"projects":[{"cwd":"/project"}]}'])('preserves unreadable metadata: %s', async (raw) => {
    writeFileSync(join(mocks.userData, 'projects.json'), raw)
    const store = new ProjectStore(mocks.userData)
    await expect(store.list()).rejects.toThrow()
    await expect(store.touchCanonical(root)).rejects.toThrow()
    await expect(store.removeCanonical(root)).rejects.toThrow()
    expect(disk()).toBe(raw)
    expect(mocks.publish).not.toHaveBeenCalled()
  })

  it('rejects non-missing read errors instead of initializing an empty list', async () => {
    const path = join(mocks.userData, 'projects.json')
    mkdirSync(path)
    writeFileSync(join(path, 'preserved'), 'original')
    const store = new ProjectStore(mocks.userData)
    await expect(store.list()).rejects.toThrow()
    await expect(store.touch(root)).rejects.toThrow()
    expect(readFileSync(join(path, 'preserved'), 'utf8')).toBe('original')
    expect(mocks.publish).not.toHaveBeenCalled()
  })

  it('reports publication failures, retaining old cache, source records and grouping', async () => {
    const records = [meta(branch, 'feature', 5, 40), meta(root, 'custom', 10, 20), meta(ordinary)]
    seed(records)
    const before = disk()
    const store = new ProjectStore(mocks.userData)
    expect(await store.list()).toEqual(records)
    const failure = new Error('controlled publication failure')
    mocks.publish.mockRejectedValueOnce(failure)
    await expect(store.removeCanonical(root)).rejects.toBe(failure)
    expect(await store.list()).toEqual(records)
    expect(await store.listGrouped()).toEqual([meta(root, 'custom', 5, 40), meta(ordinary)])
    expect(disk()).toBe(before)
    await store.touchCanonical(ordinary)
    expect(JSON.parse(disk()).projects.slice(0, 2)).toEqual(records.slice(0, 2))
    const detached = await store.list()
    detached[0].name = 'external mutation'
    expect((await store.list())[0].name).toBe('feature')
  })

  it('shares the canonical mutation queue with direct writes and drains accepted operations on shutdown', async () => {
    seed([meta(branch), meta(ordinary)])
    const before = disk()
    const store = new ProjectStore(mocks.userData)
    let release!: () => void
    let entered!: () => void
    const blocked = new Promise<void>((resolve) => { release = resolve })
    const started = new Promise<void>((resolve) => { entered = resolve })
    mocks.publish.mockImplementationOnce(async (file, value) => {
      entered()
      await blocked
      await publishJson(file, value)
    })
    const first = store.touch(root)
    await started
    const second = store.removeCanonical(branch)
    const third = store.touch(ordinary)
    const projection = store.listGrouped()
    let drained = false
    const shutdown = store.shutdown().then(() => { drained = true })
    await expect(store.touch(root)).rejects.toThrow('closed')
    await expect(store.list()).rejects.toThrow('closed')
    expect(mocks.publish).toHaveBeenCalledTimes(1)
    expect(disk()).toBe(before)
    expect(drained).toBe(false)
    release()
    await Promise.all([first, second, third, shutdown])
    expect(await projection).toEqual([meta(root), meta(ordinary)])
    expect(JSON.parse(disk()).projects).toEqual([expect.objectContaining({ cwd: ordinary })])
    expect(drained).toBe(true)
  })
})

})

// Evaluate the actual push function in isolation; no Electron application,
// user configuration, backend, or Git process is started by this harness.
describe('project dependency cleanup', () => {
  it('leaves later process imports real, including their default export', async () => {
    const actual = await vi.importActual<typeof import('node:child_process')>('node:child_process')
    const later = await import('node:child_process')
    expect(later.execFile).toBe(actual.execFile)
    expect(later.default.execFile).toBe(actual.execFile)
    expect(later.spawn).toBe(actual.spawn)
    const actualGitProcess = await vi.importActual<typeof import('../../../src/main/git/process')>('../../../src/main/git/process')
    const laterGitProcess = await import('../../../src/main/git/process')
    expect(laterGitProcess.runGitBuffer).toBe(actualGitProcess.runGitBuffer)
    expect(laterGitProcess.runGitBuffer).not.toBe(mocks.git)
    const git = await import('../../../src/main/git')
    expect(git.canonicalProjectCwd).not.toBe(canonicalProjectCwd)
  })
})
