import { constants, realpathSync } from 'node:fs'
import { mkdir, mkdtemp, readFile, readdir, rename, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, isAbsolute, join, resolve, sep, win32 } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  IMAGE_GENERATION_TOOL_NAME, resolveCodexImageRequestQuality, resolveCodexImageRequestSize,
  validateImageReferencePaths
} from '../../../src/shared/image-generation'
import type { ToolPermissionRules } from '../../../src/shared/types'

vi.mock('node:fs/promises', async (original) => {
  const actual = await original<typeof import('node:fs/promises')>()
  return { ...actual, readFile: vi.fn(actual.readFile), rename: vi.fn(actual.rename) }
})

const testUserData = { dir: '' }
vi.mock('electron', () => ({
  app: {
    getPath: () => testUserData.dir,
    on: () => undefined
  }
}))

const {
  ToolPermissionStore, toolPermissionExtensionSource, TOOL_PERMISSION_MARKER, RUN_CHECKPOINT_MARKER
} = await import('../../../src/main/tool-permissions')
const { parseToolPermissionMetadata } = await import('../../../src/main/agent/tool-permission-request')

const roots: string[] = []

afterEach(async () => {
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })))
})

async function storeWith(rules: Record<string, unknown>): Promise<InstanceType<typeof ToolPermissionStore>> {
  const root = await mkdtemp(join(tmpdir(), 'pion-perm-'))
  roots.push(root)
  testUserData.dir = root
  const store = new ToolPermissionStore(() => testUserData.dir)
  await writeFile(join(root, 'pion-tool-permissions.json'), JSON.stringify({ version: 1, projects: rules }), 'utf8')
  return store
}

function legacyWorktreeMetadata(project: string, worktree: string, common = join(project, '.git')) {
  const entry = join(common, 'worktrees', basename(worktree))
  const files: Record<string, string> = {
    [join(worktree, '.git')]: `gitdir: ${entry}\n`,
    [join(entry, 'commondir')]: '../..\n',
    [join(entry, 'gitdir')]: `${join(worktree, '.git')}\n`
  }
  return { entry, files }
}

describe('tool permission policy resolution', () => {
  it('distinguishes default, longest-prefix and exact policy; resets only the same local receipt', async () => {
    const store = await storeWith({})
    const parent = join(testUserData.dir, 'project')
    const cwd = join(parent, 'src')
    const guard = () => {}
    expect(await store.readPolicySource(cwd, guard)).toMatchObject({ source: 'default', sourceCwd: null })
    await store.setPolicy(parent, { shell: 'deny' })
    const inherited = await store.readPolicySource(cwd, guard)
    expect(inherited).toMatchObject({ source: 'inherited', sourceCwd: parent, policyRoot: cwd, rules: { shell: 'deny' } })
    const bytes = await readFile(store.filePath, 'utf8')
    await expect(store.setNativePolicy(cwd, null, inherited.revision, guard)).rejects.toThrow('本地规则')
    expect(await readFile(store.filePath, 'utf8')).toBe(bytes)
    const local = await store.setNativePolicy(cwd, { write: 'ask' }, inherited.revision, guard)
    expect(local).toMatchObject({ source: 'local', sourceCwd: cwd, rules: { shell: 'deny', write: 'ask' } })
    await expect(store.setNativePolicy(cwd, null, inherited.revision, guard)).rejects.toThrow('来源已变更')
    let checks = 0
    await expect(store.setNativePolicy(cwd, null, local.revision, () => {
      if (++checks === 3) throw new Error('retired before rename')
    })).rejects.toThrow('before commit')
    expect(await store.readPolicySource(cwd, guard)).toEqual(local)
    expect(await store.setNativePolicy(cwd, null, local.revision, guard)).toEqual(inherited)
  })

  it('reports the shared worktree owner as inherited even after a shared update', async () => {
    const store = await storeWith({})
    const project = join(testUserData.dir, 'app')
    const worktree = join(project, '.pion-worktrees', 'feature')
    await Promise.all([mkdir(join(project, '.git'), { recursive: true }), mkdir(worktree, { recursive: true })])
    const guard = () => {}
    const before = await store.readPolicySource(worktree, guard)
    const saved = await store.setNativePolicy(worktree, { read: 'deny' }, before.revision, guard)
    expect(saved).toMatchObject({ source: 'inherited', sourceCwd: project, policyRoot: project, rules: { read: 'deny' } })
    await expect(store.setNativePolicy(worktree, null, saved.revision, guard)).rejects.toThrow('本地规则')
    expect(await store.readPolicySource(project, guard)).toMatchObject({ source: 'local', rules: { read: 'deny' } })
  })
  it('legacy external worktree sessions still inherit the base project policy', async () => {
    const store = await storeWith({})
    const project = join(testUserData.dir, 'app')
    const worktree = join(testUserData.dir, '.pion-worktrees', 'app', 'feature-x')
    await Promise.all([join(project, '.git'), worktree].map((path) => mkdir(path, { recursive: true })))
    await store.setPolicy(project, { read: 'allow', write: 'allow', shell: 'allow', network: 'deny', external: 'ask' })
    const policy = await store.getPolicy(worktree)
    expect(policy.rules).toMatchObject({ shell: 'allow', network: 'deny' })
  })

  it('resolves real legacy flat metadata without splitting hyphenated project/branch names or using a same-stem allow', async () => {
    const store = await storeWith({})
    const project = join(testUserData.dir, 'my-project-name')
    const worktree = join(testUserData.dir, '.pion-worktrees', 'my-project-name-feature-with-many-hyphens')
    const collision = join(testUserData.dir, basename(worktree))
    const { entry, files } = legacyWorktreeMetadata(project, worktree)
    await Promise.all([entry, join(worktree, 'src'), collision].map((path) => mkdir(path, { recursive: true })))
    await Promise.all(Object.entries(files).map(([path, text]) => writeFile(path, text, 'utf8')))
    const allowed: ToolPermissionRules = { read: 'allow', write: 'allow', shell: 'allow', network: 'allow', external: 'allow' }
    const denied: ToolPermissionRules = { ...allowed, read: 'deny', write: 'deny', network: 'deny' }
    // Seed obsolete worktree-local allows directly; explicit saves now target the main owner.
    await writeFile(store.filePath, JSON.stringify({ version: 1, projects: {
      [project]: denied, [collision]: allowed, [worktree]: allowed
    } }))
    expect((await store.getPolicy(worktree)).rules).toEqual(denied)
    expect(store.getPolicySnapshot(worktree).rules).toEqual(denied)
    expect((await store.getPolicy(join(worktree, 'src'))).rules).toEqual(denied)
    expect((await store.getPolicy(collision)).rules).toEqual(allowed)
    const saved = await readFile(store.filePath, 'utf8')
    expect((await store.allowProjectCategories(worktree, ['read', 'write', 'network'])).rules).toEqual(denied)
    expect(await readFile(store.filePath, 'utf8')).toBe(saved)
    expect((await new ToolPermissionStore(() => testUserData.dir).getPolicy(worktree)).rules).toEqual(denied)
  })

  it('keeps an in-project worktree on its base denies despite child and stale branch allows', async () => {
    const store = await storeWith({})
    const project = join(testUserData.dir, 'app')
    const worktree = join(project, '.pion-worktrees', 'feature-x')
    const collision = join(project, 'feature-x')
    await Promise.all([join(project, '.git'), worktree, collision].map((path) => mkdir(path, { recursive: true })))
    const allowed: ToolPermissionRules = { read: 'allow', write: 'allow', shell: 'allow', network: 'allow', external: 'allow' }
    const denied: ToolPermissionRules = { ...allowed, read: 'deny', write: 'deny', network: 'deny' }
    const workflow = join(project, '.pion-workflow-worktrees', 'reviewer')
    await writeFile(store.filePath, JSON.stringify({ version: 1, projects: {
      [project]: denied, [collision]: allowed, [worktree]: allowed, [workflow]: allowed
    } }))
    expect((await store.getPolicy(worktree)).rules).toEqual(denied)
    expect(store.getPolicySnapshot(worktree).rules).toEqual(denied)
    expect((await store.getPolicy(workflow)).rules).toEqual(allowed)
    const saved = await readFile(store.filePath, 'utf8')
    expect((await store.allowProjectCategories(worktree, ['read', 'write', 'network'])).rules).toEqual(denied)
    expect(await readFile(store.filePath, 'utf8')).toBe(saved)
    expect((await new ToolPermissionStore(() => testUserData.dir).getPolicy(worktree)).rules).toEqual(denied)
  })

  it('falls back to the longest configured prefix when no exact match exists', async () => {
    const store = await storeWith({
      '/repo': { read: 'allow', write: 'deny', shell: 'deny', network: 'deny', external: 'deny' }
    })
    const policy = await store.getPolicy(join(sep, 'repo', 'nested', 'deeper'))
    expect(policy.rules.shell).toBe('deny')
  })

  it('preserves inherited denies against stale project grants', async () => {
    const inherited: ToolPermissionRules = { read: 'deny', write: 'deny', shell: 'allow', network: 'deny', external: 'ask' }
    const store = await storeWith({ [join(sep, 'repo')]: inherited })
    const child = join(sep, 'repo', 'app')
    const policy = await store.allowProjectCategories(child, ['network', 'write', 'read'])
    expect(policy.rules).toEqual(inherited)
    expect((await new ToolPermissionStore(() => testUserData.dir).getPolicy(child)).rules).toEqual(inherited)
  })

  it('preserves unrelated inherited rules when granting project categories', async () => {
    const inherited: ToolPermissionRules = { read: 'deny', write: 'ask', shell: 'deny', network: 'ask', external: 'deny' }
    const store = await storeWith({ [join(sep, 'repo')]: inherited })
    const policy = await store.allowProjectCategories(join(sep, 'repo', 'app'), ['network', 'write'])
    expect(policy.rules).toEqual({ ...inherited, write: 'allow', network: 'allow' })
  })

  it('merges partial settings with effective inherited denies and resets only the child override', async () => {
    const inherited: ToolPermissionRules = { read: 'deny', write: 'deny', shell: 'deny', network: 'ask', external: 'deny' }
    const parent = join(sep, 'repo')
    const child = join(parent, 'app')
    const store = await storeWith({ [parent]: inherited })
    const loading = store.load()
    const saving = store.setPolicy(child, { network: 'allow' })
    await loading
    expect((await saving).rules).toEqual({ ...inherited, network: 'allow' })
    expect((await new ToolPermissionStore(() => testUserData.dir).getPolicy(child)).rules).toEqual({ ...inherited, network: 'allow' })
    expect((await store.setPolicy(child, null)).rules).toEqual(inherited)
  })

  it('publishes and notifies only committed patches, preserving inherited denies after a failed save', async () => {
    const inherited: ToolPermissionRules = { read: 'deny', write: 'ask', shell: 'deny', network: 'ask', external: 'deny' }
    const store = await storeWith({ [dirname(PROJECT)]: inherited })
    const before = await store.getPolicy(PROJECT)
    const source = await readFile(store.filePath, 'utf8')
    const changed = vi.fn(() => store.getPolicySnapshot(PROJECT).rules)
    store.onChanged(changed)
    vi.mocked(rename).mockRejectedValueOnce(new Error('publish failed'))
    await expect(store.setPolicy(PROJECT, { network: 'allow' })).rejects.toThrow('publish failed')
    expect(store.getPolicySnapshot(PROJECT)).toEqual(before)
    expect(await readFile(store.filePath, 'utf8')).toBe(source)
    expect(changed).not.toHaveBeenCalled()

    const entered = deferred<void>()
    const release = deferred<void>()
    const publish = vi.mocked(rename).getMockImplementation()!
    vi.mocked(rename).mockImplementationOnce(async (from, to) => {
      entered.resolve()
      await release.promise
      await publish(from, to)
    })
    const saving = Promise.all([
      store.setPolicy(PROJECT, { write: 'deny' }),
      store.setPolicy(PROJECT, { external: 'ask' }),
      store.allowProjectCategories(PROJECT, ['write'])
    ])
    await entered.promise
    expect(store.getPolicySnapshot(PROJECT)).toEqual(before)
    expect(await readFile(store.filePath, 'utf8')).toBe(source)
    expect(changed).not.toHaveBeenCalled()
    release.resolve()
    const [, saved, approved] = await saving
    const expected = { ...inherited, write: 'deny', external: 'ask' }
    expect(saved.rules).toEqual(expected)
    expect(approved.rules).toEqual(expected)
    expect(changed.mock.results.map(({ value }) => value)).toEqual([{ ...inherited, write: 'deny' }, expected])
    expect((await new ToolPermissionStore(() => testUserData.dir).getPolicy(PROJECT)).rules).toEqual(expected)
  })

  it.each(['nested', 'flat'] as const)('saves/grants/resets the %s worktree policy owner and preserves workflow roles', async (layout) => {
    const store = await storeWith({})
    const project = join(testUserData.dir, 'app')
    const worktree = layout === 'nested' ? join(project, '.pion-worktrees', 'feature') : join(testUserData.dir, '.pion-worktrees', 'app-feature')
    const workflow = join(project, '.pion-workflow-worktrees', 'run-id', 'reviewer')
    const { entry, files } = legacyWorktreeMetadata(project, worktree)
    await Promise.all([entry, worktree, workflow].map((path) => mkdir(path, { recursive: true })))
    await Promise.all(Object.entries(files).map(([path, text]) => writeFile(path, text)))
    const role: ToolPermissionRules = { read: 'allow', write: 'deny', shell: 'deny', network: 'deny', external: 'deny' }
    await store.setPolicy(workflow, role)
    const base = (await store.setPolicy(project, { shell: 'deny' })).rules
    expect((await store.setPolicy(worktree, { network: 'allow' })).rules).toEqual({ ...base, network: 'allow' })
    expect((await store.getPolicy(project)).rules).toEqual({ ...base, network: 'allow' })
    await store.setPolicy(worktree, { network: 'ask', write: 'ask' })
    expect((await store.allowProjectCategories(worktree, ['network', 'write'])).rules).toEqual({ ...base, network: 'allow', write: 'allow' })
    const projects = JSON.parse(await readFile(store.filePath, 'utf8')).projects
    expect(projects[realpathSync.native(worktree)]).toBeUndefined()
    expect(projects[realpathSync.native(project)]).toMatchObject({ shell: 'deny', network: 'allow', write: 'allow' })
    expect((await new ToolPermissionStore(() => testUserData.dir).getPolicy(workflow)).rules).toEqual(role)
    expect((await store.setPolicy(worktree, null)).source).toBe('default')
    expect((await new ToolPermissionStore(() => testUserData.dir).getPolicy(project)).source).toBe('default')
    expect((await store.getPolicy(workflow)).rules).toEqual(role)
  })

  it.each([
    '{ broken', JSON.stringify({ version: 1, projects: [] }),
    JSON.stringify({ version: 1, projects: { '/repo': { read: 'allow' } } }),
    JSON.stringify({ version: 2, projects: {} })
  ])('preserves malformed configuration and denies snapshots instead of saving defaults: %s', async (source) => {
    const store = await storeWith({})
    await writeFile(store.filePath, source)
    await expect(store.getPolicy(PROJECT)).rejects.toThrow('工具权限配置')
    expect(Object.values(store.getPolicySnapshot(PROJECT).rules)).toEqual(Array(5).fill('deny'))
    await expect(store.setPolicy(PROJECT, { network: 'allow' })).rejects.toThrow('工具权限配置')
    await expect(store.setPolicy(PROJECT, null)).rejects.toThrow('工具权限配置')
    await expect(store.allowProjectCategories(PROJECT, ['network'])).rejects.toThrow('工具权限配置')
    expect(await readFile(store.filePath, 'utf8')).toBe(source)
    expect(await readdir(testUserData.dir)).toEqual(['pion-tool-permissions.json'])
  })

  it('preserves non-ENOENT read failures and corruption discovered after loading', async () => {
    const store = await storeWith({})
    await rm(store.filePath)
    await mkdir(store.filePath)
    const sentinel = join(store.filePath, 'keep')
    await writeFile(sentinel, 'original')
    await expect(store.getPolicy(PROJECT)).rejects.toThrow('工具权限配置')
    await expect(store.setPolicy(PROJECT, null)).rejects.toThrow('工具权限配置')
    expect(await readFile(sentinel, 'utf8')).toBe('original')
    await rm(store.filePath, { recursive: true })
    const fresh = new ToolPermissionStore(() => testUserData.dir)
    await fresh.getPolicy(PROJECT)
    await writeFile(fresh.filePath, '{ broken later')
    await expect(fresh.setPolicy(PROJECT, { read: 'allow' })).rejects.toThrow('工具权限配置')
    expect(Object.values(fresh.getPolicySnapshot(PROJECT).rules)).toEqual(Array(5).fill('deny'))
    expect(await readFile(fresh.filePath, 'utf8')).toBe('{ broken later')
  })

  it('shares a pending retry and keeps snapshots denied until validated data commits', async () => {
    const store = await storeWith({})
    await writeFile(store.filePath, '{ broken')
    await expect(store.getPolicy(PROJECT)).rejects.toThrow('工具权限配置')
    const rules: ToolPermissionRules = { read: 'allow', write: 'deny', shell: 'deny', network: 'ask', external: 'deny' }
    const repaired = JSON.stringify({ version: 1, projects: { [dirname(PROJECT)]: rules } })
    await writeFile(store.filePath, repaired)
    const reading = deferred<string>()
    const reads = vi.mocked(readFile).mock.calls.length
    const entered = deferred<void>()
    vi.mocked(readFile).mockImplementationOnce(() => { entered.resolve(); return reading.promise })
    const retry = store.load()
    const policy = store.getPolicy(PROJECT)
    expect(store.load()).toBe(retry)
    await Promise.resolve()
    expect(store.load()).toBe(retry)
    await entered.promise
    expect(Object.values(store.getPolicySnapshot(PROJECT).rules)).toEqual(Array(5).fill('deny'))
    expect(vi.mocked(readFile).mock.calls).toHaveLength(reads + 1)
    reading.resolve(repaired)
    await retry
    expect((await policy).rules).toEqual(rules)
    await store.load()
    expect(vi.mocked(readFile).mock.calls).toHaveLength(reads + 1)
  })

  it('normalizes saved symlink owners identically in the store and standalone gate', async () => {
    const store = await storeWith({})
    const project = join(testUserData.dir, 'real-project')
    const alias = join(testUserData.dir, 'project-link')
    const worktree = join(project, '.pion-worktrees', 'feature')
    await Promise.all([join(project, '.git'), worktree].map((path) => mkdir(path, { recursive: true })))
    await symlink(project, alias, 'junction')
    const denied: ToolPermissionRules = { read: 'allow', write: 'deny', shell: 'allow', network: 'ask', external: 'ask' }
    const source = JSON.stringify({ version: 1, projects: { [alias]: denied } })
    await writeFile(store.filePath, source)
    const h = extensionRuntime({ [alias]: denied }, { [alias]: project }, [project])
    for (const cwd of [project, worktree]) {
      expect((await store.getPolicy(cwd)).rules).toEqual(denied)
      expect(h.api.readPolicy(cwd)).toEqual(denied)
      expect(await h.gate({ toolName: 'write', toolCallId: 'symlink-policy', input: { path: 'a.ts' } }, { ...h.ctx, cwd })).toMatchObject({ block: true })
    }
    expect(h.select).not.toHaveBeenCalled()
    expect(await readFile(store.filePath, 'utf8')).toBe(source)
  })

  it('defaults in-project write/shell to allow', async () => {
    const store = await storeWith({})
    const policy = await store.getPolicy(join(sep, 'nowhere', 'fresh-project'))
    expect(policy.rules.write).toBe('allow')
    expect(policy.rules.shell).toBe('allow')
    expect(policy.rules.network).toBe('ask')
  })
})

type GateEvent = { toolName: string; toolCallId: string; parentToolCallId?: string; input: Record<string | symbol, unknown> }
type GateResult = { block: true; reason: string } | undefined
type DialogSelect = (title: string, choices: string[], options: {
  timeout: number; signal?: AbortSignal
}) => Promise<string | undefined>
type GateContext = {
  cwd: string; hasUI: boolean; signal?: AbortSignal
  ui: { select: DialogSelect }
  sessionManager: { getSessionFile(): string | undefined }
}
type GateHandler = (event: GateEvent, ctx: GateContext) => Promise<GateResult>
type PermissionMetadata = {
  toolName: string; category: string; policyCategories: string[]
  summary: string; detail: string; risks: string[]; canRemember: boolean
  cwd: string; sessionPath?: string; subagent?: boolean
}

const PROJECT = resolve(sep, 'repo', 'app')
const SESSION = resolve(sep, 'sessions', 'image.jsonl')
const CONFIG = resolve(sep, 'pion-user-data', 'pion-tool-permissions.json')
const SUBAGENT_ABORT = Symbol.for('pion.subagent.abort')

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => { resolve = done })
  return { promise, resolve }
}

// Evaluate the actual materialized extension, including shared-name interpolation.
// Policy/filesystem/UI are mocked; no SDK, network or image file is involved.
function extensionRuntime(
  projects: Record<string, unknown>, canonicalPaths: Record<string, string> = {}, gitRoots: string[] = [],
  metadata: Record<string, string> = {}, platform: NodeJS.Platform = process.platform
) {
  const source = toolPermissionExtensionSource()
    .replace(/^import \{ (.+) \} from "(node:.+)";$/gm, 'const { $1 } = require("$2");')
    .replace('export default function (pi)', 'function install(pi)')
  const readFileSync = vi.fn((path: string) => {
    if (path !== CONFIG) throw new Error(`unexpected read: ${path}`)
    return JSON.stringify({ version: 1, projects })
  })
  const realpath = vi.fn((path: string) => canonicalPaths[path] ?? path)
  const accessSync = vi.fn((_path: string, _mode: number) => undefined)
  const home = platform === 'win32' ? 'C:\\Users\\pion' : resolve(sep, 'home', 'pion')
  const stat = (path: string) => {
    const text = metadata[path]
    if (text === undefined && !gitRoots.some((root) => path === root || path === join(root, '.git'))
      && !Object.keys(metadata).some((file) => file.startsWith(path + sep))) {
      throw Object.assign(new Error(`missing metadata: ${path}`), { code: 'ENOENT' })
    }
    return {
      dev: 1, ino: 1, size: text === undefined ? 0 : Buffer.byteLength(text), mtimeMs: 1, ctimeMs: 1,
      isFile: () => text !== undefined, isDirectory: () => text === undefined
    }
  }
  const descriptors = new Map<number, string>()
  let nextFd = 1
  const openSync = vi.fn((path: string) => {
    if (metadata[path] === undefined) throw new Error(`unexpected open: ${path}`)
    const fd = nextFd++
    descriptors.set(fd, path)
    return fd
  })
  const readSync = vi.fn((fd: number, buffer: Buffer, offset: number, length: number, position: number) =>
    Buffer.from(metadata[descriptors.get(fd)!]).copy(buffer, offset, position, position + length))
  const closeSync = vi.fn((fd: number) => { descriptors.delete(fd) })
  const handlers = new Map<string, GateHandler>()
  const tools: { name: string; sourceInfo: { source: string; path?: string }; exposure?: string; annotations?: { readOnlyHint: boolean } }[] = []
  const pi = {
    getAllTools: () => tools,
    on: (name: string, handler: GateHandler) => { handlers.set(name, handler) },
    registerCommand: vi.fn()
  }
  const api = new Function('require', 'process', `${source}; return {
    install, classify, projectRootOf, readPolicy, DEFAULTS, CHECKPOINT_READ_ONLY, PION_INTERNAL_TOOLS,
    validateImageReferencePaths, imageSizeLabel, imageQualityLabel, toolPath
  };`)(
    (id: string) => {
      if (id === 'node:fs') return {
        constants, accessSync, openSync, readSync, closeSync,
        lstatSync: stat, fstatSync: (fd: number) => stat(descriptors.get(fd)!),
        existsSync: (path: string) => gitRoots.some((root) => path === resolve(root, '.git')) || metadata[path] !== undefined,
        readFileSync,
        realpathSync: { native: realpath }
      }
      if (id === 'node:path') return platform === 'win32' ? win32 : { basename, dirname, isAbsolute, join, resolve, sep }
      if (id === 'node:os') return { homedir: () => home }
      if (id === 'node:url') return { fileURLToPath }
      throw new Error(`unexpected require: ${id}`)
    },
    { env: { PION_TOOL_PERMISSION_CONFIG: CONFIG }, platform }
  ) as {
    install(api: typeof pi): void
    classify(event: GateEvent, ctx: GateContext): Omit<PermissionMetadata, 'cwd' | 'sessionPath' | 'subagent' | 'canRemember'>
    projectRootOf(cwd: string): string
    readPolicy(cwd: string): ToolPermissionRules
    toolPath(input: { path: string }, cwd: string, toolName: string): string | undefined
    validateImageReferencePaths(value: unknown): string[]
    imageSizeLabel(value: unknown): string
    imageQualityLabel(value: unknown): string
    DEFAULTS: ToolPermissionRules
    CHECKPOINT_READ_ONLY: Set<string>
    PION_INTERNAL_TOOLS: Set<string>
  }
  api.install(pi)
  const select = vi.fn<DialogSelect>(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'allow-once')
  const ctx: GateContext = {
    cwd: PROJECT, hasUI: true, ui: { select }, sessionManager: { getSessionFile: () => SESSION }
  }
  return { api, gate: handlers.get('tool_call')!, select, ctx, readFileSync, realpath, accessSync, home, tools, openSync, readSync, closeSync }
}

describe('standalone configuration failure boundary (mock)', () => {
  it.each([
    '{ broken', JSON.stringify({ version: 1, projects: [] }),
    JSON.stringify({ version: 1, projects: { [PROJECT]: { read: 'allow' } } })
  ])('denies malformed readable settings before checkpoint or approval: %s', async (source) => {
    const h = extensionRuntime({})
    h.readFileSync.mockReturnValue(source)
    expect(Object.values(h.api.readPolicy(PROJECT))).toEqual(Array(5).fill('deny'))
    expect(await h.gate({ toolName: 'write', toolCallId: 'broken-config', input: { path: 'src/a.ts' } }, h.ctx)).toMatchObject({ block: true })
    expect(h.select).not.toHaveBeenCalled()
  })

  it.each(['EACCES', 'EIO', 'EISDIR'])('denies a %s config read failure while preserving ENOENT defaults', async (code) => {
    const h = extensionRuntime({})
    h.readFileSync.mockImplementation(() => { throw Object.assign(new Error('read failed'), { code }) })
    expect(await h.gate({ toolName: 'read', toolCallId: 'failed-config', input: { path: 'src/a.ts' } }, h.ctx)).toMatchObject({ block: true })
    expect(h.select).not.toHaveBeenCalled()
    h.readFileSync.mockImplementation(() => { throw Object.assign(new Error('missing'), { code: 'ENOENT' }) })
    expect(h.api.readPolicy(PROJECT)).toEqual(h.api.DEFAULTS)
  })

  it.each(['allow-once', 'allow-session', 'allow-project'])('rejects a pending %s if the config becomes unreadable', async (choice) => {
    const h = extensionRuntime({ [PROJECT]: { read: 'ask', write: 'allow', shell: 'allow', network: 'ask', external: 'ask' } })
    const opened = deferred<void>()
    const response = deferred<string | undefined>()
    h.select.mockImplementation(() => { opened.resolve(); return response.promise })
    const event = { toolName: 'read', toolCallId: 'late-config-failure', input: { path: 'src/a.ts' } }
    const pending = h.gate(event, h.ctx)
    await opened.promise
    h.readFileSync.mockImplementation(() => { throw Object.assign(new Error('read failed'), { code: 'EIO' }) })
    response.resolve(choice)
    expect(await pending).toMatchObject({ block: true })
  })
})

describe('SDK path permission semantics (mock)', () => {
  it.each(['read', 'write', 'edit'])('normalizes home, file URLs and @ for %s and keeps risky approvals single-use', async (toolName) => {
    const h = extensionRuntime({})
    const target = join(h.home, 'private space', '.env')
    for (const path of ['@~/.ssh/id_rsa', '~/auth.json', '@' + pathToFileURL(target).href]) {
      const event = { toolName, toolCallId: 'sdk-path', input: { path } }
      const request = h.api.classify(event, h.ctx)
      expect(request.risks).toEqual(['outside-workspace', 'sensitive-path'])
      expect(await h.gate(event, h.ctx)).toBeUndefined()
    }
    const permissions = h.select.mock.calls.filter(([title]) => title.startsWith(TOOL_PERMISSION_MARKER))
    expect(permissions).toHaveLength(3)
    for (const [title, choices] of permissions) {
      expect(parseToolPermissionMetadata(title)?.canRemember).toBe(false)
      expect(choices).toEqual(['allow-once', 'deny'])
    }
    expect(h.api.toolPath({ path: '@src/a\u00a0b.ts' }, PROJECT, toolName)).toBe(join(PROJECT, 'src', 'a b.ts'))
  })

  it('keeps image destinations literal while ordinary tools use SDK aliases', () => {
    const { api } = extensionRuntime({})
    for (const path of ['@image.png', '~/image.png', pathToFileURL(join(sep, 'outside', 'image.png')).href, 'art/a\u00a0b.png']) {
      expect(api.toolPath({ path }, PROJECT, IMAGE_GENERATION_TOOL_NAME)).toBe(resolve(PROJECT, path))
    }
  })

  it.each(['/c/Users/pion/.ssh/id_rsa', '/mnt/c/Users/pion/.ssh/id_rsa', '@/cygdrive/c/Users/pion/.ssh/id_rsa', '~\\.ssh\\id_rsa'])(
    'uses native Windows path semantics for %s', (path) => {
      const h = extensionRuntime({}, {}, [], {}, 'win32')
      h.ctx.cwd = 'C:\\repo\\app'
      expect(h.api.toolPath({ path }, h.ctx.cwd, 'read')).toBe('C:\\Users\\pion\\.ssh\\id_rsa')
      expect(h.api.classify({ toolName: 'read', toolCallId: 'windows-path', input: { path } }, h.ctx).risks)
        .toEqual(['outside-workspace', 'sensitive-path'])
    }
  )

  it('classifies the actual SDK read fallback, including a symlink into sensitive files', () => {
    const supplied = "captures/Café d'écran.png"
    const resolved = resolve(PROJECT, supplied)
    const fallback = resolved.normalize('NFD').replace(/'/g, '\u2019')
    const target = join(sep, 'home', 'pion', '.ssh', 'key.png')
    const h = extensionRuntime({}, { [fallback]: target })
    h.accessSync.mockImplementation((path) => {
      if (path !== fallback) throw Object.assign(new Error('missing'), { code: 'ENOENT' })
      return undefined
    })
    expect(h.api.toolPath({ path: supplied }, PROJECT, 'read')).toBe(fallback)
    expect(h.api.classify({ toolName: 'read', toolCallId: 'read-fallback', input: { path: supplied } }, h.ctx).risks)
      .toEqual(['outside-workspace', 'sensitive-path'])
    expect(h.api.toolPath({ path: supplied }, PROJECT, 'write')).toBe(resolved)
    expect(h.api.toolPath({ path: supplied }, PROJECT, 'edit')).toBe(resolved)
  })
})

describe('ComputerUse combined execution permission gate (mock)', () => {
  const allAllow: ToolPermissionRules = { read: 'allow', write: 'allow', shell: 'allow', network: 'allow', external: 'allow' }
  const sdkRoot = (name: string) => ({ name, sourceInfo: { source: 'sdk', path: `<sdk:${name}>` }, exposure: 'model-only' })

  it.each(['pion_computer_observe', 'pion_computer_act'])('leaves %s approval to Main for exact model-only SDK roots after the checkpoint', async toolName => {
    const h = extensionRuntime({})
    h.tools.push(sdkRoot(toolName))
    expect(await h.gate({ toolName, toolCallId: 'root-cua', input: {} }, h.ctx)).toBeUndefined()
    expect(h.select.mock.calls.map(([title]) => title)).toEqual(toolName === 'pion_computer_act' ? [RUN_CHECKPOINT_MARKER] : [])
  })

  it('keeps the generic confirmation for extension, mismatched or incomplete SDK provenance', async () => {
    const name = 'pion_computer_observe'
    for (const tool of [
      { ...sdkRoot(name), sourceInfo: { source: 'extension', path: `<sdk:${name}>` } },
      { ...sdkRoot(name), sourceInfo: { source: 'sdk', path: '<sdk:other-tool>' } },
      { ...sdkRoot(name), exposure: 'codemode-only' },
      { name, sourceInfo: { source: 'sdk' } }
    ]) {
      const h = extensionRuntime({ [PROJECT]: allAllow })
      h.tools.push(tool)
      expect(await h.gate({ toolName: name, toolCallId: 'unverified-cua', input: {} }, h.ctx)).toBeUndefined()
      expect(h.select).toHaveBeenCalledTimes(1)
      expect(h.select.mock.calls[0][0]).toContain(TOOL_PERMISSION_MARKER)
      expect(h.select.mock.calls[0][1]).toEqual(['allow-once', 'deny'])
    }
  })

  it('keeps checkpoint-time deny and cancellation authoritative for exact SDK roots', async () => {
    for (const transition of ['deny', 'abort']) {
      const rules = { ...allAllow }
      const h = extensionRuntime({ [PROJECT]: rules })
      h.tools.push(sdkRoot('pion_computer_act'))
      const controller = new AbortController()
      h.ctx.signal = controller.signal
      const checkpoint = deferred<string | undefined>()
      h.select.mockReturnValueOnce(checkpoint.promise)
      const pending = h.gate({ toolName: 'pion_computer_act', toolCallId: 'root-cua', input: {} }, h.ctx)
      expect(h.select.mock.calls[0][0]).toBe(RUN_CHECKPOINT_MARKER)
      if (transition === 'deny') rules.network = 'deny'
      else controller.abort()
      checkpoint.resolve('ready')
      expect(await pending).toMatchObject({ block: true })
      expect(h.select).toHaveBeenCalledTimes(1)
    }
  })
  it.each([
    ['pion_computer_observe', 'read'], ['pion_computer_observe', 'external'], ['pion_computer_observe', 'network'],
    ['pion_computer_act', 'read'], ['pion_computer_act', 'write'], ['pion_computer_act', 'shell'], ['pion_computer_act', 'external'], ['pion_computer_act', 'network']
  ] as const)('independently enforces %s / %s deny before any UI', async (toolName, category) => {
    const h = extensionRuntime({ [PROJECT]: { ...allAllow, [category]: 'deny' } })
    h.tools.push(sdkRoot(toolName))
    expect(await h.gate({ toolName, toolCallId: 'root-cua', input: {} }, h.ctx)).toMatchObject({ block: true })
    expect(h.select).not.toHaveBeenCalled()
    expect(h.api.PION_INTERNAL_TOOLS.has(toolName)).toBe(false)
  })

  it.each(['pion_computer_observe', 'pion_computer_act'])('forces non-rememberable unknown-source %s approval even with all global categories allowed', async toolName => {
    const h = extensionRuntime({ [PROJECT]: allAllow })
    const event = { toolName, toolCallId: 'root-cua', input: { action: { type: 'type', text: 'do-not-serialize-private-input' } } }
    expect(await h.gate(event, h.ctx)).toBeUndefined()
    expect(await h.gate({ ...event, toolCallId: 'next-cua' }, h.ctx)).toBeUndefined()
    const dialogs = h.select.mock.calls.filter(([title]) => title.startsWith(TOOL_PERMISSION_MARKER))
    expect(dialogs).toHaveLength(2)
    for (const [title, choices] of dialogs) {
      expect(choices).toEqual(['allow-once', 'deny'])
      expect(title).not.toContain('do-not-serialize-private-input')
      expect(parseToolPermissionMetadata(title)?.canRemember).toBe(false)
    }
  })

  it.each(['parent', 'subagent', 'subagent-id'] as const)('blocks %s calls rather than giving ComputerUse to nested tools', async kind => {
    const h = extensionRuntime({ [PROJECT]: allAllow })
    h.tools.push(sdkRoot('pion_computer_observe'))
    const controller = new AbortController()
    const event: GateEvent = { toolName: 'pion_computer_observe', toolCallId: 'root-cua', input: {} }
    if (kind === 'parent') event.parentToolCallId = 'codemode'
    else if (kind === 'subagent') event.input[SUBAGENT_ABORT] = controller.signal
    else event.toolCallId = 'subagent-cua'
    expect(await h.gate(event, h.ctx)).toMatchObject({ block: true })
    expect(h.select).not.toHaveBeenCalled()
  })
})

function imageRuntime(updates: Partial<ToolPermissionRules> = {}, canonicalPaths: Record<string, string> = {}) {
  // Denying unrelated categories makes an accidental external classification fail.
  const rules: ToolPermissionRules = {
    read: 'deny', write: 'allow', shell: 'deny', network: 'allow', external: 'deny', ...updates
  }
  const h = extensionRuntime({ [PROJECT]: rules }, canonicalPaths)
  const event: GateEvent = {
    toolName: IMAGE_GENERATION_TOOL_NAME, toolCallId: 'image-call',
    input: { prompt: 'A mock landscape', path: 'art/landscape.png' }
  }
  const execute = vi.fn(async () => undefined)
  const run = async (call = event) => {
    const result = await h.gate(call, h.ctx)
    if (!result?.block) await execute()
    return result
  }
  const permissions = () => h.select.mock.calls
    .filter(([title]) => title.startsWith(TOOL_PERMISSION_MARKER))
    .map(([title]) => JSON.parse(title.slice(TOOL_PERMISSION_MARKER.length)) as PermissionMetadata)
  return { ...h, rules, event, execute, run, permissions }
}

function delegate(h: ReturnType<typeof imageRuntime>, signal: AbortSignal) {
  // Children retain their existing coding-tool subset; do not give them the image tool.
  h.event.toolName = 'write'
  h.event.toolCallId = 'subagent-write-call'
  h.event.input = { path: 'src/child.ts', content: '// mock child write' }
  h.rules.write = 'ask'
  Object.defineProperty(h.event.input, SUBAGENT_ABORT, { value: signal })
}

describe('extension gate source', () => {
  it('maps worktree policy and keeps shell keyword hints separate from network deny', async () => {
    const h = extensionRuntime({
      [PROJECT]: { read: 'allow', write: 'allow', shell: 'allow', network: 'deny', external: 'ask' }
    }, {}, [PROJECT])
    const worktree = join(sep, 'repo', '.pion-worktrees', 'app', 'feature-x')
    expect(h.api.projectRootOf(worktree)).toBe(PROJECT)
    expect(h.api.readPolicy(worktree)).toMatchObject({ shell: 'allow', network: 'deny' })
    expect(h.api.DEFAULTS.shell).toBe('allow')
    const event = { toolName: 'bash', toolCallId: 'shell-hint', input: { command: 'rm -rf ./cache' } }
    expect(h.api.classify(event, h.ctx)).toMatchObject({ policyCategories: ['shell'], risks: [] })
    expect(h.api.classify(event, h.ctx).detail).toContain('\n提示：命令含高风险关键词')
    expect(await h.gate(event, h.ctx)).toBeUndefined()
    expect(await h.gate({ ...event, input: { command: 'echo curl example.org' } }, h.ctx)).toMatchObject({ block: true })
    expect(h.select.mock.calls.map(([title]) => title)).toEqual([RUN_CHECKPOINT_MARKER])
    h.ctx.hasUI = false
    expect(await h.gate(event, h.ctx)).toBeUndefined()
  })

  it('keeps shell keyword ask rememberable and enforces deny after a session grant', async () => {
    const rules: ToolPermissionRules = { read: 'allow', write: 'allow', shell: 'ask', network: 'deny', external: 'ask' }
    const h = extensionRuntime({ [PROJECT]: rules })
    const event = { toolName: 'powershell', toolCallId: 'shell-ask', input: { command: 'sudo echo preview' } }
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'allow-session')
    expect(await h.gate(event, h.ctx)).toBeUndefined()
    const [title, choices] = h.select.mock.calls[1]
    expect(parseToolPermissionMetadata(title)).toMatchObject({ policyCategories: ['shell'], risks: [], canRemember: true })
    expect(choices).toEqual(['allow-once', 'allow-session', 'allow-project', 'deny'])
    expect(await h.gate({ ...event, toolCallId: 'shell-remembered' }, h.ctx)).toBeUndefined()
    expect(h.select.mock.calls.filter(([title]) => title.startsWith(TOOL_PERMISSION_MARKER))).toHaveLength(1)
    rules.shell = 'deny'
    expect(await h.gate(event, h.ctx)).toMatchObject({ block: true })
    expect(h.select).toHaveBeenCalledTimes(3)
  })

  it('shares verified flat worktree ownership with the store and blocks the main deny before UI (metadata mock)', async () => {
    const project = resolve(sep, 'repo', 'my-project-name')
    const worktree = resolve(sep, 'repo', '.pion-worktrees', 'my-project-name-feature-with-many-hyphens')
    const collision = join(dirname(project), basename(worktree))
    const workflow = join(project, '.pion-workflow-worktrees', 'reviewer')
    const allowed: ToolPermissionRules = { read: 'allow', write: 'allow', shell: 'allow', network: 'allow', external: 'allow' }
    const denied: ToolPermissionRules = { ...allowed, read: 'deny', write: 'deny', network: 'deny' }
    const h = extensionRuntime({ [project]: denied, [collision]: allowed, [worktree]: allowed, [workflow]: allowed }, {}, [project],
      legacyWorktreeMetadata(project, worktree).files)
    h.ctx.cwd = worktree
    expect(h.api.projectRootOf(worktree)).toBe(project)
    expect(h.api.projectRootOf(join(worktree, 'src'))).toBe(project)
    expect(h.api.readPolicy(worktree)).toEqual(denied)
    expect(h.api.readPolicy(collision)).toEqual(allowed)
    expect(h.api.projectRootOf(workflow)).toBe(workflow)
    expect(h.api.readPolicy(workflow)).toEqual(allowed)
    expect(await h.gate({ toolName: 'read', toolCallId: 'legacy-flat-read', input: { path: 'src/file.ts' } }, h.ctx))
      .toMatchObject({ block: true, reason: 'Pion 项目权限策略已拒绝此工具调用' })
    expect(h.select).not.toHaveBeenCalled()
    expect(h.readSync.mock.calls.every(([, , , length]) => length <= 4097)).toBe(true)
    expect(h.readFileSync.mock.calls.every(([path]) => path === CONFIG)).toBe(true)
    expect(h.closeSync).toHaveBeenCalledTimes(h.openSync.mock.calls.length)
  })

  it.each(['back-reference', 'missing-back-reference', 'commondir', 'oversized', 'non-directory', 'external-common'] as const)(
    'does not invent a flat worktree owner from unconfirmed %s metadata (mock)', (kind) => {
      const project = resolve(sep, 'repo', 'my-project-name')
      const worktree = resolve(sep, 'repo', '.pion-worktrees', 'my-project-name-feature-with-many-hyphens')
      const collision = join(dirname(project), basename(worktree))
      const common = kind === 'external-common' ? resolve(sep, 'repo', 'external-git-data') : join(project, '.git')
      const { entry, files } = legacyWorktreeMetadata(project, worktree, common)
      if (kind === 'back-reference') files[join(entry, 'gitdir')] = `${join(collision, '.git')}\n`
      if (kind === 'missing-back-reference') delete files[join(entry, 'gitdir')]
      if (kind === 'commondir') files[join(entry, 'commondir')] = '../../../other/.git\n'
      if (kind === 'oversized') files[join(worktree, '.git')] = `gitdir: ${'x'.repeat(4096)}\n`
      if (kind === 'non-directory') files[entry] = 'not a directory'
      const allowed: ToolPermissionRules = { read: 'allow', write: 'allow', shell: 'allow', network: 'allow', external: 'allow' }
      const local: ToolPermissionRules = { ...allowed, read: 'ask' }
      const h = extensionRuntime({ [project]: { ...allowed, read: 'deny' }, [collision]: allowed, [worktree]: local }, {}, [project], files)
      expect(h.api.projectRootOf(worktree)).toBe(worktree)
      expect(h.api.projectRootOf(join(worktree, 'src'))).toBe(join(worktree, 'src'))
      expect(h.api.readPolicy(worktree)).toEqual(local)
      expect(h.closeSync).toHaveBeenCalledTimes(h.openSync.mock.calls.length)
    }
  )

  it('uses the repository marker for in-project branches, not a same-named child or stale branch allow', async () => {
    const allowed: ToolPermissionRules = { read: 'allow', write: 'allow', shell: 'allow', network: 'allow', external: 'allow' }
    const denied: ToolPermissionRules = { ...allowed, read: 'deny' }
    const worktree = join(PROJECT, '.pion-worktrees', 'feature-x')
    const workflow = join(PROJECT, '.pion-workflow-worktrees', 'reviewer')
    const h = extensionRuntime({
      [PROJECT]: denied, [join(PROJECT, 'feature-x')]: allowed, [worktree]: allowed, [workflow]: allowed
    }, {}, [PROJECT])
    h.ctx.cwd = worktree
    expect(h.api.projectRootOf(worktree)).toBe(PROJECT)
    expect(h.api.readPolicy(worktree)).toEqual(denied)
    expect(h.api.projectRootOf(workflow)).toBe(workflow)
    expect(h.api.readPolicy(workflow)).toEqual(allowed)
    expect(await h.gate({ toolName: 'read', toolCallId: 'branch-read', input: { path: 'src/file.ts' } }, h.ctx))
      .toMatchObject({ block: true, reason: 'Pion 项目权限策略已拒绝此工具调用' })
    expect(h.select).not.toHaveBeenCalled()
  })

  it.each(['allow-once', 'allow-session', 'allow-project'])('rechecks an in-project base deny before accepting a stale %s', async (choice) => {
    const allowed: ToolPermissionRules = { read: 'allow', write: 'allow', shell: 'allow', network: 'allow', external: 'allow' }
    const rules: ToolPermissionRules = { ...allowed, read: 'ask' }
    const worktree = join(PROJECT, '.pion-worktrees', 'feature-x')
    const h = extensionRuntime({ [PROJECT]: rules, [join(PROJECT, 'feature-x')]: allowed, [worktree]: allowed }, {}, [PROJECT])
    h.ctx.cwd = worktree
    expect(h.api.readPolicy(worktree).read).toBe('ask')
    const opened = deferred<void>()
    const response = deferred<string | undefined>()
    h.select.mockImplementation(() => { opened.resolve(); return response.promise })
    const event = { toolName: 'read', toolCallId: 'branch-read', input: { path: 'src/file.ts' } }
    const pending = h.gate(event, h.ctx)
    await opened.promise
    rules.read = 'deny'
    response.resolve(choice)
    expect(await pending).toMatchObject({ block: true })
    rules.read = 'ask'
    h.select.mockResolvedValue('deny')
    expect(await h.gate({ ...event, toolCallId: 'next-branch-read' }, h.ctx)).toMatchObject({ block: true })
    expect(h.select).toHaveBeenCalledTimes(2)
  })
})

describe('native and legacy orchestration permission boundary', () => {
  const all = ['read', 'write', 'shell', 'network', 'external'] as const
  const allowed: ToolPermissionRules = { read: 'allow', write: 'allow', shell: 'allow', network: 'allow', external: 'allow' }
  const call = (toolName: string): GateEvent => ({
    toolName, toolCallId: 'codemode-parent/1', parentToolCallId: 'codemode-parent',
    input: { code: 'PRIVATE_SCRIPT', path: 'PRIVATE_PATH', args: { secret: 'PRIVATE_ARG' }, credentials: 'PRIVATE_CREDENTIAL' }
  })

  it.each(['codemode', 'mcp', 'mcpScript', 'mcp__server__read', 'mcp__server__delete', 'mcp__unknown__anything'])('gates all five categories for %s without trusting annotations or names', (name) => {
    const h = extensionRuntime({ [PROJECT]: allowed })
    h.tools.push({ name, sourceInfo: { source: 'builtin' }, annotations: { readOnlyHint: true } })
    expect(h.api.classify(call(name), h.ctx).policyCategories).toEqual(all)
    const metadata = JSON.stringify(h.api.classify(call(name), h.ctx))
    for (const privateValue of ['PRIVATE_SCRIPT', 'PRIVATE_PATH', 'PRIVATE_ARG', 'PRIVATE_CREDENTIAL']) expect(metadata).not.toContain(privateValue)
  })

  it.each(all)('blocks %s deny before checkpoint for outer codemode and nested MCP/legacy calls', async (category) => {
    const h = extensionRuntime({ [PROJECT]: { ...allowed, [category]: 'deny' } })
    for (const name of ['codemode', 'mcp__server__read', 'mcp', 'mcpScript']) {
      expect(await h.gate(call(name), h.ctx)).toMatchObject({ block: true })
    }
    expect(h.select).not.toHaveBeenCalled()
  })

  it('requires fee disclosure even for all-allow codemode, without echoing script/args/credentials', async () => {
    const h = extensionRuntime({ [PROJECT]: allowed })
    expect(await h.gate(call('codemode'), h.ctx)).toBeUndefined()
    expect(h.select.mock.calls[0][0]).toBe(RUN_CHECKPOINT_MARKER)
    const metadata = JSON.parse(h.select.mock.calls[1][0].slice(TOOL_PERMISSION_MARKER.length)) as PermissionMetadata
    expect(metadata.policyCategories).toEqual(all)
    expect(metadata.canRemember).toBe(false)
    expect(metadata.detail).toContain('付费 classifier/image')
    for (const secret of ['PRIVATE_SCRIPT', 'PRIVATE_ARG', 'PRIVATE_PATH', 'PRIVATE_CREDENTIAL']) expect(JSON.stringify(metadata)).not.toContain(secret)
    expect(h.select.mock.calls[1][1]).toEqual(['allow-once', 'deny'])
  })

  it.each(all.flatMap((category) => ['codemode', 'mcp__server__read'].map((name) => ({ category, name }))))('gives a waiting $category deny priority over a late $name allow', async ({ category, name }) => {
    const rules: ToolPermissionRules = { ...allowed, external: 'ask' }
    const h = extensionRuntime({ [PROJECT]: rules })
    const opened = deferred<void>()
    const response = deferred<string | undefined>()
    h.select.mockImplementation((title) => {
      if (title === RUN_CHECKPOINT_MARKER) return Promise.resolve('ready')
      opened.resolve()
      return response.promise
    })
    const pending = h.gate(call(name), h.ctx)
    await opened.promise
    rules[category] = 'deny'
    response.resolve(name === 'codemode' ? 'allow-once' : 'allow-session')
    expect(await pending).toMatchObject({ block: true })
    rules[category] = 'allow'
    rules.external = 'ask'
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'deny')
    expect(await h.gate(call(name), h.ctx)).toMatchObject({ block: true })
  })

  it('does not reuse a legacy/MCP session grant to bypass outer codemode fees or nested write denies', async () => {
    const rules: ToolPermissionRules = { ...allowed, external: 'ask' }
    const h = extensionRuntime({ [PROJECT]: rules })
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'allow-session')
    expect(await h.gate(call('mcpScript'), h.ctx)).toBeUndefined()
    expect(await h.gate(call('mcp__server__read'), h.ctx)).toBeUndefined()
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'deny')
    expect(await h.gate(call('codemode'), h.ctx)).toMatchObject({ block: true })
    rules.write = 'deny'
    expect(await h.gate({ ...call('write'), input: { path: 'src/nested.ts', content: 'PRIVATE_ARG' } }, h.ctx)).toMatchObject({ block: true })
    expect(await h.gate(call('mcp__server__read'), h.ctx)).toMatchObject({ block: true })
  })

  it('holds a nested MCP call at the write checkpoint and rechecks a new deny before authorization', async () => {
    const rules = { ...allowed }
    const h = extensionRuntime({ [PROJECT]: rules })
    const checkpoint = deferred<string | undefined>()
    h.select.mockImplementationOnce(() => checkpoint.promise)
    const pending = h.gate(call('mcp__server__read'), h.ctx)
    expect(h.select.mock.calls[0][0]).toBe(RUN_CHECKPOINT_MARKER)
    rules.write = 'deny'
    checkpoint.resolve('ready')
    expect(await pending).toMatchObject({ block: true })
    expect(h.select).toHaveBeenCalledTimes(1)
  })

  it.each(['list_mcp_resources', 'list_mcp_resource_templates', 'read_mcp_resource'])('only gives builtin %s the resource-specific policy', (name) => {
    const h = extensionRuntime({ [PROJECT]: allowed })
    h.tools.push({ name, sourceInfo: { source: 'extension' }, annotations: { readOnlyHint: true } })
    expect(h.api.classify(call(name), h.ctx).policyCategories).toEqual(['external'])
    h.tools[0].sourceInfo.source = 'builtin'
    expect(h.api.classify(call(name), h.ctx).policyCategories).toEqual(['network', 'read', 'external'])
    expect(JSON.stringify(h.api.classify(call(name), h.ctx))).not.toContain('PRIVATE_ARG')
  })

  it('native discovery does not create a write checkpoint or inherit discovered tool side effects', async () => {
    const h = extensionRuntime({ [PROJECT]: { ...allowed, write: 'deny', shell: 'deny', network: 'deny' } })
    h.tools.push({ name: 'tool_search', sourceInfo: { source: 'builtin' } })
    expect(await h.gate(call('tool_search'), h.ctx)).toBeUndefined()
    expect(h.select).not.toHaveBeenCalled()
  })

  it('codemode cannot call paid models without a permission UI even when every policy allows it', async () => {
    const h = extensionRuntime({ [PROJECT]: allowed })
    h.ctx.hasUI = false
    expect(await h.gate(call('codemode'), h.ctx)).toMatchObject({ block: true })
    expect(h.select).not.toHaveBeenCalled()
  })

  it('native schema discovery does not claim write/shell/network execution and generic tools retain their scope', () => {
    const h = extensionRuntime({ [PROJECT]: allowed })
    h.tools.push({ name: 'tool_search', sourceInfo: { source: 'builtin' } })
    expect(h.api.classify(call('tool_search'), h.ctx).policyCategories).toEqual(['read', 'external'])
    expect(h.api.classify(call('tool_search'), h.ctx).detail).toContain('不执行发现的工具')
    expect(h.api.classify(call('unrelated_plugin'), h.ctx).policyCategories).toEqual(['external'])
    expect(h.api.classify(call('web_search'), h.ctx).policyCategories).toEqual(['network'])
  })
})

describe('image generation permission boundary', () => {
  it('classifies the native image tool as network + write and emits only short side-effect metadata', async () => {
    const h = imageRuntime({ network: 'ask' })
    h.event.input = {
      path: 'art/landscape.png', prompt: 'PRIVATE_PROMPT'.repeat(1000),
      b64_json: 'PRIVATE_BASE64'.repeat(1000), credentials: { accessToken: 'PRIVATE_TOKEN' }
    }
    expect(await h.run()).toBeUndefined()
    const metadata = h.permissions()[0]
    expect(metadata).toMatchObject({
      toolName: IMAGE_GENERATION_TOOL_NAME, category: 'network', policyCategories: ['network', 'write'],
      cwd: PROJECT, sessionPath: SESSION, risks: [], canRemember: true, subagent: false
    })
    expect(metadata.detail).toContain(`目标路径：${resolve(PROJECT, 'art/landscape.png')}`)
    const serialized = JSON.stringify(metadata)
    expect(serialized.length).toBeLessThan(1500)
    for (const secret of ['PRIVATE_PROMPT', 'PRIVATE_BASE64', 'PRIVATE_TOKEN']) {
      expect(serialized).not.toContain(secret)
    }
    expect(metadata).not.toHaveProperty('input')
    // Even malformed pathless calls must not fall back to serializing raw inputs.
    expect(JSON.stringify(h.api.classify({ ...h.event, input: { prompt: 'PRIVATE_PROMPT' } }, h.ctx)))
      .not.toContain('PRIVATE_PROMPT')
  })

  it.each(['write', 'network'] as const)('blocks when %s is denied, even if the other category is allowed', async (category) => {
    const h = imageRuntime({ [category]: 'deny' })
    expect(await h.run()).toMatchObject({ block: true, reason: 'Pion 项目权限策略已拒绝此工具调用' })
    expect(h.execute).not.toHaveBeenCalled()
    expect(h.permissions()).toEqual([])
  })

  it('allows only the network + write combination, without external approval or a read-only exemption', async () => {
    const h = imageRuntime()
    expect(h.api.CHECKPOINT_READ_ONLY.has(IMAGE_GENERATION_TOOL_NAME)).toBe(false)
    expect(h.api.PION_INTERNAL_TOOLS.has(IMAGE_GENERATION_TOOL_NAME)).toBe(false)
    expect(await h.run()).toBeUndefined()
    expect(h.execute).toHaveBeenCalledTimes(1)
    expect(h.select).toHaveBeenCalledExactlyOnceWith(RUN_CHECKPOINT_MARKER, ['ready'], {
      timeout: 30_000, signal: undefined
    })
  })

  it('shows an image destination literally, without removing a leading @ from the filename', async () => {
    const h = imageRuntime({ network: 'ask' })
    h.event.input.path = '@.git/image.png'
    await h.run()
    expect(h.permissions()[0]).toMatchObject({ risks: [], canRemember: true })
    expect(h.permissions()[0].detail).toContain(resolve(PROJECT, '@.git/image.png'))
    // Existing built-in file-tool @ reference handling remains unchanged.
    expect(h.api.classify({ ...h.event, toolName: 'write' }, h.ctx)).toMatchObject({
      detail: resolve(PROJECT, '.git/image.png'), risks: ['sensitive-path']
    })
  })

  it('matches only the exact native image tool name, not a similarly named external tool', async () => {
    const h = imageRuntime()
    const other = { ...h.event, toolName: `${IMAGE_GENERATION_TOOL_NAME}_extra` }
    expect(h.api.classify(other, h.ctx).policyCategories).toEqual(['external'])
    expect(await h.run(other)).toMatchObject({ block: true })
    expect(h.execute).not.toHaveBeenCalled()
  })

  it.each(['write', 'network'] as const)('requires approval when %s is ask', async (category) => {
    const h = imageRuntime({ [category]: 'ask' })
    expect(await h.run()).toBeUndefined()
    expect(h.permissions()).toHaveLength(1)
    expect(h.permissions()[0].policyCategories).toEqual(['network', 'write'])
    expect(h.select.mock.calls[1][1]).toEqual(['allow-once', 'allow-session', 'allow-project', 'deny'])
    expect(h.select.mock.calls[1][2]).toEqual({ timeout: 120_000, signal: undefined })
    expect(h.execute).toHaveBeenCalledTimes(1)
  })

  it.each(['write', 'network'] as const)('does not authorize %s ask without UI', async (category) => {
    const h = imageRuntime({ [category]: 'ask' })
    h.ctx.hasUI = false
    expect(await h.run()).toMatchObject({ block: true, reason: '工具调用需要授权，但当前没有可用界面' })
    expect(h.select).not.toHaveBeenCalled()
    expect(h.execute).not.toHaveBeenCalled()
  })

  it.each([
    ['deny', 'deny'], ['cancel/timeout', undefined], ['unrecognized answer', 'ready']
  ])('never treats %s as approval', async (_label, choice) => {
    const h = imageRuntime({ write: 'ask', network: 'ask' })
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : choice)
    expect(await h.run()).toMatchObject({ block: true, reason: '工具调用未获用户授权' })
    expect(h.execute).not.toHaveBeenCalled()
  })

  it('fails closed when the permission dialog rejects', async () => {
    const h = imageRuntime({ network: 'ask' })
    h.select.mockImplementation(async (title) => {
      if (title === RUN_CHECKPOINT_MARKER) return 'ready'
      throw new Error('UI timed out')
    })
    expect(await h.run()).toMatchObject({ block: true, reason: '工具调用未获用户授权' })
    expect(h.execute).not.toHaveBeenCalled()
  })

  it.each(['write', 'network'] as const)('keeps %s deny authoritative after session approval', async (category) => {
    const h = imageRuntime({ network: 'ask' })
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'allow-session')
    await h.run()
    await h.run()
    expect(h.permissions()).toHaveLength(1)
    expect(h.execute).toHaveBeenCalledTimes(2)
    h.rules[category] = 'deny'
    expect(await h.run()).toMatchObject({ block: true })
    expect(h.execute).toHaveBeenCalledTimes(2)
  })

  it.each(['write', 'network'] as const)('rechecks %s deny after a pending positive dialog and does not remember approval', async (category) => {
    const h = imageRuntime({ network: 'ask', write: 'ask' })
    const opened = deferred<void>()
    const response = deferred<string | undefined>()
    h.select.mockImplementation((title) => {
      if (title === RUN_CHECKPOINT_MARKER) return Promise.resolve('ready')
      opened.resolve()
      return response.promise
    })
    const pending = h.run()
    await opened.promise
    h.rules[category] = 'deny'
    response.resolve('allow-session')
    expect(await pending).toEqual({ block: true, reason: 'Pion 项目权限策略已拒绝此工具调用' })
    expect(h.execute).not.toHaveBeenCalled()
    h.rules[category] = 'ask'
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'deny')
    expect(await h.run()).toMatchObject({ block: true })
    expect(h.permissions()).toHaveLength(2)
  })

  it.each([
    { path: '../outside/image.png', risk: 'outside-workspace' },
    { path: '.git/image.png', risk: 'sensitive-path' }
  ])('forces non-rememberable confirmation for $risk, even with both categories allowed', async ({ path, risk }) => {
    const h = imageRuntime()
    h.event.input.path = path
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'deny')
    expect(await h.run()).toMatchObject({ block: true })
    expect(h.permissions()[0]).toMatchObject({ risks: [risk], canRemember: false })
    expect(h.select.mock.calls[1][1]).toEqual(['allow-once', 'deny'])
    expect(h.execute).not.toHaveBeenCalled()
  })

  it('blocks a risky destination without UI even when both categories are allowed', async () => {
    const h = imageRuntime()
    h.event.input.path = '../outside/image.png'
    h.ctx.hasUI = false
    expect(await h.run()).toMatchObject({ block: true, reason: '工具调用需要授权，但当前没有可用界面' })
    expect(h.select).not.toHaveBeenCalled()
    expect(h.execute).not.toHaveBeenCalled()
  })

  it('does not accept an unavailable remember choice for a risky destination', async () => {
    const h = imageRuntime()
    h.event.input.path = '.git/image.png'
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'allow-project')
    expect(await h.run()).toMatchObject({ block: true })
    expect(h.execute).not.toHaveBeenCalled()
  })
})

describe('image reference permission boundary', () => {
  it.each([undefined, []].map((references) => ({ references })))('keeps text-only calls independent of read deny (%j)', async ({ references }) => {
    const h = imageRuntime({ read: 'deny', network: 'ask' })
    h.event.input.referenced_image_paths = references
    expect(await h.run()).toBeUndefined()
    expect(h.permissions()[0].policyCategories).toEqual(['network', 'write'])
    expect(h.permissions()[0].detail).toContain('输入：文字（无参考图片）')
    expect(h.permissions()[0].detail).toContain('请求尺寸：auto；请求质量：auto')
    expect(h.permissions()[0].summary).toContain('生成图片')
    expect(h.execute).toHaveBeenCalledTimes(1)
  })

  it('requires network + write + read for editing and retains the write checkpoint', async () => {
    const h = imageRuntime({ read: 'allow' })
    h.event.input.referenced_image_paths = ['art/source.png', 'art/original.jpeg']
    expect(h.api.classify(h.event, h.ctx).policyCategories).toEqual(['network', 'write', 'read'])
    const checkpoint = deferred<string | undefined>()
    h.select.mockImplementationOnce(() => checkpoint.promise)
    const pending = h.run()
    expect(h.execute).not.toHaveBeenCalled()
    expect(h.select.mock.calls[0][0]).toBe(RUN_CHECKPOINT_MARKER)
    checkpoint.resolve('ready')
    expect(await pending).toBeUndefined()
    expect(h.permissions()).toEqual([])
    expect(h.execute).toHaveBeenCalledTimes(1)
    expect(h.readFileSync.mock.calls.every(([path]) => path === CONFIG)).toBe(true)
  })

  it.each(['network', 'write', 'read'] as const)('blocks reference editing when only %s is denied', async (category) => {
    const h = imageRuntime({ read: 'allow', network: 'allow', write: 'allow', [category]: 'deny' })
    h.event.input.referenced_image_paths = ['art/source.jpg']
    expect(await h.run()).toEqual({ block: true, reason: 'Pion 项目权限策略已拒绝此工具调用' })
    expect(h.execute).not.toHaveBeenCalled()
    expect(h.permissions()).toEqual([])
  })

  it.each(['allow-once', 'allow-session', 'allow-project'])('asks for read alone and accepts explicit %s', async (choice) => {
    const h = imageRuntime({ read: 'ask' })
    h.event.input = {
      path: 'art/edited.png', prompt: 'PRIVATE_PROMPT', referenced_image_paths: ['art/source.png', 'art/original.jpg'],
      model: 'gpt-image-2.5-sunburst', size: '1024x1536', quality: 'high'
    }
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : choice)
    expect(await h.run()).toBeUndefined()
    const metadata = h.permissions()[0]
    expect(metadata).toMatchObject({ policyCategories: ['network', 'write', 'read'], risks: [], canRemember: true })
    expect(metadata.detail).toContain('art/source.png')
    expect(metadata.detail).toContain('art/original.jpg')
    expect(JSON.stringify(metadata)).not.toContain('PRIVATE_PROMPT')
    expect(h.select.mock.calls[1][1]).toEqual(['allow-once', 'allow-session', 'allow-project', 'deny'])
    expect(h.execute).toHaveBeenCalledTimes(1)
  })

  it('does not reuse a text-only session grant for reference reads', async () => {
    const h = imageRuntime({ network: 'ask', read: 'ask' })
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'allow-session')
    expect(await h.run()).toBeUndefined()
    h.event.input.referenced_image_paths = ['art/source.png']
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'deny')
    expect(await h.run()).toMatchObject({ block: true })
    expect(h.permissions()).toHaveLength(2)
    expect(h.permissions()[1].policyCategories).toEqual(['network', 'write', 'read'])
    expect(h.execute).toHaveBeenCalledTimes(1)
  })

  it('keeps read deny authoritative after a reference session grant without blocking text-only generation', async () => {
    const h = imageRuntime({ read: 'ask' })
    h.event.input.referenced_image_paths = ['art/source.png']
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'allow-session')
    await h.run()
    await h.run()
    expect(h.permissions()).toHaveLength(1)
    h.rules.read = 'deny'
    expect(await h.run()).toMatchObject({ block: true })
    expect(h.execute).toHaveBeenCalledTimes(2)
    delete h.event.input.referenced_image_paths
    expect(await h.run()).toBeUndefined()
    expect(h.execute).toHaveBeenCalledTimes(3)
  })

  it.each([
    { second: '.ssh/source.jpg', risk: 'sensitive-path' },
    { second: '../outside/source.png', risk: 'outside-workspace' }
  ])('does not miss a $risk reference in the second slot', async ({ second, risk }) => {
    const h = imageRuntime({ read: 'allow' })
    h.event.input.referenced_image_paths = ['art/safe.png', second]
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'deny')
    expect(await h.run()).toMatchObject({ block: true })
    expect(h.permissions()[0]).toMatchObject({ policyCategories: ['network', 'write', 'read'], risks: [risk], canRemember: false })
    expect(h.select.mock.calls[1][1]).toEqual(['allow-once', 'deny'])
    expect(h.realpath).toHaveBeenCalledWith(resolve(PROJECT, second))
    expect(h.execute).not.toHaveBeenCalled()
  })

  it('canonicalizes every reference and deduplicates combined output/read risks without reading image bytes', async () => {
    const second = resolve(PROJECT, 'art/second.png')
    const third = resolve(PROJECT, 'art/third.jpg')
    const h = imageRuntime({ read: 'allow' }, {
      [second]: resolve(sep, 'outside', '.ssh', 'source.png'),
      [third]: resolve(sep, 'outside', '.git', 'source.jpg')
    })
    h.event.input.path = '.git/output.png'
    h.event.input.referenced_image_paths = ['art/safe.png', 'art/second.png', 'art/third.jpg']
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'allow-once')
    expect(await h.run()).toBeUndefined()
    expect(h.permissions()[0]).toMatchObject({ risks: ['sensitive-path', 'outside-workspace'], canRemember: false })
    for (const path of ['art/safe.png', 'art/second.png', 'art/third.jpg']) {
      expect(h.realpath).toHaveBeenCalledWith(resolve(PROJECT, path))
    }
    expect(h.readFileSync.mock.calls.every(([path]) => path === CONFIG)).toBe(true)
    expect(h.readFileSync).toHaveBeenCalled()
  })

  it('treats leading @ as literal for input images as well as the output', async () => {
    const h = imageRuntime({ read: 'ask' })
    h.event.input.path = '@.git/output.png'
    h.event.input.referenced_image_paths = ['@.git/source.png', '@art/original.jpg']
    await h.run()
    expect(h.permissions()[0]).toMatchObject({ risks: [], canRemember: true })
    expect(h.permissions()[0].detail).toContain('@.git/source.png')
    expect(h.realpath).toHaveBeenCalledWith(resolve(PROJECT, '@.git/source.png'))
    expect(h.realpath).not.toHaveBeenCalledWith(resolve(PROJECT, '.git/source.png'))
  })

  it('retains worktree policy inheritance without promising a wider image-reader root', async () => {
    const h = imageRuntime({ read: 'ask' })
    const worktree = resolve(sep, 'repo', '.pion-worktrees', 'app', 'feature-x')
    h.ctx.cwd = worktree
    h.event.input.referenced_image_paths = ['art/source.png']
    expect(await h.run()).toBeUndefined()
    expect(h.permissions()[0].policyCategories).toEqual(['network', 'write', 'read'])
    expect(h.permissions()[0].cwd).toBe(worktree)
    expect(h.permissions()[0].detail).toContain('读取仍仅限当前项目实际目录')
  })

  it.each([
    null, 'PRIVATE_BASE64', { payload: 'PRIVATE_BASE64' }, [null], [42],
    ['PRIVATE_BASE64'], ['art/safe.png', '../PRIVATE_BASE64.png'],
    ['a'.repeat(513) + '.png'], Array.from({ length: 6 }, () => 'art/source.png'),
    Array.from({ length: 5 }, () => `${'a'.repeat(200)}/${'b'.repeat(130)}.png`)
  ].map((references) => ({ references })))('fails closed on malformed reference parameters without echoing them (%j)', async ({ references }) => {
    const h = imageRuntime({ network: 'ask', read: 'deny' })
    h.event.input.referenced_image_paths = references
    const metadata = h.api.classify(h.event, h.ctx)
    expect(metadata.policyCategories).toEqual(['network', 'write', 'read'])
    expect(metadata.detail).toContain('参考输入：参数无效，执行将拒绝')
    expect(JSON.stringify(metadata)).not.toContain('PRIVATE_BASE64')
    expect(await h.run()).toMatchObject({ block: true })
    expect(h.execute).not.toHaveBeenCalled()
    expect(h.permissions()).toEqual([])
  })
})

// The generated gate is standalone JS: verify parity with pure shared admission
// instead of accidentally relying on an application path in the CLI extension.
describe('standalone image permission helpers', () => {
  it.each([
    undefined, [], ['art/source.png', './art/original.JPEG', '@art/source.jpg'],
    ['.ssh/source.png'], ['../outside.png'], ['/absolute.png'], ['C:/absolute.jpg'], ['a\\b.png'],
    ['nul.png'], ['art/con.jpg'], ['a./source.png'], ['a//source.png'], ['\ud800.png'],
    [`${'é'.repeat(128)}.png`], ['https://example.org/a.png'], ['art/source.gif'], [null],
    Array.from({ length: 6 }, () => 'source.png'),
    Array.from({ length: 5 }, () => `${'a'.repeat(200)}/${'b'.repeat(130)}.png`)
  ].map((value) => ({ value })))('matches shared reference-path validation for %j', ({ value }) => {
    const { api } = extensionRuntime({})
    let expected: string[]
    try { expected = validateImageReferencePaths(value) } catch {
      expect(() => api.validateImageReferencePaths(value)).toThrow()
      return
    }
    expect(api.validateImageReferencePaths(value)).toEqual(expected)
  })

  it.each([undefined, 'auto', '16x16', '1024x1536', '4096x3840', '4096x4096', '4097x1024', '1000x1000', '1024X1024', '16x64', 'PRIVATE_SIZE', null])('matches shared size admission without echoing invalid values (%j)', (value) => {
    const { api } = extensionRuntime({})
    let expected: string
    try { expected = resolveCodexImageRequestSize(value) } catch { expected = '参数无效，执行将拒绝' }
    expect(api.imageSizeLabel(value)).toBe(expected)
  })

  it.each([undefined, 'auto', 'low', 'medium', 'high', 'HIGH', 'PRIVATE_QUALITY', null])('matches shared quality admission without echoing invalid values (%j)', (value) => {
    const { api } = extensionRuntime({})
    let expected: string
    try { expected = resolveCodexImageRequestQuality(value) } catch { expected = '参数无效，执行将拒绝' }
    expect(api.imageQualityLabel(value)).toBe(expected)
  })
})

describe('tool permission cancellation', () => {
  it.each([
    { owner: 'main', stage: 'checkpoint' }, { owner: 'main', stage: 'permission' },
    { owner: 'subagent', stage: 'checkpoint' }, { owner: 'subagent', stage: 'permission' }
  ])('cancels $owner waiting for $stage without executing or accepting a late allow', async ({ owner, stage }) => {
    const h = imageRuntime({ network: 'ask' })
    const main = new AbortController()
    const child = new AbortController()
    h.ctx.signal = main.signal
    if (owner === 'subagent') delegate(h, child.signal)
    const controller = owner === 'subagent' ? child : main
    const opened = deferred<void>()
    const response = deferred<string | undefined>()
    h.select.mockImplementation((title, _choices, options) => {
      expect(options.signal).toBe(controller.signal)
      if (stage === 'permission' && title === RUN_CHECKPOINT_MARKER) return Promise.resolve('ready')
      options.signal!.addEventListener('abort', () => response.resolve(undefined), { once: true })
      opened.resolve()
      return response.promise
    })
    const pending = h.run()
    await opened.promise
    controller.abort()
    expect(await pending).toEqual({ block: true, reason: owner === 'subagent' ? '子代理已中止' : '工具调用已中止' })
    response.resolve('allow-session') // a late client response cannot revive the cancelled operation
    expect(h.execute).not.toHaveBeenCalled()
  })

  it.each(['main', 'subagent'] as const)('checks %s abort again after a late positive UI response and does not remember it', async (owner) => {
    const h = imageRuntime({ network: 'ask' })
    const main = new AbortController()
    const child = new AbortController()
    h.ctx.signal = main.signal
    if (owner === 'subagent') delegate(h, child.signal)
    const controller = owner === 'subagent' ? child : main
    const opened = deferred<void>()
    const response = deferred<string | undefined>()
    h.select.mockImplementation((title) => {
      if (title === RUN_CHECKPOINT_MARKER) return Promise.resolve('ready')
      opened.resolve()
      return response.promise // deliberately emulate a UI that races with cancellation
    })
    const pending = h.run()
    await opened.promise
    controller.abort()
    response.resolve('allow-session')
    expect(await pending).toMatchObject({ block: true })
    expect(h.execute).not.toHaveBeenCalled()
    h.ctx.signal = new AbortController().signal
    h.event.input = owner === 'subagent'
      ? { path: 'src/next.ts', content: '// mock child write' }
      : { prompt: 'Another mock landscape', path: 'art/next.png' }
    h.select.mockImplementation(async (title) => title === RUN_CHECKPOINT_MARKER ? 'ready' : 'deny')
    expect(await h.run()).toMatchObject({ block: true })
    expect(h.permissions()).toHaveLength(2)
    expect(h.execute).not.toHaveBeenCalled()
  })

  it.each(['main', 'subagent'] as const)('blocks an already aborted %s signal before checkpoint or permission UI', async (owner) => {
    const h = imageRuntime()
    const main = new AbortController()
    const child = new AbortController()
    h.ctx.signal = main.signal
    if (owner === 'subagent') delegate(h, child.signal)
    const controller = owner === 'subagent' ? child : main
    controller.abort()
    expect(await h.run()).toEqual({ block: true, reason: owner === 'subagent' ? '子代理已中止' : '工具调用已中止' })
    expect(h.select).not.toHaveBeenCalled()
    expect(h.execute).not.toHaveBeenCalled()
  })

  it('prefers the child symbol signal over an aborted parent context and preserves child metadata', async () => {
    const h = imageRuntime({ network: 'ask' })
    const main = new AbortController()
    main.abort()
    h.ctx.signal = main.signal
    const child = new AbortController()
    delegate(h, child.signal)
    expect(await h.run()).toBeUndefined()
    for (const [, , options] of h.select.mock.calls) expect(options.signal).toBe(child.signal)
    expect(h.permissions()[0]).toMatchObject({ subagent: true, cwd: PROJECT, sessionPath: SESSION })
    expect(h.execute).toHaveBeenCalledTimes(1)
    child.abort()
    expect(await h.run()).toEqual({ block: true, reason: '子代理已中止' })
    expect(h.execute).toHaveBeenCalledTimes(1)
  })
})
