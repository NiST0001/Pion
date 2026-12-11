import { isUtf8 } from 'node:buffer'
import { createHash, randomUUID } from 'node:crypto'
import { access, lstat, mkdir, open, readFile, readlink, rename, rm, writeFile, type FileHandle } from 'node:fs/promises'
import { constants as fsConstants, createReadStream } from 'node:fs'
import { dirname, resolve } from 'node:path'
import type { HostEventSink } from '../host/event-sink'
import { IPC_EVENTS } from '../shared/ipc'
import type { GitCommitTreeCursor, GitCommitTreePage } from '../shared/git-commit-tree'
import { getGitCommitTree } from './git/commit-tree'
import type {
  GitCommitResult,
  GitConflictContent,
  GitConflictStageMode,
  GitDiffScope,
  GitFileDiff,
  GitFileStatus,
  GitOperation,
  GitSelectionRequest,
  GitSnapshotUpdate,
  GitWorkspaceSnapshot
} from '../shared/operations'
import { MAX_CONFLICT_TEXT } from './git/constants'
import { parseNumstat } from './git/numstat'
import { runGitBuffer, runGitText } from './git/process'
import {
  canonicalChangeKey,
  filteredPatch,
  parsePorcelainV2,
  parseUnifiedDiff,
  safeRepoPath,
  stageLabel
} from './git/parsers'

export { parsePorcelainV2, parseUnifiedDiff } from './git/parsers'
export type { ParsedDiff } from './git/parsers'

const SNAPSHOT_CHANNEL = IPC_EVENTS.GitSnapshot

interface NativeConflictFilesystem {
  writeContent(root: string, path: string, content: string): Promise<void>
  removeMissingSide(root: string, path: string): Promise<void>
}
export type ConflictPreview = { bytes?: Buffer; binary?: boolean; truncated?: boolean }
type NativeConflictWorkingRead = (root: string, path: string) => Promise<ConflictPreview>

function conflictStageMode(mode: string): GitConflictStageMode {
  return mode === '100644' || mode === '100755' || mode === '120000' || mode === '160000' ? mode : 'unsupported'
}

export async function readGitConflictBytes(file: FileHandle, size: number): Promise<Buffer> {
  const bytes = Buffer.allocUnsafe(size + 1)
  let used = 0
  while (used < bytes.length) {
    const { bytesRead } = await file.read(bytes, used, bytes.length - used, used)
    if (!bytesRead) break
    used += bytesRead
  }
  if (used !== size) throw new Error('冲突工作文件已变化，请刷新')
  return bytes.subarray(0, used)
}

// Wait for every started branch, including after an earlier branch fails.
async function settleAll<T extends readonly unknown[]>(promises: { [K in keyof T]: Promise<T[K]> }): Promise<T> {
  const results = await Promise.allSettled(promises)
  const failed = results.find((result): result is PromiseRejectedResult => result.status === 'rejected')
  if (failed) throw failed.reason
  return results.map((result) => (result as PromiseFulfilledResult<unknown>).value) as unknown as T
}

function isMissing(error: unknown): boolean {
  return typeof error === 'object' && error !== null && (error as NodeJS.ErrnoException).code === 'ENOENT'
}

export class GitService {
  private sink: HostEventSink | null = null
  private sinkEpoch = {}
  private readonly statusCache = new Map<string, GitWorkspaceSnapshot>()
  private readonly displayedDiffs = new Map<string, { snapshotId: string; statusId: string | undefined; patch: string; worktree?: string }>()
  private readonly snapshotObjects = new WeakMap<GitWorkspaceSnapshot, { index: Buffer; worktree: Map<string, string> }>()
  private readonly fingerprintCache = new Map<string, { signature: string; digest: string }>()
  private readonly pending = new Set<Promise<unknown>>()
  private closing = false
  private shutdownPromise: Promise<void> | null = null

  private admit<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closing) return Promise.reject(new Error('Git 服务正在关闭'))
    const pending = Promise.resolve().then(operation)
    this.pending.add(pending)
    void pending.then(() => this.pending.delete(pending), () => this.pending.delete(pending))
    return pending
  }

  shutdown(): Promise<void> {
    if (this.shutdownPromise) return this.shutdownPromise
    this.closing = true
    this.sink = null
    this.sinkEpoch = {}
    this.shutdownPromise = Promise.allSettled([...this.pending]).then((results) => {
      const errors = results.filter((result): result is PromiseRejectedResult => result.status === 'rejected')
      if (errors.length) throw new AggregateError(errors.map((result) => result.reason), 'Git 服务关闭期间请求失败')
    })
    return this.shutdownPromise
  }

  bind(sink: HostEventSink): void {
    if (this.closing) return
    this.sink = sink
    this.sinkEpoch = {}
  }

  unbind(sink: HostEventSink): void {
    if (this.sink === sink) {
      this.sink = null
      this.sinkEpoch = {}
    }
  }

  getCommitTree(cwd: string, cursor?: GitCommitTreeCursor): Promise<GitCommitTreePage> {
    return this.admit(() => getGitCommitTree(cwd, cursor))
  }

  getStatus(cwd: string): Promise<GitWorkspaceSnapshot> {
    return this.admit(() => this.getStatusInternal(cwd))
  }

  getDiff(cwd: string, path: string, scope: GitDiffScope): Promise<GitFileDiff> {
    return this.admit(() => this.getDiffInternal(cwd, path, scope))
  }

  stagePaths(cwd: string, snapshotId: string, paths: string[], nativeGuard?: () => Promise<void>): Promise<GitWorkspaceSnapshot> {
    return this.admit(() => this.stagePathsInternal(cwd, snapshotId, paths, nativeGuard))
  }

  unstagePaths(cwd: string, snapshotId: string, paths: string[], nativeGuard?: () => Promise<void>): Promise<GitWorkspaceSnapshot> {
    return this.admit(() => this.unstagePathsInternal(cwd, snapshotId, paths, nativeGuard))
  }

  discardPaths(cwd: string, snapshotId: string, paths: string[], nativeDiscard?: {
    guard(): Promise<void>
    /** Native owner awaits its actual typed filesystem transaction; no legacy rm fallback. */
    unlinkUntracked(root: string, path: string): Promise<void>
  }): Promise<GitWorkspaceSnapshot> {
    return this.admit(() => this.discardPathsInternal(cwd, snapshotId, paths, nativeDiscard))
  }

  applySelection(request: GitSelectionRequest, nativeGuard?: () => Promise<void>): Promise<GitWorkspaceSnapshot> {
    return this.admit(() => this.applySelectionInternal(request, nativeGuard))
  }

  commit(cwd: string, snapshotId: string, message: string, nativeGuard?: () => Promise<void>): Promise<GitCommitResult> {
    return this.admit(() => this.commitInternal(cwd, snapshotId, message, nativeGuard))
  }

  readConflict(cwd: string, path: string, nativeReadWorking?: NativeConflictWorkingRead): Promise<GitConflictContent> {
    return this.admit(() => this.readConflictInternal(cwd, path, nativeReadWorking))
  }

  resolveConflict(cwd: string, snapshotId: string, path: string, strategy: 'ours' | 'theirs' | 'content', content?: string,
    nativeFilesystem?: NativeConflictFilesystem): Promise<GitWorkspaceSnapshot> {
    return this.admit(() => this.resolveConflictInternal(cwd, snapshotId, path, strategy, content, nativeFilesystem))
  }

  continueOperation(cwd: string, snapshotId: string): Promise<GitWorkspaceSnapshot> {
    return this.admit(() => this.continueOperationInternal(cwd, snapshotId))
  }

  abortOperation(cwd: string, snapshotId: string): Promise<GitWorkspaceSnapshot> {
    return this.admit(() => this.abortOperationInternal(cwd, snapshotId))
  }

  private async getStatusInternal(cwd: string): Promise<GitWorkspaceSnapshot> {
    const root = resolve(await runGitText(resolve(cwd), ['rev-parse', '--show-toplevel']))
    const [statusBuffer, operation] = await settleAll([
      runGitBuffer(root, ['status', '--porcelain=v2', '-z', '--branch', '--untracked-files=all']),
      this.detectOperation(root)
    ])
    const indexState = await runGitBuffer(root, ['ls-files', '--stage', '-z'])
    const statusRaw = statusBuffer.toString('utf8')
    const parsed = parsePorcelainV2(statusRaw)
    const worktree = new Map<string, string>()
    const worktreeFingerprint = await this.fingerprintWorktree(
      root,
      parsed.files.filter((file) => file.unstaged).map((file) => file.path),
      worktree
    )
    const snapshotId = createHash('sha256')
      .update(parsed.head ?? 'unborn')
      .update('\0').update(statusBuffer)
      .update('\0').update(indexState)
      .update('\0').update(worktreeFingerprint)
      .digest('hex')
    const cached = this.statusCache.get(root)
    if (cached?.snapshotId === snapshotId && cached.operation === operation) return cached
    const stats = await settleAll([
      runGitBuffer(root, ['diff', '--numstat', '-z', '--no-ext-diff', '--no-textconv']),
      runGitBuffer(root, ['diff', '--cached', '--numstat', '-z', '--no-ext-diff', '--no-textconv'])
    ])
    const [unstagedStats, stagedStats] = stats.map((buffer) => parseNumstat(buffer.toString('utf8')))
    for (const file of parsed.files) {
      const unstaged = unstagedStats.get(file.path)
      const staged = stagedStats.get(file.path)
      file.additions = (unstaged?.additions ?? 0) + (staged?.additions ?? 0)
      file.deletions = (unstaged?.deletions ?? 0) + (staged?.deletions ?? 0)
      if (file.kind === 'untracked') {
        // Match getDiff's size/binary policy and count final unterminated lines.
        const patch = await this.untrackedPatch(root, file.path)
        file.additions = patch.split('\n').slice(5).filter((line) => line.startsWith('+')).length
      }
    }
    const snapshot: GitWorkspaceSnapshot = {
      snapshotId,
      root,
      head: parsed.head,
      branch: parsed.branch,
      ahead: parsed.ahead,
      behind: parsed.behind,
      operation,
      files: parsed.files,
      stagedCount: parsed.files.filter((file) => file.staged).length,
      unstagedCount: parsed.files.filter((file) => file.unstaged).length,
      conflictCount: parsed.files.filter((file) => file.conflicted).length,
      capturedAt: Date.now()
    }
    if (this.statusCache.size >= 16) this.statusCache.clear()
    this.statusCache.set(root, snapshot)
    this.snapshotObjects.set(snapshot, { index: indexState, worktree })
    return snapshot
  }

  private async getDiffInternal(cwd: string, path: string, scope: GitDiffScope): Promise<GitFileDiff> {
    const snapshot = await this.targetSnapshot(cwd, '', [path])
    const statusId = this.statusCache.get(snapshot.root)?.snapshotId
    const file = snapshot.files.find((candidate) => candidate.path === path)
    if (!file) throw new Error('文件已不在 Git 变更列表中')
    safeRepoPath(snapshot.root, path)
    let patch: string
    if (file.kind === 'untracked') {
      if (scope === 'staged') throw new Error('未跟踪文件尚未暂存')
      patch = await this.untrackedPatch(snapshot.root, path)
    } else {
      patch = await this.rawDiff(snapshot.root, path, scope, false)
    }
    const key = JSON.stringify([snapshot.root, path, scope])
    const previous = this.displayedDiffs.get(key)
    snapshot.snapshotId = previous && previous.statusId === statusId
      ? previous.patch === patch ? previous.snapshotId : randomUUID()
      : statusId ?? randomUUID()
    const worktree = new Map<string, string>()
    if (scope === 'unstaged') await this.fingerprintWorktree(snapshot.root, [path], worktree)
    this.displayedDiffs.set(key, { snapshotId: snapshot.snapshotId, statusId, patch, worktree: worktree.get(path) })
    const parsed = parseUnifiedDiff(patch, snapshot.snapshotId, path, scope)
    parsed.oldPath = file.oldPath
    if (file.kind === 'untracked') parsed.selectable = false
    const { headerLines: _headerLines, ...wire } = parsed
    return wire
  }

  private async stagePathsInternal(cwd: string, snapshotId: string, paths: string[], nativeGuard?: () => Promise<void>): Promise<GitWorkspaceSnapshot> {
    const snapshot = await this.targetSnapshot(cwd, snapshotId, paths)
    const selected = this.validatePaths(snapshot, paths, (file) => file.unstaged)
    await nativeGuard?.()
    await runGitBuffer(snapshot.root, ['add', '-A', '--', ...selected])
    return this.changedTargetSnapshot(snapshot)
  }

  private async unstagePathsInternal(cwd: string, snapshotId: string, paths: string[], nativeGuard?: () => Promise<void>): Promise<GitWorkspaceSnapshot> {
    const snapshot = await this.targetSnapshot(cwd, snapshotId, paths)
    const selected = this.validatePaths(snapshot, paths, (file) => file.staged)
    await nativeGuard?.()
    if (snapshot.head) {
      await runGitBuffer(snapshot.root, ['restore', '--staged', '--', ...selected])
    } else {
      await runGitBuffer(snapshot.root, ['rm', '--cached', '-r', '--ignore-unmatch', '--', ...selected])
    }
    return this.changedTargetSnapshot(snapshot)
  }

  private async discardPathsInternal(cwd: string, snapshotId: string, paths: string[], nativeDiscard?: {
    guard(): Promise<void>
    unlinkUntracked(root: string, path: string): Promise<void>
  }): Promise<GitWorkspaceSnapshot> {
    const snapshot = await this.targetSnapshot(cwd, snapshotId, paths)
    const selected = this.validatePaths(snapshot, paths, (file) => file.unstaged && !file.conflicted)
    const displayed = this.statusCache.get(snapshot.root)
    const original = displayed?.snapshotId === snapshotId ? this.snapshotObjects.get(displayed)?.worktree : undefined
    const current = new Map<string, string>()
    await this.fingerprintWorktree(snapshot.root, selected, current)
    for (const path of selected) {
      const diff = this.displayedDiffs.get(JSON.stringify([snapshot.root, path, 'unstaged']))
      const expected = diff?.snapshotId === snapshotId ? diff.worktree : original?.get(path)
      if (!expected || expected !== current.get(path)) throw new Error(`所选文件内容已变化，请刷新后重试：${path}`)
    }
    for (const path of selected) {
      const file = snapshot.files.find((candidate) => candidate.path === path) as GitFileStatus
      if (nativeDiscard) await nativeDiscard.guard()
      if (file.kind === 'untracked') {
        if (nativeDiscard) await nativeDiscard.unlinkUntracked(snapshot.root, path)
        else await rm(safeRepoPath(snapshot.root, path), { force: true, recursive: false })
      } else {
        await runGitBuffer(snapshot.root, ['restore', '--worktree', '--', path])
      }
    }
    return this.changedTargetSnapshot(snapshot)
  }

  private async applySelectionInternal(request: GitSelectionRequest, nativeGuard?: () => Promise<void>): Promise<GitWorkspaceSnapshot> {
    const snapshot = await this.targetSnapshot(request.cwd, request.snapshotId, [request.path])
    const file = snapshot.files.find((candidate) => candidate.path === request.path)
    if (!file) throw new Error('文件状态已变化，请刷新后重试')
    if (file.kind === 'untracked' || file.conflicted) throw new Error('此文件只支持整文件操作')
    const scope: GitDiffScope = request.action === 'stage' ? 'unstaged' : 'staged'
    if (request.action === 'discard') {
      // Discard always operates on the worktree diff.
      if (!file.unstaged) throw new Error('文件没有未暂存修改')
    } else if (scope === 'unstaged' ? !file.unstaged : !file.staged) {
      throw new Error('文件在所选范围中没有修改')
    }

    const forwardScope: GitDiffScope = request.action === 'unstage' ? 'staged' : 'unstaged'
    const forwardPatch = await this.rawDiff(snapshot.root, request.path, forwardScope, false)
    const displayed = this.displayedDiffs.get(JSON.stringify([snapshot.root, request.path, forwardScope]))
    if (displayed?.snapshotId !== request.snapshotId || displayed.patch !== forwardPatch) {
      throw new Error('所选文件差异已变化，请刷新后重试')
    }
    const forward = parseUnifiedDiff(forwardPatch, request.snapshotId, request.path, forwardScope)
    if (!forward.selectable) throw new Error('此差异不支持 hunk/行级操作')
    const selectedLines = request.lineIds?.length
      ? forward.hunks.flatMap((hunk) => hunk.lines).filter((line) => request.lineIds?.includes(line.id))
      : forward.hunks.find((hunk) => hunk.id === request.hunkId)?.lines.filter((line) => line.kind === 'add' || line.kind === 'delete')
    if (!selectedLines?.length) throw new Error('没有选择可应用的差异行')
    const keys = new Set(selectedLines.map((line) => canonicalChangeKey(line, false)).filter((key): key is string => Boolean(key)))

    const reverse = request.action !== 'stage'
    const applySource = reverse
      ? parseUnifiedDiff(
          await this.rawDiff(snapshot.root, request.path, forwardScope, true),
          snapshot.snapshotId,
          request.path,
          forwardScope
        )
      : forward
    const patch = filteredPatch(applySource, keys, reverse)
    const cached = request.action === 'stage' || request.action === 'unstage'
    const applyArgs = ['apply', ...(cached ? ['--cached'] : []), '--recount', '--unidiff-zero', '--whitespace=nowarn', '-']
    await nativeGuard?.()
    await runGitBuffer(snapshot.root, [...applyArgs.slice(0, 1), '--check', ...applyArgs.slice(1)], { input: patch })
    await nativeGuard?.()
    await runGitBuffer(snapshot.root, applyArgs, { input: patch })
    return this.changedTargetSnapshot(snapshot)
  }

  private async commitInternal(cwd: string, snapshotId: string, message: string, nativeGuard?: () => Promise<void>): Promise<GitCommitResult> {
    const root = resolve(await runGitText(resolve(cwd), ['rev-parse', '--show-toplevel']))
    const snapshot = this.statusCache.get(root)
    const objects = snapshot && this.snapshotObjects.get(snapshot)
    if (!snapshot || snapshot.snapshotId !== snapshotId || !objects) throw new Error('提交预览已失效，请刷新后重试')
    const [head, index] = await settleAll([
      runGitText(root, ['rev-parse', '--verify', 'HEAD']).catch(error => {
        if (snapshot.head) throw error
        return null
      }),
      runGitBuffer(root, ['ls-files', '--stage', '-z'])
    ])
    if (head !== snapshot.head || !index.equals(objects.index)) throw new Error('HEAD 或暂存区已变化，请刷新后重试')
    const normalized = message.trim()
    if (!normalized) throw new Error('提交说明不能为空')
    if (normalized.length > 10_000) throw new Error('提交说明过长')
    if (snapshot.conflictCount > 0) throw new Error('存在未解决冲突，无法提交')
    if (snapshot.stagedCount === 0) throw new Error('暂存区没有可提交的修改')
    await nativeGuard?.()
    const output = await runGitText(snapshot.root, ['commit', '--file=-'], {
      input: `${normalized}\n`,
      timeoutMs: 10 * 60_000,
      env: { GIT_EDITOR: 'true' }
    })
    // Commit already succeeded; a failed follow-up read leaves its hash unknown.
    const commit = await runGitText(snapshot.root, ['rev-parse', 'HEAD']).catch(() => '')
    return { commit, summary: output, snapshot: await this.changedTargetSnapshot(snapshot) }
  }

  private async readConflictInternal(cwd: string, path: string, nativeReadWorking?: NativeConflictWorkingRead): Promise<GitConflictContent> {
    const snapshot = await this.getStatusInternal(cwd)
    const file = snapshot.files.find((candidate) => candidate.path === path && candidate.conflicted)
    if (!file) throw new Error('文件不再处于冲突状态')
    const target = safeRepoPath(snapshot.root, path)
    const stages = await this.readConflictStages(snapshot.root, path)
    const [base, ours, theirs, working] = await settleAll([
      this.previewConflictStage(snapshot.root, 1, path, stages.get(1)),
      this.previewConflictStage(snapshot.root, 2, path, stages.get(2)),
      this.previewConflictStage(snapshot.root, 3, path, stages.get(3)),
      nativeReadWorking ? nativeReadWorking(snapshot.root, path) : this.previewConflictWorking(target)
    ])
    const parts = [base, ours, theirs, working]
    const binary = parts.some(part => part.binary || (part.bytes && (part.bytes.includes(0) || !isUtf8(part.bytes))))
    return {
      path, stages: { base: stages.has(1), ours: stages.has(2), theirs: stages.has(3) },
      stageModes: { base: stages.get(1) ?? null, ours: stages.get(2) ?? null, theirs: stages.get(3) ?? null },
      base: binary ? undefined : base.bytes?.toString('utf8'),
      ours: binary ? undefined : ours.bytes?.toString('utf8'),
      theirs: binary ? undefined : theirs.bytes?.toString('utf8'),
      working: binary ? undefined : working.bytes?.toString('utf8'),
      binary, truncated: parts.some(part => part.truncated)
    }
  }

  private async previewConflictWorking(target: string): Promise<ConflictPreview> {
    const stat = await lstat(target).catch((error: unknown) => { if (isMissing(error)) return undefined; throw error })
    if (!stat) return {}
    if (!stat.isFile()) return { binary: true }
    if (stat.size > MAX_CONFLICT_TEXT) return { truncated: true }
    const file = await open(target, fsConstants.O_RDONLY | fsConstants.O_NOFOLLOW | fsConstants.O_NONBLOCK)
    try {
      const opened = await file.stat()
      if (!opened.isFile() || opened.dev !== stat.dev || opened.ino !== stat.ino) throw new Error('冲突工作文件已变化，请刷新')
      if (opened.size > MAX_CONFLICT_TEXT) return { truncated: true }
      return { bytes: await readGitConflictBytes(file, opened.size) }
    } finally { await file.close() }
  }

  private async resolveConflictInternal(
    cwd: string,
    snapshotId: string,
    path: string,
    strategy: 'ours' | 'theirs' | 'content',
    content?: string,
    nativeFilesystem?: NativeConflictFilesystem
  ): Promise<GitWorkspaceSnapshot> {
    const snapshot = await this.assertSnapshot(cwd, snapshotId)
    const file = snapshot.files.find((candidate) => candidate.path === path && candidate.conflicted)
    if (!file) throw new Error('文件不再处于冲突状态')
    const target = safeRepoPath(snapshot.root, path)
    const stages = await this.readConflictStages(snapshot.root, path)
    // The native write seam supports ordinary stages only. checkout-index may
    // materialize a symlink as a regular file (e.g. core.symlinks=false).
    if ([...stages.values()].some(mode => mode === '160000' || mode === 'unsupported'
      || (mode === '120000' && (nativeFilesystem || strategy === 'content')))) {
      throw new Error('此 Git 冲突阶段类型不支持在此解决')
    }
    if (strategy === 'content') {
      if (typeof content !== 'string') throw new Error('缺少冲突解决内容')
      if (nativeFilesystem) await nativeFilesystem.writeContent(snapshot.root, path, content)
      else {
        const temp = `${target}.${randomUUID()}.pion-merge`
        await mkdir(dirname(target), { recursive: true })
        await writeFile(temp, Buffer.from(content))
        await rename(temp, target)
      }
    } else {
      const stage = strategy === 'ours' ? 2 : 3
      const mode = stages.get(stage)
      if (mode === undefined) {
        if (nativeFilesystem) await nativeFilesystem.removeMissingSide(snapshot.root, path)
        else await rm(target, { force: true })
      } else {
        await this.conflictStageSize(snapshot.root, stage, path)
        // Git owns materialization (including executable mode or legacy
        // symlink handling) independently of the text preview limit.
        await runGitBuffer(snapshot.root, ['checkout-index', '--force', `--stage=${stage}`, '--', path])
      }
    }
    await runGitBuffer(snapshot.root, ['add', '-A', '--', path])
    return this.changedSnapshot(snapshot.root)
  }

  private async continueOperationInternal(cwd: string, snapshotId: string): Promise<GitWorkspaceSnapshot> {
    const snapshot = await this.assertSnapshot(cwd, snapshotId)
    if (snapshot.conflictCount > 0) throw new Error('仍有未解决冲突')
    const args = snapshot.operation === 'merge' ? ['merge', '--continue']
      : snapshot.operation === 'rebase' ? ['rebase', '--continue']
        : snapshot.operation === 'cherry-pick' ? ['cherry-pick', '--continue']
          : snapshot.operation === 'revert' ? ['revert', '--continue']
            : null
    if (!args) throw new Error('当前没有可继续的 Git 操作')
    await runGitBuffer(snapshot.root, args, { env: { GIT_EDITOR: 'true' }, timeoutMs: 10 * 60_000 })
    return this.changedSnapshot(snapshot.root)
  }

  private async abortOperationInternal(cwd: string, snapshotId: string): Promise<GitWorkspaceSnapshot> {
    const snapshot = await this.assertSnapshot(cwd, snapshotId)
    const args = snapshot.operation === 'merge' ? ['merge', '--abort']
      : snapshot.operation === 'rebase' ? ['rebase', '--abort']
        : snapshot.operation === 'cherry-pick' ? ['cherry-pick', '--abort']
          : snapshot.operation === 'revert' ? ['revert', '--abort']
            : null
    if (!args) throw new Error('当前没有可中止的 Git 操作')
    await runGitBuffer(snapshot.root, args)
    return this.changedSnapshot(snapshot.root)
  }

  private async targetSnapshot(cwd: string, snapshotId: string, paths: string[]): Promise<GitWorkspaceSnapshot> {
    const root = resolve(await runGitText(resolve(cwd), ['rev-parse', '--show-toplevel']))
    const selected = [...new Set(paths)]
    if (!selected.length) throw new Error('请选择文件')
    for (const path of selected) safeRepoPath(root, path)
    const parsed = parsePorcelainV2((await runGitBuffer(root, [
      'status', '--porcelain=v2', '-z', '--branch', '--untracked-files=all', '--', ...selected
    ])).toString('utf8'))
    return {
      ...parsed, root, snapshotId, operation: 'none', capturedAt: Date.now(),
      stagedCount: parsed.files.filter(file => file.staged).length,
      unstagedCount: parsed.files.filter(file => file.unstaged).length,
      conflictCount: parsed.files.filter(file => file.conflicted).length
    }
  }

  private async changedTargetSnapshot(target: GitWorkspaceSnapshot): Promise<GitWorkspaceSnapshot> {
    // The Git write has succeeded; an optional display refresh cannot undo it.
    const previous = this.statusCache.get(target.root) ?? target
    try {
      return await this.changedSnapshot(target.root)
    } catch {
      this.statusCache.delete(target.root)
      return previous
    }
  }

  private async assertSnapshot(cwd: string, expected: string): Promise<GitWorkspaceSnapshot> {
    const snapshot = await this.getStatusInternal(cwd)
    if (snapshot.snapshotId !== expected) throw new Error('工作区已发生变化，请刷新审查内容后重试')
    return snapshot
  }

  private validatePaths(
    snapshot: GitWorkspaceSnapshot,
    paths: string[],
    allowed: (file: GitFileStatus) => boolean
  ): string[] {
    const unique = [...new Set(paths)]
    if (unique.length === 0 || unique.length > 200) throw new Error('请选择 1–200 个文件')
    for (const path of unique) {
      safeRepoPath(snapshot.root, path)
      const file = snapshot.files.find((candidate) => candidate.path === path)
      if (!file || !allowed(file)) throw new Error(`文件状态已变化：${path}`)
    }
    return unique
  }

  private async changedSnapshot(cwd: string): Promise<GitWorkspaceSnapshot> {
    const sink = this.sink
    const epoch = this.sinkEpoch
    const snapshot = await this.getStatusInternal(cwd)
    const update: GitSnapshotUpdate = { snapshot }
    if (sink && this.sink === sink && this.sinkEpoch === epoch && sink.isAlive()
      && this.sink === sink && this.sinkEpoch === epoch) sink.send(SNAPSHOT_CHANNEL, update)
    return snapshot
  }

  private async rawDiff(root: string, path: string, scope: GitDiffScope, reverse: boolean): Promise<string> {
    const args = [
      'diff',
      ...stageLabel(scope),
      ...(reverse ? ['-R'] : []),
      '--no-ext-diff',
      '--no-textconv',
      '--binary',
      '--full-index',
      '--unified=3',
      '--',
      path
    ]
    return (await runGitBuffer(root, args)).toString('utf8')
  }

  private async untrackedPatch(root: string, path: string): Promise<string> {
    const target = safeRepoPath(root, path)
    const stat = await lstat(target)
    if (!stat.isFile() || stat.size > 4 * 1024 * 1024) {
      return `diff --git a/${path} b/${path}\nBinary files /dev/null and b/${path} differ\n`
    }
    const bytes = await readFile(target)
    if (bytes.includes(0)) return `diff --git a/${path} b/${path}\nBinary files /dev/null and b/${path} differ\n`
    const text = bytes.toString('utf8')
    if (!text) return `diff --git a/${path} b/${path}\nnew file mode 100644\n`
    const lines = text.endsWith('\n') ? text.slice(0, -1).split('\n') : text.split('\n')
    return [
      `diff --git a/${path} b/${path}`,
      'new file mode 100644',
      '--- /dev/null',
      `+++ b/${path}`,
      `@@ -0,0 +1,${lines.length} @@`,
      ...lines.map((line) => `+${line}`),
      ...(text.endsWith('\n') ? [] : ['\\ No newline at end of file']),
      ''
    ].join('\n')
  }

  private async fingerprintWorktree(root: string, paths: string[], contents?: Map<string, string>): Promise<string> {
    if (this.fingerprintCache.size > 20_000) this.fingerprintCache.clear()
    const aggregate = createHash('sha256')
    for (const path of [...paths].sort()) {
      const target = safeRepoPath(root, path)
      const key = `${root}\0${path}`
      try {
        const stat = await lstat(target)
        const signature = `${stat.dev}:${stat.ino}:${stat.mode}:${stat.size}:${stat.mtimeMs}:${stat.ctimeMs}`
        let digest = this.fingerprintCache.get(key)?.signature === signature
          ? this.fingerprintCache.get(key)!.digest
          : ''
        if (!digest) {
          const file = createHash('sha256')
          if (stat.isSymbolicLink()) {
            file.update(await readlink(target))
          } else if (stat.isFile()) {
            for await (const chunk of createReadStream(target)) file.update(chunk as Buffer)
          } else {
            file.update(`special:${stat.mode}`)
          }
          digest = file.digest('hex')
          this.fingerprintCache.set(key, { signature, digest })
        }
        contents?.set(path, `${stat.mode}:${digest}`)
        aggregate.update(path).update('\0').update(signature).update('\0').update(digest).update('\0')
      } catch (error) {
        if (!isMissing(error)) throw error
        contents?.set(path, 'missing')
        aggregate.update(path).update('\0missing\0')
      }
    }
    return aggregate.digest('hex')
  }

  private async readConflictStages(root: string, path: string): Promise<Map<1 | 2 | 3, GitConflictStageMode>> {
    const records = await runGitBuffer(root, ['ls-files', '--unmerged', '-z', '--', `:(literal)${path}`])
    const stages = new Map<1 | 2 | 3, GitConflictStageMode>()
    for (const record of records.toString('utf8').split('\0')) {
      if (!record) continue
      const tab = record.indexOf('\t')
      const header = /^([0-7]{6}) [0-9a-f]+ ([123])$/.exec(record.slice(0, tab))
      if (tab < 0 || !header || record.slice(tab + 1) !== path) throw new Error('Git 冲突索引记录无效，请刷新后重试')
      const stage = Number(header[2]) as 1 | 2 | 3
      if (stages.has(stage)) throw new Error('Git 冲突索引记录重复，请刷新后重试')
      stages.set(stage, conflictStageMode(header[1]))
    }
    if (stages.size === 0) throw new Error('文件不再处于冲突状态')
    return stages
  }

  private async conflictStageSize(root: string, stage: 1 | 2 | 3, path: string): Promise<number> {
    const size = (await runGitBuffer(root, ['cat-file', '-s', `:${stage}:${path}`])).toString('utf8').trim()
    if (!/^\d+$/.test(size) || !Number.isSafeInteger(Number(size))) throw new Error('Git 冲突对象大小无效')
    return Number(size)
  }

  private async previewConflictStage(root: string, stage: 1 | 2 | 3, path: string, mode?: GitConflictStageMode): Promise<ConflictPreview> {
    if (mode === undefined) return {}
    if (mode === '160000' || mode === 'unsupported') return { binary: true }
    const size = await this.conflictStageSize(root, stage, path)
    if (mode === '120000') return { binary: true }
    if (size > MAX_CONFLICT_TEXT) return { truncated: true }
    const bytes = await runGitBuffer(root, ['show', `:${stage}:${path}`])
    if (bytes.length !== size) throw new Error('Git 冲突对象已变化，请刷新')
    return { bytes }
  }

  private async detectOperation(root: string): Promise<GitOperation> {
    const checks: Array<[GitOperation, string]> = [
      ['merge', 'MERGE_HEAD'],
      ['rebase', 'rebase-merge'],
      ['rebase', 'rebase-apply'],
      ['cherry-pick', 'CHERRY_PICK_HEAD'],
      ['revert', 'REVERT_HEAD']
    ]
    for (const [operation, marker] of checks) {
      const path = await runGitText(root, ['rev-parse', '--git-path', marker])
      try {
        await access(resolve(root, path), fsConstants.F_OK)
        return operation
      } catch (error) {
        if (!isMissing(error)) throw error
      }
    }
    return 'none'
  }
}
