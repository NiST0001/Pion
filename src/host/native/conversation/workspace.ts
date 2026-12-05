import { lstat, open, realpath } from 'node:fs/promises'
import { constants, type BigIntStats } from 'node:fs'
import { isAbsolute, join, relative, resolve, sep } from 'node:path'
import { parseProjects, type ProjectStore } from '../../../main/projects'
import { parseGitWorktrees, runGit } from '../../../main/git'
import { runGitBuffer } from '../../../main/git/process'
import {
  parseNativeWorkspaceParams,
  type NativeWorkspaceMethod,
  type NativeWorkspaceParameters,
  type NativeWorkspaceResponses
} from '../../../shared/desktop-protocol/native-workspace'

export type NativeWorkspaceAssertCurrent = () => void
/** Inject the existing store; this adapter owns no store, Agent or lifecycle. */
export interface NativeWorkspaceDependencies {
  projects: Pick<ProjectStore, 'listGrouped'>
}

function exactCwd(cwd: string): void {
  if (!isAbsolute(cwd) || resolve(cwd) !== cwd || cwd.includes('\0')) {
    throw new Error('Explicit canonical worktree cwd required')
  }
}

/** Check the owner after both successful and failed actual completion. No race/timeout. */
async function owned<T>(assertCurrent: NativeWorkspaceAssertCurrent, read: () => Promise<T>): Promise<T> {
  assertCurrent()
  try { return await read() } finally { assertCurrent() }
}

/**
 * GitService currently has no directory API. Reuse main/git's actual NUL registry
 * parser/runner, avoiding listBranchInfos' error-to-main fallback and any file scan.
 * Detached HEAD remains detached. No fetch, status, checkout or config writes.
 */
type WorkspaceLookupMethod = Exclude<NativeWorkspaceMethod, 'project.catalog'>
const workspaceGit = (cwd: string, argv: string[]) => runGit(cwd, argv, { trim: false })

async function readWorktreeRoot(cwd: string, assertCurrent: NativeWorkspaceAssertCurrent, git: typeof workspaceGit) {
  exactCwd(cwd)
  const output = await owned(assertCurrent, () => git(cwd, ['rev-parse', '--show-toplevel']))
  const root = output.replace(process.platform === 'win32' ? /\r?\n$/ : /\n$/, '')
  exactCwd(root)
  return root
}

async function readWorktreeRegistry(
  params: NativeWorkspaceParameters['project.worktrees'], assertCurrent: NativeWorkspaceAssertCurrent, git: typeof workspaceGit
): Promise<NativeWorkspaceResponses['project.worktrees']> {
  const root = params.cwd
  const output = await owned(assertCurrent, () => git(root, ['worktree', 'list', '--porcelain', '-z']))
  // Successful empty/malformed output is an error too; preserve the caller's old UI.
  if (!output.endsWith('\0')) throw new Error('Invalid Git worktree registry')
  const records = parseGitWorktrees(output)
  const seen = new Set<string>()
  for (const record of records) {
    exactCwd(record.path)
    if (seen.has(record.path)) throw new Error('Ambiguous Git worktree registry')
    seen.add(record.path)
  }
  if (!records[0] || !seen.has(root)) throw new Error('Requested worktree is not registered')
  const projectCwd = records[0].path
  assertCurrent()
  return {
    selectionRevision: params.selectionRevision, cwd: params.cwd, projectCwd,
    worktrees: records.map(record => ({
      cwd: record.path, projectCwd, isMain: record.path === projectCwd,
      isCurrent: record.path === params.cwd,
      ...(record.branch ? { gitBranch: record.branch } : {})
    }))
  }
}

/** Catalog uses the same registry semantics, with actual child/stdio close and
 * an explicit standalone outcome for registered directories outside a
 * worktree root, including ordinary projects inside a parent repository. */
const catalogCommonDir = new WeakMap<NativeWorkspaceResponses['project.worktrees'], string>()
const identity = (stat: BigIntStats) => `${stat.dev}:${stat.ino}`
const stamp = (stat: BigIntStats) => `${identity(stat)}:${stat.mode}:${stat.size}:${stat.mtimeNs}:${stat.ctimeNs}`
const named = (path: string) => lstat(path, { bigint: true })
async function directoryIdentity(cwd: string): Promise<string> {
  if (await realpath(cwd) !== cwd) throw new Error('Catalog directory alias')
  const dir = await named(cwd)
  if (!dir.isDirectory()) throw new Error('Catalog directory unavailable')
  return identity(dir)
}

export async function readCatalogWorktrees(cwd: string, assertCurrent: NativeWorkspaceAssertCurrent) {
  const noRepository = new Error('No Git repository for catalog cwd')
  try {
    if (['GIT_DIR', 'GIT_WORK_TREE', 'GIT_COMMON_DIR', 'GIT_CONFIG', 'GIT_CONFIG_PARAMETERS', 'GIT_CONFIG_COUNT',
      'GIT_CEILING_DIRECTORIES', 'GIT_DISCOVERY_ACROSS_FILESYSTEM'].some(key => process.env[key] !== undefined)) {
      throw new Error('Catalog Git discovery has environment overrides')
    }
    const git = async (dir: string, argv: string[]) => {
      try {
        const output = await runGitBuffer(dir, argv, { env: {
          LC_ALL: 'C', GIT_OPTIONAL_LOCKS: '0', GIT_NO_LAZY_FETCH: '1', GIT_TERMINAL_PROMPT: '0'
        } })
        return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(output)
      } catch (error) {
        if (argv[0] === 'rev-parse' && error instanceof Error
          && (/^fatal: not a git repository \(or any (?:of the )?parent(?: directories)?\): \.git$/.test(error.message)
            || (error.message.startsWith('fatal: not a git repository (or any parent up to mount point ')
              && error.message.endsWith(')\nStopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).')))) throw noRepository
        throw error
      }
    }
    const root = await readWorktreeRoot(cwd, assertCurrent, git)
    if (root !== cwd) {
      // Match ProjectStore: a registered subdirectory owns its own bucket.
      // A Git root at an unrelated path is still a failed topology lookup.
      const child = relative(root, cwd)
      if (child && !isAbsolute(child) && child !== '..' && !child.startsWith(`..${sep}`)) return null
      throw new Error('Requested cwd is not an exact Git worktree root')
    }
    const registry = await readWorktreeRegistry({ cwd, selectionRevision: 1 }, assertCurrent, git)
    const output = await owned(assertCurrent, () => git(cwd, ['rev-parse', '--path-format=absolute', '--git-common-dir']))
    const common = await owned(assertCurrent, async () => {
      const dir = await realpath(output.replace(process.platform === 'win32' ? /\r?\n$/ : /\n$/, ''))
      return `${dir}\0${await directoryIdentity(dir)}`
    })
    catalogCommonDir.set(registry, common)
    return registry
  } catch (error) {
    if (error === noRepository) return null
    throw error
  }
}

export interface CatalogRegistration {
  registered: ReadonlySet<string>
  verify(): Promise<void>
}

/** Capture disk-backed registration once per generation. The click only checks
 * this file's stamp; it never reruns the global grouped list or project scans. */
export async function captureCatalogRegistration(file: string): Promise<CatalogRegistration> {
  const before = await named(file)
  if (!before.isFile()) throw new Error('Catalog registration unavailable')
  const expected = stamp(before)
  const verify = async () => {
    if (stamp(await named(file)) !== expected) throw new Error('Catalog registration changed')
  }
  const handle = await open(file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
  try {
    if (stamp(await handle.stat({ bigint: true })) !== expected) throw new Error('Catalog registration changed')
    const records = parseProjects(JSON.parse(await handle.readFile('utf8')))
    if (stamp(await handle.stat({ bigint: true })) !== expected) throw new Error('Catalog registration changed')
    await verify()
    return { registered: new Set(records.map(record => record.cwd)), verify }
  } finally { await handle.close() }
}

/** Freeze only the registry evidence for this exact branch, then recheck at
 * most its own root and the captured registered root on explicit click. */
export async function captureCatalogWorktree(projectCwd: string, cwd: string,
  registry: NativeWorkspaceResponses['project.worktrees'] | null, registration: CatalogRegistration, guard: NativeWorkspaceAssertCurrent
): Promise<((check: NativeWorkspaceAssertCurrent) => Promise<void>) | undefined> {
  const registered = registration.registered.has(projectCwd) ? projectCwd
    : registry?.worktrees.find(tree => registration.registered.has(tree.cwd))?.cwd
  if (!registered || (!registry && projectCwd !== cwd)) return
  const common = registry && catalogCommonDir.get(registry)
  if (registry && !common) return
  const worktreeIdentity = async (root: string) => {
    const directory = await directoryIdentity(root)
    if (common === null) return directory
    const marker = await named(join(root, '.git'))
    if (!marker.isDirectory() && !marker.isFile()) throw new Error('Catalog worktree marker unavailable')
    return `${directory}\0${marker.isDirectory() ? identity(marker) : stamp(marker)}`
  }
  const initial = await owned(guard, () => worktreeIdentity(cwd))
  const ownerDirectory = registered === cwd ? initial : await owned(guard, () => worktreeIdentity(registered))
  return async check => {
    const verifyRoot = async (root: string, expected: string) => {
      if (await owned(check, () => worktreeIdentity(root)) !== expected) throw new Error('Catalog worktree changed')
      const actual = await readCatalogWorktrees(root, check)
      if (common === null ? actual !== null : !actual || actual.projectCwd !== projectCwd
        || catalogCommonDir.get(actual) !== common || !actual.worktrees.some(tree => tree.cwd === cwd)
        || !actual.worktrees.some(tree => tree.cwd === registered)) throw new Error('Catalog Git ownership changed')
      if (await owned(check, () => worktreeIdentity(root)) !== expected) throw new Error('Catalog worktree changed')
    }
    if (registered !== cwd) await verifyRoot(registered, ownerDirectory)
    await verifyRoot(cwd, initial)
  }
}

/**
 * Parent agent-service calls request(method, JSON.stringify(params), assertCurrent)
 * inside its existing owner.run / profile writer fence. Keep the actual Promise
 * admitted through shutdown; retirement only rejects publication, never ends Git.
 * Rejections propagate unchanged (no empty-list fallback or retained UI mutation).
 */
export function createNativeWorkspaceService({ projects }: NativeWorkspaceDependencies) {
  return {
    async request<M extends WorkspaceLookupMethod>(
      method: M, rawParams: unknown, assertCurrent: NativeWorkspaceAssertCurrent
    ): Promise<NativeWorkspaceResponses[M]> {
      assertCurrent()
      const params = parseNativeWorkspaceParams(method, rawParams)
      let response: NativeWorkspaceResponses[WorkspaceLookupMethod]
      if (method === 'project.list') {
        const records = await owned(assertCurrent, () => projects.listGrouped())
        response = {
          selectionRevision: params.selectionRevision,
          // Whitelist wire fields rather than leaking historical unknown metadata.
          projects: records.map(({ cwd, name, addedAt, lastUsedAt }) => ({ cwd, name, addedAt, lastUsedAt }))
        }
      } else {
        const worktree = params as NativeWorkspaceParameters['project.worktrees']
        const root = await readWorktreeRoot(worktree.cwd, assertCurrent, workspaceGit)
        if (root !== worktree.cwd) throw new Error('Requested cwd is not an exact Git worktree root')
        response = await readWorktreeRegistry(worktree, assertCurrent, workspaceGit)
      }
      assertCurrent()
      return response as NativeWorkspaceResponses[M]
    }
  }
}
