import { dirname, isAbsolute, resolve } from 'node:path'
import { realpath } from 'node:fs/promises'
import { mutateSessionFile } from './session-files'
import type { BranchInfo } from '../../../shared/types'
import { createWorktreeBranch, listBranchInfos, renameGitBranch, type NativeWorktreeHooks } from '../../git'
import type { ProjectPaths } from '../../project-paths'
import { prepareWorktreeBranchDeletion } from '../../git/branch-delete'
import type { BranchDeleteRequest, BranchDeleteResult } from '../../../shared/branches'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type WorktreesPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable'
  | 'assertWorktreeWritersIdle' | 'backendPool' | 'branchDeletionCwd' | 'changingWorktrees'
  | 'deletedSubagentParentPaths' | 'finishSessionRemoval' | 'forgetRemovedSessionSource'
  | 'getActiveBackend' | 'getPendingExtensionUiRequests' | 'getPendingToolPermissionRequests'
  | 'markSubagentBackendGone' | 'pushSubagentSessions' | 'pushUnreadSessions'
  | 'retainSessionFileResources' | 'retainStoppingBackend' | 'runStore' | 'sessionDirFor'
  | 'sessionListCache' | 'sessionManagerSignatures' | 'sessionManagers' | 'sessionModelPreferences'
  | 'sessionRemovalPaths' | 'sessionSelectionGeneration' | 'setStatus' | 'status' | 'stopHistoryWriter'
  | 'stopWorktreeWriters' | 'stopping' | 'subagentVisibilityRevision' | 'unreadSessionPaths'
  | 'usageLedger' | 'win' | 'withProjectWritersStopped'
>

export function movingWorktree(bridge: WorktreesPort, cwd: string): boolean {
  return bridge.branchDeletionCwd === cwd || bridge.changingWorktrees?.has(cwd) === true
}

export function assertWorktreeWritersIdle(bridge: WorktreesPort, target: string, reserved: Set<BackendRecord>): void {
  if (bridge.backendPool.hasPendingStartForCwd(target)) throw new Error('目标工作树 Agent 正在启动')
  for (const backend of bridge.backendPool.values()) {
    if (resolve(backend.cwd) !== target) continue
    if (backend.historyStopFailed) {
      throw new Error('旧Agent退出未确认，请重启 Oneiron 后再操作')
    }
    if (backend.phase === 'starting' || (backend.busy && !reserved.has(backend))
      || backend.compacting || backend.awaitingRetry || backend.activeRunId
      || backend.pendingRunIds.length > 0 || (backend.localFollowUps?.length ?? 0) > 0
      || (backend.companionRunIds?.length ?? 0) > 0 || (backend.directSteering?.length ?? 0) > 0
      || (backend.rawQueue?.steering.length ?? 0) > 0 || (backend.rawQueue?.followUp.length ?? 0) > 0
      || backend.localQueueDispatching || backend.localQueueDispatchPromise || backend.runCompletionPromise
      || backend.controlDispatchPromises?.size
      || backend.checkpointCreatePromise || backend.checkpointRefreshPromise || backend.subagentsModePending
      || (backend.sessionPath && bridge.runStore.hasUnsettledSessionRuns(backend.sessionPath))) {
      throw new Error('请等待所有运行、压缩及收尾完成，并清空排队消息后再变更工作树')
    }
  }
  if (bridge.runStore.hasUnsettledCwdRuns(target)
    || bridge.getPendingToolPermissionRequests().some(request => request.cwd && resolve(request.cwd) === target)
    || bridge.getPendingExtensionUiRequests().some(request => request.cwd && resolve(request.cwd) === target)) {
    throw new Error('请等待运行记录及待处理请求全部收尾后再变更工作树')
  }
}

export async function stopWorktreeWriters(bridge: WorktreesPort, cwds: ReadonlySet<string>, reserved: Set<BackendRecord>, check: () => Promise<void>,
  affected: (cwd: string, path?: string) => boolean = () => true) {
  const targets = [...bridge.backendPool.values()].filter(backend => cwds.has(backend.cwd) && affected(backend.cwd, backend.sessionPath))
  for (const backend of targets) {
    if (backend.phase !== 'running') throw new Error('目标 Agent 未就绪，请稍后再变更工作树')
    reserved.add(backend)
    backend.historyMutation = true
    backend.busy = true
  }
  for (const backend of targets) {
    await check()
    const state = await backend.client.getState()
    await check()
    if (state.isStreaming || state.isCompacting || state.pendingMessageCount > 0) {
      throw new Error('目标 Agent 仍在运行或有排队消息，请稍后再变更工作树')
    }
  }
  for (const backend of targets) {
    await check()
    try {
      bridge.markSubagentBackendGone(backend, false)
      await bridge.stopHistoryWriter(backend)
    } catch (error) {
      bridge.retainStoppingBackend(backend)
      throw error
    }
    if (backend.sessionPath) {
      const path = resolve(backend.sessionPath)
      bridge.sessionManagers.delete(path)
      bridge.sessionManagerSignatures.delete(path)
    }
    await check()
  }
}

export async function withProjectRename(
  bridge: WorktreesPort,
  cwds: ReadonlySet<string>,
  assertCurrent: () => void,
  change: () => Promise<ProjectPaths>
) {
  return bridge.withProjectWritersStopped(cwds, assertCurrent, async () => {
    const paths = await change()
    for (const [from, to] of paths.directories) {
      bridge.sessionListCache?.invalidate(from)
      bridge.sessionListCache?.invalidate(to)
    }
    for (const [from, to] of paths.sessions) {
      bridge.forgetRemovedSessionSource(from)
      bridge.forgetRemovedSessionSource(to)
      const unread = bridge.unreadSessionPaths.get(from)
      if (unread) {
        bridge.unreadSessionPaths.delete(from)
        bridge.unreadSessionPaths.set(to, { ...unread, cwd: paths.cwd(unread.cwd) })
      }
    }
    if (bridge.activeCwd && paths.directories.has(bridge.activeCwd)) {
      bridge.activeCwd = paths.cwd(bridge.activeCwd)
      bridge.activeSessionPath = bridge.activeSessionPath && paths.sessions.get(bridge.activeSessionPath)
      bridge.activeKey = null
      bridge.setStatus({ phase: 'ready', cwd: bridge.activeCwd, error: undefined })
    }
    bridge.pushUnreadSessions()
    return paths
  })
}

/** The project review owns the discovered identity and the archive snapshot. */
export async function deleteProjectSession(bridge: WorktreesPort, source: { cwd: string; sessionPath: string; sessionId: string }, assertCurrent: () => void,
  committed: () => void, warning: (message: string) => void) {
  const path = source.sessionPath
  const removals = bridge.sessionRemovalPaths ??= new Set<string>()
  if (!bridge.changingWorktrees?.has(source.cwd) || !bridge.usageLedger || removals.has(path)
    || dirname(path) !== bridge.sessionDirFor(source.cwd)) throw new Error('Project session unavailable')
  removals.add(path)
  try {
    await mutateSessionFile({ source: path, ledger: bridge.usageLedger,
      hooks: { source, assertCurrent, beforeMutation: assertCurrent, committed, warning },
      assertDestinationFree: () => {}, retain: resources => bridge.retainSessionFileResources(resources),
      forgetSource: removed => bridge.forgetRemovedSessionSource(removed) })
    await bridge.finishSessionRemoval(path, source.cwd, true)
  } finally {
    removals.delete(path)
  }
}

export async function finishSessionRemoval(bridge: WorktreesPort, source: string, cwd: string, deleted: boolean) {
  if (deleted) {
    bridge.deletedSubagentParentPaths ??= new Set<string>()
    bridge.deletedSubagentParentPaths.add(source)
    bridge.subagentVisibilityRevision = (bridge.subagentVisibilityRevision ?? 0) + 1
    bridge.pushSubagentSessions()
  }
  if (bridge.unreadSessionPaths.delete(source)) bridge.pushUnreadSessions()
  bridge.sessionListCache?.invalidate(cwd)
  await bridge.sessionModelPreferences?.deleteSessionModel(source)
}

/** Reserve the target worktree and its actual backend instances through both Git writes. */
export async function deleteBranch(
  bridge: WorktreesPort,
  request: BranchDeleteRequest, ownerId: number, assertExternalIdle: () => void | Promise<void>, nativeHooks?: NativeWorktreeHooks
): Promise<BranchDeleteResult> {
  bridge.assertHistoryAvailable()
  if (!request || typeof request.projectCwd !== 'string' || !request.projectCwd
    || typeof request.cwd !== 'string' || !request.cwd || typeof request.name !== 'string' || !request.name
    || request.projectCwd.includes('\0') || request.cwd.includes('\0') || request.name.includes('\0')
    || typeof assertExternalIdle !== 'function') throw new Error('无效的分支删除参数')
  for (const cwd of [request.cwd, request.projectCwd]) {
    if (!isAbsolute(cwd) || resolve(cwd) !== cwd
      || cwd.split(/[\\/]/).some((part) => part.toLowerCase() === '.git')) {
      throw new Error('工作树路径无效')
    }
  }
  const target = request.cwd
  const project = request.projectCwd
  const generation = bridge.sessionSelectionGeneration
  const reserved = new Set<BackendRecord>()
  const assertOwner = (): void => {
    if (!bridge.win || bridge.win.webContents.id !== ownerId || bridge.stopping
      || (typeof bridge.win.isDestroyed === 'function' && bridge.win.isDestroyed())
      || (typeof bridge.win.webContents.isDestroyed === 'function' && bridge.win.webContents.isDestroyed())
      || generation !== bridge.sessionSelectionGeneration) throw new Error('窗口或会话已变化，未继续删除分支')
    if (target === project) throw new Error('不能删除主工作树')
    if (resolve(bridge.activeCwd ?? bridge.status.cwd ?? project) === target
      || (bridge.getActiveBackend() && resolve(bridge.getActiveBackend()!.cwd) === target)) {
      throw new Error('请先切换到主工作树再删除')
    }
  }
  const assertIdle = (): void => {
    assertOwner()
    bridge.assertWorktreeWritersIdle(target, reserved)
  }
  const assertDeletionIdle = async (stage?: 'removed'): Promise<void> => {
    assertIdle()
    await assertExternalIdle()
    // After worktree remove, the surviving branch belongs to the main repository.
    if (stage !== 'removed' && await realpath(target) !== target) {
      throw new Error('Agent 工作目录包含别名或符号链接，不能删除分支')
    }
    assertIdle()
  }
  assertIdle()
  bridge.branchDeletionCwd = target
  try {
    const commit = await prepareWorktreeBranchDeletion(project, target, request.name, assertDeletionIdle, nativeHooks)
    assertIdle()
    await bridge.stopWorktreeWriters(new Set([target]), reserved, assertDeletionIdle)
    return await commit()
  } finally {
    for (const backend of reserved) {
      backend.historyMutation = false
      backend.busy = false
    }
    bridge.branchDeletionCwd = undefined
  }
}

export async function listBranches(cwd: string): Promise<BranchInfo[]> {
  return listBranchInfos(cwd)
}

export async function createBranch(cwd: string, branchName: string, nativeHooks?: NativeWorktreeHooks): Promise<BranchInfo> {
  return createWorktreeBranch(cwd, branchName, nativeHooks)
}

export async function renameBranch(cwd: string, oldBranchName: string, newBranchName: string): Promise<BranchInfo> {
  return renameGitBranch(cwd, oldBranchName, newBranchName)
}
