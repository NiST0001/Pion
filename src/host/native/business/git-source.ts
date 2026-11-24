import { createHash, randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import { lstat, open, readdir, readlink, realpath, unlink } from 'node:fs/promises'
import { isAbsolute, resolve, sep } from 'node:path'
import type { CommandRunner } from '../../../main/command-runner'
import type { GitService } from '../../../main/git-service'
import { parseGitWorktrees } from '../../../main/git'
import { withReadonlyGitRunner, type ReadonlyGitRunner, type GitProcessOptions } from '../../../main/git/process'
import type { NativeP4GitPorts } from './git'
import type { NativeGitMutationArgs, NativeGitWorktreeArgs, NativeGitWorktreeOperation, NativeGitSelectionArgs } from '../../../shared/desktop-protocol/native-p4-git'
import { GIT_COMMIT_TREE_PAGE_SIZE } from '../../../shared/git-commit-tree'
import { GitMetadataCloseUnknown } from '../../../main/git/commit-tree'
import { invokeNativeWorktreeLifecycle, type NativeWorktreeLifecyclePort } from './worktrees'
import { NativeWorktreeHookCloseUnknown, takeNativeWorktreeClosedFailure } from './worktree-helper'

const ENV = Object.freeze({ GIT_NO_LAZY_FETCH: '1', GIT_NO_REPLACE_OBJECTS: '1', GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0', GIT_PAGER: 'cat', GIT_LITERAL_PATHSPECS: '1' })
const CONFIG = ['--no-lazy-fetch', '--no-pager', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', '-c', 'diff.external=', '-c', 'core.hooksPath=/dev/null']
const FILTER_QUERY = ['config', '--null', '--name-only', '--get-regexp', '^filter\\..*\\.(clean|smudge|process|required)$']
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
const exact = (cwd: string): void => {
  if (!isAbsolute(cwd) || resolve(cwd) !== cwd || cwd.includes('\0')) throw new Error('Exact Git cwd required')
}

/** Central owns both injected services. This adapter drains only its own reads.
 * CommandRunner exposes UTF-8 chunks: non-UTF8 output is explicitly unsupported.
 * History reuses main/git's original snapshot/ref/revision pagination through the
 * same scoped runner, with fixed read argv and bounded hash-only stdin. */
export function createNativeP4GitSource(options: {
  git: Pick<GitService, 'getStatus' | 'getDiff' | 'getCommitTree'> & Partial<Pick<GitService, 'stagePaths' | 'unstagePaths' | 'commit' | 'discardPaths'>> & {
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
    const filters: string[] = []
    if (args[0] === 'status' || args[0] === 'diff') {
      const keys = (await command(cwd, FILTER_QUERY, { allowExitCodes: [0, 1] })).toString('utf8').split('\0').filter(Boolean)
      const names = new Set<string>()
      for (const key of keys) {
        const match = /^filter\.([A-Za-z0-9._-]+)\.(?:clean|smudge|process|required)$/i.exec(key)
        if (!match) throw new Error('Unsupported Git filter configuration')
        names.add(match[1])
      }
      for (const name of names) for (const [key, value] of [['clean', ''], ['smudge', ''], ['process', ''], ['required', 'false']]) filters.push('-c', `filter.${name}.${key}=${value}`)
    }
    const argv = [...CONFIG, ...filters, args[0], ...(args[0] === 'diff' ? ['--no-ext-diff', '--no-textconv', '--ignore-submodules=all'] : args[0] === 'status' ? ['--ignore-submodules=all'] : []), ...args.slice(1)]
    return executeCommand(cwd, argv, processOptions)
  }
  // Reads and explicitly scoped writes share the exact actual-close/stdio pipeline.
  async function executeCommand(cwd: string, argv: string[], processOptions: GitProcessOptions, closed?: (success: boolean) => void): Promise<Buffer> {
    let stdout = '', stderr = '', bytes = 0, overflow = false
    const result = await options.runner.run(`native-p4-git-${randomUUID()}`, {
      executable: 'git', args: argv, cwd, timeoutMs: processOptions.timeoutMs ?? 30_000, env: { ...processOptions.env, ...ENV },
      ...(processOptions.input !== undefined ? { input: processOptions.input } : {})
    }, chunk => {
      if (overflow) return
      bytes += Buffer.byteLength(chunk.text)
      // CommandRunner catches callback failure, requests termination, then waits
      // for original child/stdin/stdio close; never a logical-stop receipt.
      if (bytes > 32 * 1024 * 1024) { overflow = true; throw new Error('Git output exceeds shared budget') }
      if (chunk.stream === 'stdout') stdout += chunk.text
      else stderr += chunk.text
    }).catch(error => {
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
    if (overflow || stdout.includes('\ufffd') || stderr.includes('\ufffd')) throw new Error('Unsupported Git output encoding or size')
    if (result.cancelled || result.timedOut || result.spawnError || result.signal || !(processOptions.allowExitCodes ?? [0]).includes(result.exitCode ?? -1)) {
      // Preserve the original commit-tree exitOne contract. Nonempty stderr,
      // timeout/cancel/stream failures always remain errors, including exit 1.
      throw Object.assign(new Error('Git command failed; repository may have changed; refresh review'), {
        code: result.exitCode, stdout, stderr,
        killed: result.cancelled || result.timedOut || Boolean(result.spawnError), signal: result.signal
      })
    }
    return Buffer.from(stdout)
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
  async function fileStamp(path: string): Promise<string> {
    const before = await lstat(path, { bigint: true })
    const stamp = (s: typeof before): string => `${s.dev}:${s.ino}:${s.mode}:${s.size}:${s.mtimeNs}:${s.ctimeNs}`
    let content: string
    if (before.isSymbolicLink()) content = `link:${await readlink(path)}`
    else if (before.isFile()) {
      const fd = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
      heldHandles.add(fd)
      try {
        if (stamp(await fd.stat({ bigint: true })) !== stamp(before)) throw new Error('Git file identity changed')
        const hash = createHash('sha256')
        for await (const chunk of fd.createReadStream({ autoClose: false })) hash.update(chunk)
        content = hash.digest('hex')
        if (stamp(await fd.stat({ bigint: true })) !== stamp(before)) throw new Error('Git file changed')
      } finally {
        try { await fd.close(); heldHandles.delete(fd) } catch (error) {
          quarantined = true; pending.add(unknown)
          throw error
        }
      }
    } else if (before.isDirectory()) {
      if (process.platform !== 'linux') throw new Error('Native directory source requires Linux no-follow directory handles')
      const fd = await open(path, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW)
      heldHandles.add(fd)
      try {
        if (stamp(await fd.stat({ bigint: true })) !== stamp(before)) throw new Error('Git directory identity changed')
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
    } else throw new Error('Git special source unsupported')
    if (stamp(await lstat(path, { bigint: true })) !== stamp(before)) throw new Error('Git source changed')
    return `${stamp(before)}:${content}`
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
  const workingStamp = (cwd: string, path: string): Promise<string> => anchoredPath(cwd, path, fileStamp)
  async function noFollowParents(cwd: string, path: string): Promise<void> {
    if (!path.startsWith(cwd + sep)) throw new Error('Git path outside root')
    let parent = cwd
    for (const part of path.slice(cwd.length + 1).split(sep).slice(0, -1)) {
      parent = resolve(parent, part)
      const stat = await lstat(parent)
      if (!stat.isDirectory() || stat.isSymbolicLink() || await realpath(parent) !== parent) throw new Error('Git source symlink ancestor refused')
    }
  }
  async function capture(cwd: string) {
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
    const fileReceipts = new Map<string, string>()
    for (const name of names) {
      const path = resolve(cwd, name)
      if (!path.startsWith(cwd + sep) || name.split('/').includes('..')) throw new Error('Unsafe Git source path')
      // Missing tracked parents remain missing; symlink ancestors are never read.
      let value: string
      try { value = await workingStamp(cwd, path) } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
        value = 'missing'
      }
      fileReceipts.set(path, value)
      hash.update('\0').update(name).update('\0').update(value)
    }
    const indexPath = line(await text(cwd, ['rev-parse', '--path-format=absolute', '--git-path', 'index']))
    exact(indexPath)
    async function indexReceipt(): Promise<string> {
      try { return await fileStamp(indexPath) } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
        return 'unborn-index'
      }
    }
    const indexBefore = await indexReceipt()
    hash.update(indexBefore)
    for (const [path, expected] of fileReceipts) {
      let actual: string
      try { actual = await workingStamp(cwd, path) } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
        actual = 'missing'
      }
      if (actual !== expected) throw new Error('Git file changed during capture')
    }
    const after = await metadata()
    if (indexBefore !== await indexReceipt()) throw new Error('Git index changed during capture')
    const rootAfter = await lstat(cwd, { bigint: true })
    if (JSON.stringify(before) !== JSON.stringify(after) || root.dev !== rootAfter.dev || root.ino !== rootAfter.ino || await realpath(cwd) !== cwd) throw new Error('Git source changed during capture')
    return { root: cwd, stamp: digest(`${cwd}\0${root.dev}:${root.ino}`), revision: hash.digest('hex') }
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
      // Unbranded/wrapper errors and sticky root-FS unknowns retain the original call.
      quarantined = true; pending.add(unknown)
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
