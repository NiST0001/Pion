import { createHash, randomUUID } from 'node:crypto'
import { constants, lstatSync, realpathSync, statSync, type BigIntStats } from 'node:fs'
import { lstat, open, readdir, readlink, realpath, rename, unlink } from 'node:fs/promises'
import { dirname, isAbsolute, resolve, sep } from 'node:path'
import type { CommandRunner } from '../../../main/command-runner'
import { readGitConflictBytes, type ConflictPreview, type GitService } from '../../../main/git-service'
import { MAX_CONFLICT_TEXT } from '../../../main/git/constants'
import { parseGitWorktrees } from '../../../main/git'
import { parsePorcelainV2 } from '../../../main/git/parsers'
import { withReadonlyGitRunner, type ReadonlyGitRunner, type GitProcessOptions } from '../../../main/git/process'
import type { NativeGitConflictIntent, NativeGitConflictWrite, NativeP4GitPorts } from './git'
import { NATIVE_GIT_CONFLICT_TEXT_BYTES, type NativeGitConflictArgs, type NativeGitSnapshot, type NativeGitMutationArgs, type NativeGitWorktreeArgs, type NativeGitWorktreeOperation, type NativeGitSelectionArgs } from '../../../shared/desktop-protocol/native-p4-git'
import { GIT_COMMIT_TREE_PAGE_SIZE } from '../../../shared/git-commit-tree'
import { GitMetadataCloseUnknown } from '../../../main/git/commit-tree'
import { invokeNativeWorktreeLifecycle, NativeWorktreeLifecycleCloseUnknown, type NativeWorktreeLifecyclePort } from './worktrees'
import { NativeWorktreeHookCloseUnknown, takeNativeWorktreeClosedFailure } from './worktree-helper'

const ENV = Object.freeze({ GIT_NO_LAZY_FETCH: '1', GIT_NO_REPLACE_OBJECTS: '1', GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0', GIT_PAGER: 'cat', GIT_LITERAL_PATHSPECS: '1' })
const CONFIG = ['--no-lazy-fetch', '--no-pager', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', '-c', 'diff.external=', '-c', 'core.hooksPath=/dev/null']
const FILTER_QUERY = ['config', '--null', '--name-only', '--get-regexp', '^filter\\..*\\.(clean|smudge|process|required)$']
const OPERATION_STATE = ['MERGE_HEAD', 'MERGE_MSG', 'MERGE_MODE', 'MERGE_AUTOSTASH', 'AUTO_MERGE', 'ORIG_HEAD', 'CHERRY_PICK_HEAD', 'REVERT_HEAD', 'rebase-merge', 'rebase-apply', 'sequencer']
const READS = new Set(['rev-parse', 'status', 'ls-files', 'diff', 'for-each-ref', 'worktree', 'config'])
const HASH = '(?:[0-9a-f]{40}|[0-9a-f]{64})'
const HISTORY_READS = new Set(['symbolic-ref', 'show-ref', 'cat-file', 'log'])
const REF_FORMAT = '%(refname)%00%(objectname)%00%(objecttype)%00%(*objectname)%00%(*objecttype)%00'
const COMMIT_FORMAT = '%H%x00%P%x00%s%x00%an%x00%aI'
const sameArgs = (args: string[], expected: string[]): boolean => JSON.stringify(args) === JSON.stringify(expected)
/** Only the existing commit-tree helper's fixed read grammar is admitted. */
function historyArgs(args: string[], input: string | Buffer | undefined): boolean {
  const [command, ...rest] = args
  if (command !== 'log' && input !== undefined) return false
  if (command === 'rev-parse') return sameArgs(rest, ['--show-toplevel'])
    || sameArgs(rest, ['--path-format=absolute', '--git-path', 'shallow'])
    || (rest.length === 2 && rest[0] === '--verify' && (rest[1] === 'HEAD^{commit}' || new RegExp(`^${HASH}\\^\\{\\}$`).test(rest[1])))
  if (command === 'symbolic-ref') return sameArgs(rest, ['--quiet', 'HEAD'])
  if (command === 'show-ref') return rest.length === 4 && sameArgs(rest.slice(0, 3), ['--verify', '--quiet', '--'])
    && /^refs\/heads\/[^\x00-\x20\x7f]+$/.test(rest[3]) && !rest[3].includes('..')
  if (command === 'cat-file') return rest.length === 2 && rest[0] === '-t' && new RegExp(`^${HASH}$`).test(rest[1])
  if (command === 'for-each-ref') return sameArgs(rest, ['--sort=refname', `--format=${REF_FORMAT}`, 'refs/heads/', 'refs/remotes/', 'refs/tags/'])
  if (command !== 'log' || typeof input !== 'string' || Buffer.byteLength(input) > 4 * 1024 * 1024
    || !new RegExp(`^(?:${HASH}\\n)+$`).test(input)) return false
  const tips = input.slice(0, -1).split('\n')
  if (tips.some(hash => hash.length !== tips[0].length) || new Set(tips).size !== tips.length) return false
  const skip = rest[9]
  if (!/^--skip=(?:0|[1-9][0-9]*)$/.test(skip ?? '')) return false
  const offset = Number(skip.slice('--skip='.length))
  return Number.isSafeInteger(offset) && offset <= 0x7fff_ffff - GIT_COMMIT_TREE_PAGE_SIZE
    && sameArgs(rest, ['--no-color', '--no-decorate', '--no-notes', '--no-show-signature', '--no-patch', '--topo-order', '-z',
      `--format=${COMMIT_FORMAT}`, `--max-count=${GIT_COMMIT_TREE_PAGE_SIZE + 1}`, skip, '--stdin'])
}
const digest = (value: string | Buffer): string => createHash('sha256').update(value).digest('hex')
const inode = (s: BigIntStats): string => `${s.dev}:${s.ino}`
const fileVersion = (s: BigIntStats): string => `${inode(s)}:${s.mode}:${s.size}:${s.mtimeNs}`
const entryStamp = (s?: BigIntStats): string => s ? `${fileVersion(s)}:${s.ctimeNs}` : 'missing'
const entry = (path: string) => lstatSync(path, { bigint: true, throwIfNoEntry: false })
const missing = (error: unknown): boolean => (error as NodeJS.ErrnoException)?.code === 'ENOENT'
type ConflictSourceFacts = { recheckAdmin(): Promise<void>; files: ReadonlyMap<string, string> }
const exact = (cwd: string): void => {
  if (!isAbsolute(cwd) || resolve(cwd) !== cwd || cwd.includes('\0')) throw new Error('Exact Git cwd required')
}

/** Central owns both injected services. This adapter drains only its own reads.
 * Metadata uses UTF-8 chunks. Conflict stage objects use byte-preserving stdout.
 * History reuses main/git's original snapshot/ref/revision pagination through the
 * same scoped runner, with fixed read argv and bounded hash-only stdin. */
export function createNativeP4GitSource(options: {
  git: Pick<GitService, 'getStatus' | 'getDiff' | 'getCommitTree'> & Partial<Pick<GitService,
    'stagePaths' | 'unstagePaths' | 'commit' | 'discardPaths' | 'readConflict' | 'resolveConflict' | 'continueOperation' | 'abortOperation'>> & {
    applySelection?(request: Parameters<GitService['applySelection']>[0], nativeGuard?: () => Promise<void>): ReturnType<GitService['applySelection']>
  }
  /** Pure current-policy / actual backend and lifecycle checks. Missing gates close writes. */
  assertTrusted?(cwd: string): void
  assertMutationReady?(cwd: string): void
  worktreeLifecycle?: NativeWorktreeLifecyclePort
  runner: Pick<CommandRunner, 'run'>
  assertCurrent(): void
}): NativeP4GitPorts & { retire(): void; shutdown(): Promise<void> } {
  let retired = false
  let quarantined = false
  const pending = new Set<Promise<unknown>>()
  const heldHandles = new Set<Awaited<ReturnType<typeof open>>>()
  const unknown = new Promise<never>(() => {})
  const live = (): void => {
    options.assertCurrent()
    if (retired || quarantined) throw new Error('Git source retired or close unknown')
  }
  function owned<T>(read: () => Promise<T>): Promise<T> {
    live()
    const call = Promise.resolve().then(read).then(
      value => quarantined ? unknown : value,
      error => { if (quarantined) return unknown; throw error }
    ).finally(() => options.assertCurrent())
    pending.add(call)
    void call.finally(() => pending.delete(call)).catch(() => {})
    return call
  }
  const command: ReadonlyGitRunner = async (cwd, args, processOptions) => {
    live(); exact(cwd)
    // Only this exact global prefix is emitted by the original history helper.
    const history = args[0] === '--no-lazy-fetch'
    if (history) args = args.slice(1)
    if (history ? !historyArgs(args, processOptions.input) : (!READS.has(args[0]) || HISTORY_READS.has(args[0])
      || (args[0] === 'config' && !sameArgs(args, FILTER_QUERY))
      || (args[0] === 'worktree' && !sameArgs(args.slice(1), ['list', '--porcelain', '-z'])) || processOptions.input !== undefined)) {
      throw new Error('Unsupported offline Git command')
    }
    const filters = args[0] === 'status' || args[0] === 'diff' ? await disabledFilters(cwd) : []
    const argv = [...CONFIG, ...filters, args[0], ...(args[0] === 'diff' ? ['--no-ext-diff', '--no-textconv', '--ignore-submodules=all'] : args[0] === 'status' ? ['--ignore-submodules=all'] : []), ...args.slice(1)]
    return executeCommand(cwd, argv, processOptions)
  }
  async function disabledFilters(cwd: string): Promise<string[]> {
    const keys = (await command(cwd, FILTER_QUERY, { allowExitCodes: [0, 1] })).toString('utf8').split('\0').filter(Boolean)
    const names = new Set<string>()
    for (const key of keys) {
      const match = /^filter\.([A-Za-z0-9._-]+)\.(?:clean|smudge|process|required)$/i.exec(key)
      if (!match) throw new Error('Unsupported Git filter configuration')
      names.add(match[1])
    }
    return [...names].flatMap(name => [['clean', ''], ['smudge', ''], ['process', ''], ['required', 'false']]
      .flatMap(([key, value]) => ['-c', `filter.${name}.${key}=${value}`]))
  }
  // Reads and explicitly scoped writes share the exact actual-close/stdio pipeline.
  async function executeCommand(cwd: string, argv: string[], processOptions: GitProcessOptions, closed?: (success: boolean) => void,
    output?: 'raw-stage' | 'literal-index'): Promise<Buffer> {
    let stdout = '', stderr = '', bytes = 0, overflow = false
    const raw: Buffer[] = []
    const count = (length: number) => {
      bytes += length
      // CommandRunner requests termination on callback failure and joins actual close.
      if (bytes > 32 * 1024 * 1024) { overflow = true; throw new Error('Git output exceeds shared budget') }
    }
    const result = await options.runner.run(`native-p4-git-${randomUUID()}`, {
      executable: 'git', args: argv, cwd, timeoutMs: processOptions.timeoutMs ?? 30_000,
      env: { ...processOptions.env, ...ENV, ...(output === 'literal-index' ? { GIT_LITERAL_PATHSPECS: '0' } : {}) },
      ...(processOptions.input !== undefined ? { input: processOptions.input } : {})
    }, chunk => {
      if (overflow) return
      count(Buffer.byteLength(chunk.text))
      if (chunk.stream === 'stdout') stdout += chunk.text
      else stderr += chunk.text
    }, output === 'raw-stage' ? chunk => {
      if (overflow) return
      count(chunk.byteLength)
      raw.push(chunk)
    } : undefined).catch(error => {
      quarantined = true
      pending.add(unknown)
      throw error
    })
    if (result.closeReceipt?.version !== 1 || result.closeReceipt.boundary !== 'child-and-stdio-closed') {
      quarantined = true
      pending.add(unknown)
      throw new Error('Git child/stdio close unknown; source quarantined')
    }
    closed?.(result.exitCode === 0 && !result.cancelled && !result.timedOut && !result.spawnError && !result.signal)
    live()
    if (overflow || stdout.includes('\ufffd') || stderr.includes('\ufffd') || (output === 'raw-stage' && stdout)) throw new Error('Unsupported Git output encoding or size')
    if (result.cancelled || result.timedOut || result.spawnError || result.signal || !(processOptions.allowExitCodes ?? [0]).includes(result.exitCode ?? -1)) {
      // Preserve the original commit-tree exitOne contract. Nonempty stderr,
      // timeout/cancel/stream failures always remain errors, including exit 1.
      throw Object.assign(new Error('Git command failed; repository may have changed; refresh review'), {
        code: result.exitCode, stdout, stderr,
        killed: result.cancelled || result.timedOut || Boolean(result.spawnError), signal: result.signal
      })
    }
    return output === 'raw-stage' ? Buffer.concat(raw) : Buffer.from(stdout)
  }
  const boundCommand = (cwd: string): ReadonlyGitRunner => (actual, args, processOptions) => {
    if (actual !== cwd) throw new Error('Git helper changed the requested root')
    return command(actual, args, processOptions)
  }
  const text = async (cwd: string, args: string[]): Promise<string> => (await command(cwd, args, {})).toString('utf8')
  const line = (value: string): string => value.replace(/\r?\n$/, '')
  async function registry(cwd: string) {
    const raw = await text(cwd, ['worktree', 'list', '--porcelain', '-z'])
    if (!raw.endsWith('\0\0')) throw new Error('Malformed Git worktree registry')
    for (const block of raw.slice(0, -2).split('\0\0')) {
      const fields = block.split('\0')
      if (!fields[0].startsWith('worktree ') || fields.filter(f => f.startsWith('worktree ')).length !== 1
        || fields.filter(f => f.startsWith('HEAD ')).length !== 1
        || fields.filter(f => f.startsWith('branch ') || f === 'detached').length !== 1
        || fields.some(f => !/^(worktree .+|HEAD (?:[0-9a-f]{40}|[0-9a-f]{64})|branch refs\/heads\/.+|detached|locked(?: .*)?|prunable(?: .*)?)$/s.test(f))) throw new Error('Malformed Git worktree record')
    }
    const records = parseGitWorktrees(raw)
    const seen = new Set<string>()
    for (const record of records) { exact(record.path); if (seen.has(record.path)) throw new Error('Duplicate Git worktree'); seen.add(record.path) }
    if (!records.length || !seen.has(cwd)) throw new Error('Git worktree registration missing')
    return { raw, records }
  }
  async function readOrdinary<T>(path: string, before: BigIntStats, read: (fd: Awaited<ReturnType<typeof open>>) => Promise<T>): Promise<T> {
    const fd = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    heldHandles.add(fd)
    try {
      if (!before.isFile() || entryStamp(await fd.stat({ bigint: true })) !== entryStamp(before)) throw new Error('Git file identity changed')
      const value = await read(fd)
      if (entryStamp(await fd.stat({ bigint: true })) !== entryStamp(before)) throw new Error('Git file changed')
      return value
    } finally { await closeOwned(fd) }
  }
  async function fileStamp(path: string, allowSpecial = false): Promise<string> {
    const before = await lstat(path, { bigint: true })
    let content: string
    if (before.isSymbolicLink()) content = `link:${await readlink(path)}`
    else if (before.isFile()) {
      content = await readOrdinary(path, before, async fd => {
        const hash = createHash('sha256')
        for await (const chunk of fd.createReadStream({ autoClose: false })) hash.update(chunk)
        return hash.digest('hex')
      })
    } else if (before.isDirectory()) {
      if (process.platform !== 'linux') throw new Error('Native directory source requires Linux no-follow directory handles')
      const fd = await open(path, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW)
      heldHandles.add(fd)
      try {
        if (entryStamp(await fd.stat({ bigint: true })) !== entryStamp(before)) throw new Error('Git directory identity changed')
        const anchored = `/proc/self/fd/${fd.fd}`
        const entries = (await readdir(anchored)).sort()
        const hash = createHash('sha256')
        for (const name of entries) {
          if (name.includes('\ufffd')) throw new Error('Unsupported Git source filename encoding')
          hash.update(name).update('\0').update(await fileStamp(`${anchored}/${name}`)).update('\0')
        }
        if (JSON.stringify(entries) !== JSON.stringify((await readdir(anchored)).sort())) throw new Error('Git ignored directory changed')
        content = `directory:${hash.digest('hex')}`
      } finally { await closeOwned(fd) }
    } else if (allowSpecial) content = 'special' // Stamp identity/mode without opening devices, FIFOs or sockets.
    else throw new Error('Git special source unsupported')
    if (entryStamp(await lstat(path, { bigint: true })) !== entryStamp(before)) throw new Error('Git source changed')
    return `${entryStamp(before)}:${content}`
  }
  async function closeOwned(fd: Awaited<ReturnType<typeof open>>): Promise<void> {
    try { await fd.close(); heldHandles.delete(fd) }
    catch (error) { quarantined = true; pending.add(unknown); throw error }
  }
  async function anchoredPath<T>(cwd: string, path: string, action: (anchored: string, rootIdentity: string) => Promise<T>): Promise<T> {
    if (process.platform !== 'linux' || !path.startsWith(cwd + sep)) throw new Error('Linux root-scoped no-follow filesystem required')
    const components = path.slice(cwd.length + 1).split(sep)
    if (components.some(p => !p || p === '.' || p === '..')) throw new Error('Unsafe filesystem selection')
    const handles: Awaited<ReturnType<typeof open>>[] = []
    try {
      let dir = cwd
      for (const component of ['', ...components.slice(0, -1)]) {
        const fd = await open(component ? `${dir}/${component}` : dir, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW)
        heldHandles.add(fd); handles.push(fd); dir = `/proc/self/fd/${fd.fd}`
      }
      const root = await handles[0].stat({ bigint: true })
      return await action(`${dir}/${components.at(-1)}`, digest(`${cwd}\0${root.dev}:${root.ino}`))
    } finally {
      const settled = await Promise.allSettled(handles.reverse().map(closeOwned))
      const failed = settled.find((r): r is PromiseRejectedResult => r.status === 'rejected')
      if (failed) throw failed.reason
    }
  }
  const workingStamp = (cwd: string, path: string, allowSpecial = false): Promise<string> => anchoredPath(cwd, path, anchored => fileStamp(anchored, allowSpecial))
  function assertWorkingParent(parent: string, identity: string): void {
    const current = entry(parent)
    if (!current?.isDirectory() || inode(current) !== identity || realpathSync(parent) !== parent) {
      throw new Error('Conflict parent identity changed')
    }
  }
  function assertAnchoredParent(anchored: string, target: string): string {
    const identity = inode(statSync(dirname(anchored), { bigint: true }))
    assertWorkingParent(dirname(target), identity)
    return identity
  }
  // Read or inspect only relative to held directory handles. Recheck the
  // ordinary path after closing them, and again just before add if applicable.
  async function inspectConflictWorking<T>(cwd: string, target: string, stamp: string,
    inspect: (before: BigIntStats | undefined, anchored?: string) => Promise<T>) {
    let entered = false, observed: BigIntStats | undefined, parentIdentity: string | undefined
    let value: T
    try {
      value = await anchoredPath(cwd, target, async (anchored, identity) => {
        entered = true
        if (identity !== stamp) throw new Error('Conflict root identity changed')
        parentIdentity = assertAnchoredParent(anchored, target)
        observed = entry(anchored)
        const result = await inspect(observed, anchored)
        assertAnchoredParent(anchored, target)
        if (entryStamp(entry(anchored)) !== entryStamp(observed)) throw new Error('Conflict working file changed; refresh review')
        return result
      })
    } catch (error) {
      if (entered || !missing(error)) throw error
      // Only a missing ancestor (before inspecting the leaf) is an absent file.
      value = await inspect(undefined)
    }
    const recheck = () => {
      if (parentIdentity) assertWorkingParent(dirname(target), parentIdentity)
      else if (entry(dirname(target))) throw new Error('Conflict missing parent changed; refresh review')
      if (entryStamp(entry(target)) !== entryStamp(observed)) throw new Error('Conflict working file changed; refresh review')
    }
    recheck()
    return { value, recheck }
  }
  async function noFollowParents(cwd: string, path: string): Promise<void> {
    if (!path.startsWith(cwd + sep)) throw new Error('Git path outside root')
    let parent = cwd
    for (const part of path.slice(cwd.length + 1).split(sep).slice(0, -1)) {
      parent = resolve(parent, part)
      const stat = await lstat(parent)
      if (!stat.isDirectory() || stat.isSymbolicLink() || await realpath(parent) !== parent) throw new Error('Git source symlink ancestor refused')
    }
  }
  async function capture(cwd: string, retainFacts?: (facts: ConflictSourceFacts) => void) {
    exact(cwd)
    if (await realpath(cwd) !== cwd || line(await text(cwd, ['rev-parse', '--show-toplevel'])) !== cwd) throw new Error('Canonical Git root required')
    const root = await lstat(cwd, { bigint: true })
    if (!root.isDirectory() || root.isSymbolicLink()) throw new Error('Git root identity unavailable')
    async function metadata() {
      return [await registry(cwd), await text(cwd, ['status', '--porcelain=v2', '-z', '--branch', '--untracked-files=all', '--ignored=matching']),
        await text(cwd, ['ls-files', '--stage', '-z']), await text(cwd, ['for-each-ref', '--format=%(refname)%00%(objectname)%00']),
        await text(cwd, ['ls-files', '--cached', '--others', '--exclude-standard', '-z']),
        await text(cwd, ['ls-files', '--others', '--ignored', '--exclude-standard', '-z'])] as const
    }
    const before = await metadata()
    const hash = createHash('sha256').update(JSON.stringify(before))
    // Git may collapse ignored directories. Hash their entire actual tree too,
    // including empty directories; symlinks retain link text and stay untraversed.
    const ignoredDirectories = before[1].split('\0').filter(token => token.startsWith('! ') && token.endsWith('/')).map(token => token.slice(2, -1))
    const names = [...new Set([...((before[4] + before[5]).split('\0').filter(Boolean)), ...ignoredDirectories])].sort()
    const conflicts = new Set(parsePorcelainV2(before[1]).files.filter(file => file.conflicted).map(file => resolve(cwd, file.path)))
    const fileReceipts = new Map<string, string>()
    for (const name of names) {
      const path = resolve(cwd, name)
      if (!path.startsWith(cwd + sep) || name.split('/').includes('..')) throw new Error('Unsafe Git source path')
      // Missing tracked parents remain missing; symlink ancestors are never read.
      let value: string
      try { value = await workingStamp(cwd, path, conflicts.has(path)) } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
        value = 'missing'
      }
      fileReceipts.set(path, value)
      hash.update('\0').update(name).update('\0').update(value)
    }
    const indexPath = line(await text(cwd, ['rev-parse', '--path-format=absolute', '--git-path', 'index']))
    exact(indexPath)
    const gitDir = line(await text(cwd, ['rev-parse', '--absolute-git-dir']))
    exact(gitDir)
    if (await realpath(gitDir) !== gitDir) throw new Error('Canonical Git metadata directory required')
    async function adminReceipt(): Promise<string> {
      const dir = await lstat(gitDir, { bigint: true })
      if (!dir.isDirectory() || dir.isSymbolicLink()) throw new Error('Git metadata directory unavailable')
      const stamps = [`${gitDir}\0${dir.dev}:${dir.ino}`]
      for (const path of [indexPath, ...OPERATION_STATE.map(marker => resolve(gitDir, marker))]) {
        try {
          if ((await lstat(path)).isSymbolicLink()) throw new Error('Git operation metadata symlink refused')
          stamps.push(await fileStamp(path))
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
          stamps.push('missing')
        }
      }
      return JSON.stringify(stamps)
    }
    const adminBefore = await adminReceipt()
    hash.update(adminBefore)
    for (const [path, expected] of fileReceipts) {
      let actual: string
      try { actual = await workingStamp(cwd, path, conflicts.has(path)) } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
        actual = 'missing'
      }
      if (actual !== expected) throw new Error('Git file changed during capture')
    }
    const after = await metadata()
    if (adminBefore !== await adminReceipt()) throw new Error('Git index or operation changed during capture')
    const rootAfter = await lstat(cwd, { bigint: true })
    if (JSON.stringify(before) !== JSON.stringify(after) || root.dev !== rootAfter.dev || root.ino !== rootAfter.ino || await realpath(cwd) !== cwd) throw new Error('Git source changed during capture')
    retainFacts?.({ files: fileReceipts, async recheckAdmin() {
      if (adminBefore !== await adminReceipt()) throw new Error('Git index or operation changed before conflict publication')
    } })
    return { root: cwd, stamp: digest(`${cwd}\0${root.dev}:${root.ino}`), revision: hash.digest('hex') }
  }
  const conflictPathGuard = (cwd: string, path: string, ordinaryWorkingFile: boolean): void => {
    const selected = resolve(cwd, path)
    if (!selected.startsWith(cwd + sep) || selected !== `${cwd}${sep}${path}`) throw new Error('Conflict path outside selected root')
    try {
      let parent = cwd
      for (const part of path.split('/').slice(0, -1)) {
        parent = resolve(parent, part)
        const stat = lstatSync(parent)
        if (!stat.isDirectory() || stat.isSymbolicLink()) throw new Error('Conflict symlink ancestor refused')
      }
      if (ordinaryWorkingFile) {
        const stat = lstatSync(selected)
        if (!stat.isFile() || stat.isSymbolicLink() || stat.size > NATIVE_GIT_CONFLICT_TEXT_BYTES) throw new Error('Conflict preview requires a bounded ordinary working file')
      }
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
    }
  }
  function conflictGuard(cwd: string, args: NativeGitSnapshot, assertCaptured: () => void): void {
    live(); exact(cwd); assertCaptured()
    const root = lstatSync(cwd, { bigint: true })
    if (args.root !== cwd || realpathSync(cwd) !== cwd || !root.isDirectory() || digest(`${cwd}\0${root.dev}:${root.ino}`) !== args.stamp) {
      throw new Error('Git conflict root identity changed')
    }
  }
  async function verifyConflictSource(cwd: string, args: NativeGitSnapshot, retainFacts?: (facts: ConflictSourceFacts) => void): Promise<void> {
    const source = await capture(cwd, retainFacts)
    if (source.root !== args.root || source.stamp !== args.stamp || source.revision !== args.revision) throw new Error('Git conflict source stale')
  }
  const conflictCommand = (cwd: string, path: string | undefined, guard: () => void): ReadonlyGitRunner => async (actual, argv, processOptions) => {
    if (actual !== cwd || processOptions.input !== undefined) throw new Error('Unsupported Git conflict read')
    guard()
    let result: Buffer
    if (path && sameArgs(argv, ['ls-files', '--unmerged', '-z', '--', `:(literal)${path}`])) {
      result = await executeCommand(cwd, [...CONFIG, ...argv], processOptions, undefined, 'literal-index')
    } else if (path && [1, 2, 3].some(stage => sameArgs(argv, ['cat-file', '-s', `:${stage}:${path}`]))) {
      result = await executeCommand(cwd, [...CONFIG, ...argv], processOptions)
    } else if (path && [1, 2, 3].some(stage => sameArgs(argv, ['show', `:${stage}:${path}`]))) {
      result = await executeCommand(cwd, [...CONFIG, 'show', '--no-ext-diff', '--no-textconv', argv[1]], processOptions, undefined, 'raw-stage')
    } else {
      const statusRead = sameArgs(argv, ['rev-parse', '--show-toplevel'])
        || (argv.length === 3 && argv[0] === 'rev-parse' && argv[1] === '--git-path' && OPERATION_STATE.includes(argv[2]))
        || sameArgs(argv, ['status', '--porcelain=v2', '-z', '--branch', '--untracked-files=all'])
        || sameArgs(argv, ['ls-files', '--stage', '-z'])
        || sameArgs(argv, ['diff', '--numstat', '-z', '--no-ext-diff', '--no-textconv'])
        || sameArgs(argv, ['diff', '--cached', '--numstat', '-z', '--no-ext-diff', '--no-textconv'])
      if (!statusRead) throw new Error('Unsupported Git conflict read')
      result = await command(cwd, argv, processOptions)
    }
    guard()
    return result
  }
  async function readConflict(cwd: string, args: NativeGitConflictArgs, assertCaptured: () => void) {
    if (!options.git.readConflict) throw new Error('Original Git conflict read unavailable')
    const guard = () => { conflictGuard(cwd, args, assertCaptured); conflictPathGuard(cwd, args.path, false) }
    guard()
    const target = resolve(cwd, args.path)
    let files: ConflictSourceFacts['files'] | undefined
    let recheckWorking: (() => void) | undefined
    await verifyConflictSource(cwd, args, facts => { files = facts.files })
    guard()
    const result = await withReadonlyGitRunner(conflictCommand(cwd, args.path, guard), () => options.git.readConflict!(cwd, args.path, async (root, path) => {
      const expected = files?.get(target)
      if (root !== cwd || path !== args.path || expected === undefined) throw new Error('Conflict working read lacks its captured source')
      guard()
      const { value, recheck } = await inspectConflictWorking<ConflictPreview>(cwd, target, args.stamp, async (before, anchored) => {
        if (!before && expected === 'missing') return {}
        if (!before || !anchored || !expected.startsWith(`${entryStamp(before)}:`)) throw new Error('Conflict working source stale')
        if (!before.isFile()) return { binary: true }
        if (before.size > BigInt(MAX_CONFLICT_TEXT)) return { truncated: true }
        const bytes = await readOrdinary(anchored, before, fd => readGitConflictBytes(fd, Number(before.size)))
        if (`${entryStamp(before)}:${digest(bytes)}` !== expected) throw new Error('Conflict working source stale')
        return { bytes }
      })
      guard(); recheck()
      recheckWorking = recheck
      return value
    }))
    guard(); recheckWorking?.()
    return result
  }
  async function mutateConflict(cwd: string, intent: NativeGitConflictIntent, assertCaptured: () => void): Promise<NativeGitConflictWrite> {
    const { operation, args } = intent
    const selection = intent.operation === 'resolveConflict' ? intent.args : undefined
    const guard = () => {
      conflictGuard(cwd, args, assertCaptured); mutationReady(cwd)
      if (selection) conflictPathGuard(cwd, selection.path, selection.strategy === 'content')
    }
    guard()
    if (!options.git[operation]) throw new Error('Original Git conflict mutation unavailable')
    const filters = await disabledFilters(cwd)
    await verifyConflictSource(cwd, args)
    guard()
    const read = conflictCommand(cwd, selection?.path, guard)
    const checkout = selection && selection.strategy !== 'content'
      ? ['checkout-index', '--force', selection.strategy === 'ours' ? '--stage=2' : '--stage=3', '--', selection.path] : undefined
    const write = intent.operation === 'resolveConflict' ? ['add', '-A', '--', intent.args.path]
      : [intent.active, operation === 'continueOperation' ? '--continue' : '--abort']
    let checkoutUsed = false, fsUsed = false, writeUsed = false, completed = false, cleanupUnconfirmed = false
    let effect: { kind: 'missing' } | { kind: 'content'; version: string; bytes: Buffer } | undefined
    let recheckAdmin: (() => Promise<void>) | undefined
    const verifyBeforeWorktree = () => verifyConflictSource(cwd, args, facts => { recheckAdmin = facts.recheckAdmin })
    const writeWorking = async (root: string, path: string, content?: string): Promise<void> => {
      if (root !== cwd || !selection || path !== selection.path || fsUsed || checkoutUsed || writeUsed
        || (selection.strategy === 'content' ? content !== selection.content : content !== undefined)) throw new Error('Conflict filesystem intent changed')
      fsUsed = true
      const target = resolve(cwd, path)
      if (content === undefined) {
        // A missing parent has no leaf to unlink. Keep other lookup failures visible.
        try { lstatSync(dirname(target)) } catch (error) {
          if (!missing(error)) throw error
          await verifyBeforeWorktree()
          guard()
          if (!entry(dirname(target))) { effect = { kind: 'missing' }; return }
        }
      }
      await anchoredPath(cwd, target, async (anchored, identity) => {
        if (identity !== args.stamp) throw new Error('Conflict root identity changed')
        const assertParent = () => assertAnchoredParent(anchored, target)
        const leaf = entry(anchored)
        const assertLeaf = () => {
          if (entryStamp(entry(anchored)) !== entryStamp(leaf)) throw new Error('Conflict working file changed')
        }
        await verifyBeforeWorktree()
        guard(); assertParent(); assertLeaf()
        if (content === undefined) {
          // As with discard, unlink the entry itself through the retained parent.
          await unlink(anchored).catch((error: unknown) => { if (!missing(error)) throw error })
          effect = { kind: 'missing' }
        } else {
          if (!leaf?.isFile()) throw new Error('Conflict working file no longer ordinary')
          const bytes = Buffer.from(content, 'utf8')
          const mode = Number(leaf.mode & 0o777n)
          const name = `.pion-merge-${randomUUID()}`
          const temp = `${dirname(anchored)}/${name}`
          const fd = await open(temp, 'wx', mode)
          heldHandles.add(fd)
          let staged: BigIntStats | undefined
          try {
            await fd.writeFile(bytes)
            const written = await fd.stat({ bigint: true })
            if (Number(written.mode & 0o777n) !== mode) await fd.chmod(mode)
            staged = await fd.stat({ bigint: true })
            // The temporary entry itself changes status. Recheck the index,
            // operation, selected leaf and owner before the final rename.
            await recheckAdmin!()
            guard(); assertParent(); assertLeaf()
            if (entryStamp(entry(temp)) !== entryStamp(staged)) throw new Error('Conflict temporary file changed')
            await rename(temp, anchored)
            // Rename can change ctime; the inode, mode, size, mtime and bytes
            // must still be the ones we prepared (never learn bytes by name).
            effect = { kind: 'content', version: fileVersion(staged), bytes }
          } catch (error) {
            try {
              const created = await fd.stat({ bigint: true })
              const named = entry(temp)
              if (quarantined || !created.isFile() || created.nlink !== 1n || !named?.isFile()
                || entryStamp(named) !== entryStamp(created) || (staged && entryStamp(staged) !== entryStamp(created))) {
                throw new Error('Temporary entry identity unverified')
              }
              // Still a pathname unlink, but the positively identified inode
              // remains held until the actual unlink settles.
              await unlink(temp)
            } catch { cleanupUnconfirmed = true }
            throw error
          } finally { await closeOwned(fd) }
        }
      })
    }
    const runner: ReadonlyGitRunner = async (actual, argv, processOptions) => {
      if (actual !== cwd || processOptions.input !== undefined) throw new Error('Unsupported Git conflict mutation')
      const stage = !!checkout && !checkoutUsed && sameArgs(argv, checkout)
      if (!stage && !sameArgs(argv, write)) return read(actual, argv, processOptions)
      if (writeUsed || (stage && fsUsed)) throw new Error('Repeated Git conflict mutation')
      let recheckWorking: (() => void) | undefined
      if (stage) await verifyBeforeWorktree()
      else if (!selection) await verifyConflictSource(cwd, args)
      else {
        if ((!checkoutUsed && !effect) || !recheckAdmin) throw new Error('Conflict add lacks its preceding working file operation')
        const known = effect
        const verified = known && await inspectConflictWorking(cwd, resolve(cwd, selection.path), args.stamp, async (before, anchored) => {
          const stale = () => new Error('Conflict working file changed after resolution; refresh review')
          if (known.kind === 'missing') { if (before) throw stale(); return }
          if (!before?.isFile() || !anchored || fileVersion(before) !== known.version || before.size !== BigInt(known.bytes.length)) throw stale()
          const bytes = await readOrdinary(anchored, before, fd => readGitConflictBytes(fd, known.bytes.length))
          if (!bytes.equals(known.bytes)) throw stale()
        })
        // Worktree content changed by design; index and operation still match
        // the original source. The final name check precedes runner admission
        // without an await, but Git reopens by name; this is no atomic CAS.
        await recheckAdmin()
        recheckWorking = verified ? verified.recheck : undefined
      }
      guard(); recheckWorking?.()
      if (stage) checkoutUsed = true
      else writeUsed = true
      return executeCommand(cwd, [...CONFIG, ...filters, ...argv], { ...processOptions,
        env: { ...processOptions.env, GIT_EDITOR: 'true', GIT_SEQUENCE_EDITOR: 'true' }
      }, success => { if (!stage) completed = success })
    }
    try {
      const snapshot = await withReadonlyGitRunner(runner, () => intent.operation === 'resolveConflict'
        ? options.git.resolveConflict!(cwd, args.snapshotId, intent.args.path, intent.args.strategy, intent.args.content ?? undefined, {
          writeContent: (root, path, content) => writeWorking(root, path, content),
          removeMissingSide: (root, path) => writeWorking(root, path)
        })
        : intent.operation === 'continueOperation' ? options.git.continueOperation!(cwd, args.snapshotId) : options.git.abortOperation!(cwd, args.snapshotId))
      if (!completed) throw new Error('Git conflict mutation lacks successful actual-close receipt')
      return { outcome: 'completed', snapshot }
    } catch (error) {
      if (completed) return { outcome: 'completed-review-unavailable' }
      if (cleanupUnconfirmed && !writeUsed && !quarantined) return { outcome: 'temporary-cleanup-unconfirmed' }
      throw error
    }
  }
  const mutationReady = (cwd: string): void => {
    live(); exact(cwd)
    if (!options.assertTrusted || !options.assertMutationReady || !options.git.stagePaths || !options.git.unstagePaths || !options.git.commit) throw new Error('Git mutation gates unavailable')
    options.assertTrusted(cwd); options.assertMutationReady(cwd)
  }
  async function mutate(operation: 'stage' | 'unstage' | 'commit' | 'discard', args: NativeGitMutationArgs, assertCaptured: () => void) {
    const cwd = args.root
    mutationReady(cwd); assertCaptured()
    let invoked = false, completed = false
    let fsInvoked = false, fsCompleted = false
    const selectedPath = operation === 'discard' ? resolve(cwd, args.paths[0]) : undefined
    let selectedStamp: string | undefined
    if (selectedPath) {
      await noFollowParents(cwd, selectedPath)
      const stat = await lstat(selectedPath)
      if (!stat.isFile() || stat.isSymbolicLink()) throw new Error('Native discard requires one ordinary file')
      selectedStamp = await workingStamp(cwd, selectedPath)
    }
    const guard = async (): Promise<void> => {
      const source = await capture(cwd)
      if (source.root !== args.root || source.stamp !== args.stamp || source.revision !== args.revision) throw new Error('Git mutation source stale')
      if (selectedPath) {
        await noFollowParents(cwd, selectedPath)
        if (await workingStamp(cwd, selectedPath) !== selectedStamp) throw new Error('Discard file identity changed')
      }
      mutationReady(cwd); assertCaptured()
    }
    const runner: ReadonlyGitRunner = async (actual, argv, processOptions) => {
      if (actual !== cwd) throw new Error('Git mutation changed root')
      if (!['add', 'restore', 'rm', 'commit'].includes(argv[0])) return command(actual, argv, processOptions)
      const expected = operation === 'stage' ? ['add', '-A', '--', ...args.paths]
        : operation === 'discard' ? ['restore', '--worktree', '--', ...args.paths]
        : operation === 'commit' ? ['commit', '--file=-'] : argv[0] === 'restore'
          ? ['restore', '--staged', '--', ...args.paths] : ['rm', '--cached', '-r', '--ignore-unmatch', '--', ...args.paths]
      if (invoked || !sameArgs(argv, expected) || (operation === 'commit'
        ? typeof processOptions.input !== 'string' || processOptions.input !== `${args.message?.trim()}\n` || Buffer.byteLength(processOptions.input) > 40_001
        : processOptions.input !== undefined)) throw new Error('Unsupported Git mutation command')
      await guard()
      mutationReady(cwd); assertCaptured()
      // No await between captured owner/policy recheck and actual process admission.
      invoked = true
      return executeCommand(cwd, ['--no-lazy-fetch', '--no-pager', ...argv], processOptions, success => { completed = success })
    }
    return withReadonlyGitRunner(runner, async () => {
      try {
        if (operation === 'stage') await options.git.stagePaths!(cwd, args.snapshotId, args.paths, guard)
        else if (operation === 'unstage') await options.git.unstagePaths!(cwd, args.snapshotId, args.paths, guard)
        else if (operation === 'discard') {
          if (!options.git.discardPaths || args.paths.length !== 1) throw new Error('Single-file native discard unavailable')
          await options.git.discardPaths(cwd, args.snapshotId, args.paths, {
            guard,
            unlinkUntracked: async (root, path) => {
              if (root !== cwd || path !== args.paths[0] || fsInvoked || invoked) throw new Error('Untracked discard selection changed')
              await anchoredPath(cwd, selectedPath!, async (anchored, rootIdentity) => {
                if (rootIdentity !== args.stamp) throw new Error('Discard root identity changed')
                const stat = await lstat(anchored)
                if (!stat.isFile() || stat.isSymbolicLink() || await fileStamp(anchored) !== selectedStamp) throw new Error('Untracked ordinary file changed')
                await guard()
                // Unlink is relative to held no-follow parent handles. A raced-in
                // symlink is unlinked itself, never followed outside the root.
                mutationReady(cwd); assertCaptured(); fsInvoked = true
                await unlink(anchored)
                fsCompleted = true
              })
            }
          })
        } else await options.git.commit!(cwd, args.snapshotId, args.message!, guard)
        if (!completed && !fsCompleted) throw new Error('Git mutation lacks successful actual-close receipt')
        return { outcome: 'completed' as const, operation, refreshRequired: true,
          ...(operation === 'discard' ? { paths: args.paths, effect: fsCompleted ? 'unlinked' : 'restored' } : {}) }
      } catch (error) {
        // A proven successful mutation remains a fact if follow-up status/owner
        // publication fails. Never infer rollback from service rejection.
        if (completed || fsCompleted) return { outcome: 'completed-review-unavailable' as const, operation, refreshRequired: true,
          ...(operation === 'discard' ? { paths: args.paths, effect: fsCompleted ? 'unlinked' : 'restored' } : {}) }
        // Rejection after FS admission supplies no rollback proof. The actual
        // unlink Promise and all handle closes have settled, unless quarantined.
        if (operation === 'discard' && (fsInvoked || invoked)) return { outcome: 'unknown' as const, operation, paths: args.paths, refreshRequired: true }
        throw error
      }
    })
  }
  async function applySelection(args: NativeGitSelectionArgs, assertCaptured: () => void) {
    const cwd = args.root
    mutationReady(cwd); assertCaptured()
    if (!options.git.applySelection) throw new Error('Original Git selection service unavailable')
    const scope = args.action === 'unstage' ? 'staged' : 'unstaged'
    const guard = async () => {
      const actual = await capture(cwd)
      if (actual.stamp !== args.stamp || actual.revision !== args.revision) throw new Error('Git selection source changed')
      mutationReady(cwd); assertCaptured()
    }
    let checkedPatch: string | Buffer | undefined
    let invoked = false, completed = false
    const applyArgs = ['apply', ...(args.action !== 'discard' ? ['--cached'] : []), '--recount', '--unidiff-zero', '--whitespace=nowarn', '-']
    const checkArgs = ['apply', '--check', ...applyArgs.slice(1)]
    const runner: ReadonlyGitRunner = async (actual, argv, processOptions) => {
      if (actual !== cwd) throw new Error('Git selection changed root')
      if (argv[0] !== 'apply') return command(actual, argv, processOptions)
      const check = sameArgs(argv, checkArgs)
      if ((!check && !sameArgs(argv, applyArgs)) || invoked || (check ? checkedPatch !== undefined : checkedPatch === undefined)
        || (typeof processOptions.input !== 'string' && !Buffer.isBuffer(processOptions.input))
        || Buffer.byteLength(processOptions.input) > 128 * 1024
        || (!check && !Buffer.from(processOptions.input).equals(Buffer.from(checkedPatch!)))) throw new Error('Unsupported Git selected patch command')
      await guard()
      mutationReady(cwd); assertCaptured()
      if (!check) invoked = true
      const result = await executeCommand(cwd, [...CONFIG, ...argv], processOptions, success => { if (!check) completed = success })
      if (check) checkedPatch = processOptions.input
      return result
    }
    return withReadonlyGitRunner(runner, async () => {
      // Re-read the complete original service diff; UI never supplies patch bytes.
      const diff = await options.git.getDiff(cwd, args.path, scope)
      if (diff.snapshotId !== args.snapshotId || diff.path !== args.path || diff.scope !== scope || !diff.selectable
        || diff.binary || diff.oldPath || Buffer.byteLength(diff.rawPatch) !== args.patchBytes
        || digest(diff.rawPatch) !== args.patchDigest) throw new Error('Git selected patch bytes changed')
      await guard()
      try {
        await options.git.applySelection!({ cwd, snapshotId: args.snapshotId, path: args.path, action: args.action,
          ...(args.hunkId !== null ? { hunkId: args.hunkId } : { lineIds: args.lineIds }) }, guard)
        if (!completed) throw new Error('Selected patch lacks actual successful close receipt')
        return { operation: 'applySelection', action: args.action, outcome: 'completed', refreshRequired: true }
      } catch (error) {
        if (completed) return { operation: 'applySelection', action: args.action, outcome: 'completed-review-unavailable', refreshRequired: true }
        if (invoked) return { operation: 'applySelection', action: args.action, outcome: 'unknown', refreshRequired: true }
        throw error
      }
    })
  }
  const worktreeReady = (cwd: string): void => {
    mutationReady(cwd)
    if (!options.worktreeLifecycle) throw new Error('Original worktree lifecycle port unavailable')
    options.worktreeLifecycle.assertReady(cwd)
  }
  async function mutateWorktree(operation: NativeGitWorktreeOperation, args: NativeGitWorktreeArgs, ownerId: number, assertCaptured: () => void) {
    worktreeReady(args.root); assertCaptured()
    const source = await capture(args.root)
    if (source.stamp !== args.stamp || source.revision !== args.revision) throw new Error('Worktree source stale')
    const registered = await registry(args.root)
    const mainRoot = registered.records[0].path
    const rootStat = await lstat(mainRoot)
    if (!rootStat.isDirectory() || rootStat.isSymbolicLink() || await realpath(mainRoot) !== mainRoot) throw new Error('Worktree main root identity unavailable')
    const block = registered.raw.split('\0\0').find(b => b.split('\0')[0] === `worktree ${args.root}`)
    const expectedHead = block?.split('\0').find(f => f.startsWith('HEAD '))?.slice(5)
    if (!expectedHead || !new RegExp(`^${HASH}$`).test(expectedHead)) throw new Error('Selected worktree HEAD unavailable')
    if (operation === 'deleteWorktree' && (!args.cwd || args.cwd === args.root || args.cwd === mainRoot
      || !registered.records.some(r => r.path === args.cwd && r.branch === args.branch))) throw new Error('Deletion target must match registered non-current worktree')
    if (operation === 'renameBranch' && (args.cwd !== args.root || !args.newBranch
      || block?.split('\0').filter(f => f === `branch refs/heads/${args.branch}`).length !== 1
      || registered.records.filter(r => r.branch === args.branch).length !== 1)) throw new Error('Rename target must match the selected registered worktree and ref')
    const rows = registered.records.map((r, index) => ({ cwd: r.path, name: r.branch ?? '(detached)', isMain: index === 0,
      ...(r.branch ? { gitBranch: r.branch } : {}) }))
    // Fresh private identity for this lifecycle invocation, even if a caller reuses args.
    const lifecycleArgs = Object.freeze({ ...args })
    try {
      const result = await invokeNativeWorktreeLifecycle(options.worktreeLifecycle!, {
        operation, args: lifecycleArgs, ownerId, mainRoot, expectedHead, registry: rows,
        beforeFirstWrite: async () => {
          try {
            const actual = await capture(args.root)
            if (actual.stamp !== args.stamp || actual.revision !== args.revision) throw new Error('Worktree admission source stale')
            worktreeReady(args.root); assertCaptured()
          } catch (error) {
            // Keep the helper's original mutation/policy lease across root-FS unknowns.
            if (quarantined || heldHandles.size) await unknown
            throw error
          }
        },
        assertCurrent: () => {
          if (quarantined) throw new NativeWorktreeHookCloseUnknown('Worktree root source close unknown')
          worktreeReady(args.root); assertCaptured()
        }
      })
      if (operation === 'createWorktree' && result.outcome === 'completed') {
        // Only a successful fresh registry projection supplies a usable new cwd;
        // preserve effects if readback fails, without guessing the destination.
        try {
          const after = await registry(args.root)
          const row = after.records.find(r => r.path === result.cwd && r.branch === args.branch)
          if (!row || !result.cwd || resolve(result.cwd, '..') !== resolve(mainRoot, '.pion-worktrees')
            || await realpath(result.cwd) !== result.cwd) throw new Error('Created worktree registration unavailable')
          return { ...result, registered: true }
        } catch { return { ...result, registered: false } }
      }
      return result
    } catch (error) {
      const closed = takeNativeWorktreeClosedFailure(error, { operation, args: lifecycleArgs, ownerId })
      if (closed && !quarantined && !heldHandles.size) {
        if (!closed.writeAttempted) throw error
        if (operation === 'renameBranch') return { operation, outcome: 'unknown' as const, cwd: args.root,
          branch: args.branch, newBranch: args.newBranch, worktree: 'unknown' as const, branchState: 'unknown' as const, refreshRequired: true as const }
        return { operation, outcome: closed.worktreeRemoved ? 'partial' as const : 'unknown' as const,
          cwd: args.cwd ?? args.root, branch: args.branch,
          worktree: closed.worktreeRemoved ? 'removed' as const : 'unknown' as const,
          branchState: 'unknown' as const, refreshRequired: true as const }
      }
      // A pre-helper guard can reject without any helper receipt. Actual pending
      // helpers/FDs stay with their owners; lack of a failure receipt says nothing about effects.
      if (error instanceof NativeWorktreeLifecycleCloseUnknown) {
        quarantined = true; pending.add(unknown)
      }
      throw error
    }
  }
  return {
    assertOfflineReads: live,
    mutationsAvailable: cwd => {
      try { mutationReady(cwd); return true } catch { return false }
    },
    mutate: (operation, args, guard) => owned(() => mutate(operation, args, guard)),
    applySelection: (args, guard) => owned(() => applySelection(args, guard)),
    readConflict: (cwd, args, guard) => owned(() => readConflict(cwd, args, guard)),
    mutateConflict: (cwd, intent, guard) => owned(() => mutateConflict(cwd, intent, guard)),
    worktreesAvailable: cwd => { try { worktreeReady(cwd); return true } catch { return false } },
    mutateWorktree: (operation, args, ownerId, guard) => owned(() => mutateWorktree(operation, args, ownerId, guard)),
    captureSource: cwd => owned(() => capture(cwd)),
    listWorktrees: cwd => owned(async () => {
      const { records } = await registry(cwd)
      return records.map((record, index) => ({ cwd: record.path, name: record.branch ?? '(detached)', isMain: index === 0,
        ...(record.branch ? { gitBranch: record.branch } : {}) }))
    }),
    git: {
      getStatus: cwd => owned(() => withReadonlyGitRunner(boundCommand(cwd), () => options.git.getStatus(cwd))),
      getDiff: (cwd, path, scope) => owned(() => withReadonlyGitRunner(boundCommand(cwd), () => options.git.getDiff(cwd, path, scope))),
      getCommitTree: (cwd, cursor) => owned(async () => {
        try { return await withReadonlyGitRunner(boundCommand(cwd), () => options.git.getCommitTree(cwd, cursor)) }
        catch (error) {
          // The original helper wraps failures from its final source recheck.
          // Preserve an unknown metadata close even through that bounded chain.
          let receipt: unknown = error
          for (let depth = 0; depth < 8 && receipt instanceof Error; depth++) {
            if (receipt instanceof GitMetadataCloseUnknown) {
              heldHandles.add(receipt.handle)
              quarantined = true
              pending.add(unknown)
              break
            }
            receipt = receipt.cause
          }
          throw error
        }
      })
    },
    retire() { retired = true },
    async shutdown() { retired = true; await Promise.allSettled([...pending]) }
  }
}
