import { resolve } from 'node:path'
import type { AgentMode, MessageRevertRequest, MessageRevertResult } from '../../../shared/types'
import { revertSessionMessage, type NativeMessageRevertProof } from '../message-revert'
import { sessionBranch, sessionMode } from '../wire'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type RewindPort = Pick<BridgeRuntime,
  | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable' | 'backendPool' | 'desiredModes'
  | 'ensureActiveBackend' | 'getActiveBackend' | 'getPendingExtensionUiRequests'
  | 'getPendingToolPermissionRequests' | 'hiddenSubagentBackends' | 'historyRevision'
  | 'historyStopStatusErrors' | 'markSubagentBackendGone' | 'policyPipes' | 'pushRunCheckpoint'
  | 'pushRunningSessionPaths' | 'pushSessionInfo' | 'pushSubagentSessions' | 'refresh'
  | 'retainStoppingBackend' | 'runStore' | 'sessionManagerSignatures' | 'sessionManagers'
  | 'sessionSelectionGeneration' | 'setStatus' | 'status' | 'stopHistoryWriter' | 'stopping'
  | 'subagentSessionStore' | 'subagentVisibilityRevision' | 'usageLedger' | 'win'
>

/** Rewind conversation only, with exactly one writer and a durable SDK branch marker. */
export async function revertMessage(bridge: RewindPort, request: MessageRevertRequest, ownerId: number,
  nativeIntent?: { proof: NativeMessageRevertProof; assertCurrent(): void; backend: BackendRecord; client: BackendRecord['client'] }
): Promise<MessageRevertResult> {
  if (!bridge.win || bridge.win.webContents.id !== ownerId) throw new Error('只允许所属主窗口撤销消息')
  bridge.assertHistoryAvailable()
  if (!request || typeof request.sessionPath !== 'string' || !request.sessionPath
    || typeof request.sessionId !== 'string' || !request.sessionId
    || typeof request.entryId !== 'string' || !request.entryId
    || (request.expectedLeafId !== null && (typeof request.expectedLeafId !== 'string'
      || !request.expectedLeafId))) throw new Error('无效的消息撤销参数')
  const target = resolve(request.sessionPath)
  const backend = nativeIntent?.backend ?? bridge.getActiveBackend()
  if (!backend || backend.phase !== 'running' || backend.historyStopFailed
    || (nativeIntent ? bridge.backendPool.get(backend.key) !== backend || backend.client !== nativeIntent.client
      : bridge.activeSessionPath !== target)
    || backend.sessionPath !== target) throw new Error('请等待所选会话就绪后再撤销')
  const client = backend.client
  let writerStopped = false
  if (bridge.stopping
    || backend.busy || backend.compacting || backend.awaitingRetry || backend.activeRunId
    || backend.pendingRunIds.length > 0 || (backend.localFollowUps?.length ?? 0) > 0
    || (backend.companionRunIds?.length ?? 0) > 0 || (backend.directSteering?.length ?? 0) > 0
    || (backend.rawQueue?.steering.length ?? 0) > 0 || (backend.rawQueue?.followUp.length ?? 0) > 0
    || backend.localQueueDispatching || backend.localQueueDispatchPromise || backend.runCompletionPromise
    || backend.controlDispatchPromises?.size
    || backend.checkpointCreatePromise || backend.checkpointRefreshPromise || backend.subagentsModePending
    || bridge.runStore.hasUnsettledSessionRuns(target)
    || bridge.getPendingToolPermissionRequests().some((item) => item.sessionPath === target)
    || bridge.getPendingExtensionUiRequests().some((item) => item.sessionPath === target)) {
    throw new Error('请等待运行、压缩及收尾完成，并清空排队消息后再撤销')
  }
  const generation = bridge.sessionSelectionGeneration
  const assertOwner = (): void => {
    nativeIntent?.assertCurrent()
    if (bridge.stopping || bridge.win?.webContents.id !== ownerId || generation !== bridge.sessionSelectionGeneration
      || (nativeIntent ? backend.client !== client || backend.sessionPath !== target || resolve(backend.cwd) !== nativeIntent.proof.cwd
        || (writerStopped ? [...bridge.backendPool.values()].some(writer => writer.sessionPath === target)
          : bridge.backendPool.get(backend.key) !== backend || backend.phase !== 'running')
        : bridge.activeKey !== backend.key || bridge.activeSessionPath !== target)) {
      throw new Error('会话已切换，未撤销消息')
    }
  }
  bridge.historyRevision += 1
  backend.historyMutation = true

  backend.busy = true // reserve this writer without starting an Agent run
  let stoppingWriter = false
  try {
    const state = await client.getState()
    assertOwner()
    if (state.sessionId !== request.sessionId || !state.sessionFile || resolve(state.sessionFile) !== target
      || state.isStreaming || state.isCompacting || state.pendingMessageCount > 0) throw new Error('会话状态已变化，请刷新后重试')
    let mode: AgentMode
    if (nativeIntent) {
      const current = await bridge.policyPipes.get(client)?.runDesktop({ name: 'rewind-mode', argument: request.entryId,
        sessionId: request.sessionId, sessionPath: target, leafId: request.expectedLeafId })
      assertOwner()
      if (current !== 'build' && current !== 'plan') throw new Error('会话分支已变化，请刷新后重试')
      mode = current
    } else {
      const history = await client.getEntries()
      assertOwner()
      const branch = sessionBranch(history.entries, history.leafId)
      const position = branch.findIndex(entry => entry.id === request.entryId && entry.type === 'message' && entry.message.role === 'user')
      if (history.leafId !== request.expectedLeafId || position < 0) throw new Error('会话分支已变化，请刷新后重试')
      mode = sessionMode(branch, position)
    }

    if (nativeIntent) {
      await bridge.usageLedger?.captureSession(target).catch(error => {
        console.warn('[oneiron] usage capture:', error)
      })
      assertOwner()
    }
    // RpcClient.stop() alone can resolve before SIGKILL has actually exited.
    // Do not use a second SessionManager writer until this stronger barrier.
    stoppingWriter = true
    bridge.markSubagentBackendGone(backend, false)
    await bridge.stopHistoryWriter(backend)
    writerStopped = true
    bridge.sessionManagers.delete(target)
    bridge.sessionManagerSignatures.delete(target)
    assertOwner()
    // Synchronous revalidation + append: no selection/other host mutation can
    // interleave between the final identity check and the durable commit.
    const result: MessageRevertResult = revertSessionMessage(request, nativeIntent?.proof)
    // The same persisted parent can have retained children from several
    // process incarnations. Hide every existing incarnation only after the
    // durable commit, not the parent path: a new backend's children belong
    // to the new branch and must remain visible.
    const retained = bridge.subagentSessionStore?.list().sessions ?? []
    bridge.hiddenSubagentBackends ??= new Set()
    for (const session of retained) {
      if (session.parentSessionPath === target) bridge.hiddenSubagentBackends.add(session.backendId)
    }
    if (backend.liveState) bridge.hiddenSubagentBackends.add(backend.liveState.backendId)
    bridge.subagentVisibilityRevision = (bridge.subagentVisibilityRevision ?? 0) + 1
    // Display refresh failure must not turn a committed marker into failed undo.
    try {
      bridge.pushSubagentSessions()
      bridge.historyRevision += 1
      bridge.desiredModes.set(backend.key, mode)
      const latest = bridge.runStore.list({ sessionPath: target, metricsOnly: true, limit: 1 })[0]
      if (latest) bridge.runStore.update(latest.id, (run) => {
        run.contextTokens = undefined
        run.contextPressure = undefined
        run.contextUsagePending = true
        run.liveUsage = undefined
      }) // Historical billing and project-file checkpoints remain untouched.
      bridge.pushRunCheckpoint()
      bridge.pushRunningSessionPaths()
      if (!nativeIntent) await bridge.refresh()
    } catch (error) {
      console.warn('[oneiron] reverted history refresh failed:', error)
    }
    return result
  } catch (error) {
    if (stoppingWriter && !writerStopped) {
      // The SDK may have cleared its process pointer before actual exit. Do
      // not retry from a null pointer or start another writer for this path.
      bridge.retainStoppingBackend(backend)
      if (backend.historyStopFailed && bridge.getActiveBackend() === backend && bridge.activeSessionPath === target
        && generation === bridge.sessionSelectionGeneration) {
        bridge.setStatus({ phase: 'error', cwd: backend.cwd,
          error: '无法确认 Agent 已退出；未修改会话。请等待退出收尾后再试。' })
        ;(bridge.historyStopStatusErrors ??= new WeakMap()).set(backend, {
          client: backend.client, generation, cwd: backend.cwd, path: target, status: bridge.status
        })
      }
    }
    throw error
  } finally {
    backend.historyMutation = false
    backend.busy = false
    bridge.historyRevision += 1
    // Recreate only the idle session runtime (never a window or terminal).
    // Restores SDK context/tools/tasks from the selected persisted branch.
    if (!nativeIntent && writerStopped && !bridge.stopping && bridge.activeSessionPath === target && bridge.activeKey === backend.key) {
      void Promise.resolve().then(() => bridge.ensureActiveBackend())
        .then(() => bridge.pushSessionInfo()).catch(() => undefined)
    }
  }
}
