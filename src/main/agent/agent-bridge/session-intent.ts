import { resolve } from 'node:path'
import type { NativeP4SessionCoreHooks, NativeP4SessionForkPoints } from '../../../shared/desktop-protocol/native-p4-sessions'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { readNativeMessageRevert, type NativeMessageRevertProof } from '../message-revert'
import { sessionForkPoints } from '../wire'
import { matchesListedSession } from './session-source'
import type { BridgeRuntime } from './runtime'

type SessionIntentPort = Pick<BridgeRuntime,
  | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable' | 'assertSessionLoadAllowed'
  | 'copySession' | 'deleteSession' | 'existingNativeBackend' | 'forkSession' | 'getActiveBackend'
  | 'getPendingExtensionUiRequests' | 'getPendingToolPermissionRequests' | 'migrateSessionToProject'
  | 'openCurrentSessionManager' | 'policyPipes' | 'renameSession' | 'revertMessage' | 'runStore'
  | 'sessionBackend' | 'sessionSelectionGeneration' | 'stopping' | 'win' | 'withSessionOperation'
>

/** Host-only exact native lease. No backend creation, selection or fallback. */
export function captureNativeSessionIntent(bridge: SessionIntentPort, target: NativeConversationTarget,
  ownerId: number, assertSelection: () => void) {
  const { forkPoints, mutate, rename, noActiveWriter } = captureNativeSessionLease(bridge, target, ownerId, assertSelection)
  return { forkPoints, mutate, rename, ...(noActiveWriter && { noActiveWriter }) }
}

export function captureNativeRewindIntent(bridge: SessionIntentPort, target: NativeConversationTarget,
  ownerId: number, assertSelection: () => void) {
  // Native conversation.select grants view authority without switching the
  // Bridge's legacy active session. Capture the exact existing writer.
  const { prepareRevert, commitRevert, assertRewindIdle } = captureNativeSessionLease(bridge, target, ownerId, assertSelection, true)
  return { prepareRevert, commitRevert, assertIdle: assertRewindIdle }
}

function captureNativeSessionLease(
  bridge: SessionIntentPort,
  target: NativeConversationTarget,
  ownerId: number,
  assertSelection: () => void,
  rewind = false
) {
  target = Object.freeze({ ...target })
  const { sessionPath, sessionId, cwd } = target
  if (!sessionPath || !sessionId || resolve(sessionPath) !== sessionPath) throw new Error('Saved session required')
  // Sidebar selection can leave a different runtime active, or none at all.
  const writer = () => rewind ? bridge.existingNativeBackend(target) : bridge.sessionBackend(sessionPath)
  const backend = writer()
  const client = backend?.client
  const generation = bridge.sessionSelectionGeneration
  let mutationUsed = false
  let ownsMutation = false
  const active = () => bridge.activeSessionPath === sessionPath && (bridge.getActiveBackend() === backend
    || (ownsMutation && bridge.getActiveBackend() === null && bridge.activeKey === backend?.key))
  const selected = (): void => {
    assertSelection()
    if (!ownsMutation) {
      bridge.assertHistoryAvailable()
      bridge.assertSessionLoadAllowed(sessionPath)
      if (writer() !== backend) throw new Error('Native session writer changed')
    }
    if (bridge.stopping || bridge.win?.webContents.id !== ownerId || (backend && (backend.client !== client
      || backend.phase !== 'running' || backend.historyStopFailed || backend.capability?.applyPromise
      || backend.sessionPath !== sessionPath || resolve(backend.cwd) !== cwd))) {
      throw new Error('Native session source retired or unavailable')
    }
  }
  const branchCurrent = (): void => {
    selected()
    if (bridge.sessionSelectionGeneration !== generation) throw new Error('Native session source retired or unavailable')
  }
  const guard = (): void => {
    branchCurrent()
    if (!backend || !client || (!rewind && !active())) {
      throw new Error('Native session source retired or unavailable')
    }
  }
  const read = async (check = guard) => {
    check()
    const state = await client!.getState()
    check()
    if (state.sessionId !== sessionId || !state.sessionFile || resolve(state.sessionFile) !== sessionPath) {
      throw new Error('Native session source identity changed')
    }
    return state
  }
  const idle = (check = guard): void => {
    check()
    if (backend && (backend.busy || backend.compacting || backend.awaitingRetry || backend.activeRunId
      || backend.pendingRunIds.length || backend.controlDispatchPromises?.size
      || backend.localQueueDispatchPromise || backend.runCompletionPromise
      || backend.checkpointCreatePromise || backend.checkpointRefreshPromise || backend.subagentsModePending
      || (backend.localFollowUps?.length ?? 0) || (backend.companionRunIds?.length ?? 0)
      || (backend.directSteering?.length ?? 0) || (backend.rawQueue?.steering.length ?? 0)
      || (backend.rawQueue?.followUp.length ?? 0) || backend.localQueueDispatching)
      || bridge.runStore.hasUnsettledSessionRuns(sessionPath)
      || bridge.getPendingToolPermissionRequests().some(item => item.sessionPath === sessionPath)
      || bridge.getPendingExtensionUiRequests().some(item => item.sessionPath === sessionPath)) throw new Error('Native session source pending')
  }
  const inspect = async (name: 'fork-points' | 'session-leaf' | 'rewind-entry', argument = '', leafId: string | null = null) => {
    branchCurrent()
    const pipe = bridge.policyPipes.get(client!)
    if (!pipe) throw new Error('Native session source unavailable')
    const result = await pipe.runDesktop({ name, argument, sessionId, sessionPath, leafId })
    branchCurrent()
    return result
  }
  if (rewind) guard()
  else selected()
  return {
    noActiveWriter: !backend || !active(),
    forkPoints: async (): Promise<NativeP4SessionForkPoints> => {
      if (backend) return JSON.parse(await inspect('fork-points'))
      const manager = await bridge.openCurrentSessionManager(sessionPath, branchCurrent)
      branchCurrent()
      if (!matchesListedSession(manager, manager.getCwd(), { cwd, sessionId })) throw new Error('Native session source identity changed')
      return sessionForkPoints(manager.getBranch(), manager.getLeafId())
    },
    assertRewindIdle: () => idle(),
    prepareRevert: async (entryId: string, expectedLeafId: string, assertCurrent: () => void) => {
      const state = await read()
      idle(); assertCurrent()
      if (state.isStreaming || state.isCompacting || state.pendingMessageCount > 0) throw new Error('Native rewind source pending')
      const entry = JSON.parse(await inspect('rewind-entry', entryId, expectedLeafId))
      idle(); assertCurrent()
      return readNativeMessageRevert({ cwd, sessionPath, sessionId, entryId, expectedLeafId }, entry)
    },
    commitRevert: async (entryId: string, expectedLeafId: string, proof: NativeMessageRevertProof, assertCurrent: () => void) => {
      if (mutationUsed || proof.cwd !== cwd) throw new Error('Native rewind lease unavailable')
      mutationUsed = true
      idle(); assertCurrent()
      return bridge.revertMessage({ sessionPath, sessionId, entryId, expectedLeafId }, ownerId,
        { proof, assertCurrent, backend: backend!, client: client! })
    },
    mutate: async (operation: 'copy' | 'fork' | 'revert' | 'delete' | 'migrate', args: { entryId?: string; expectedLeafId?: string | null; destinationCwd?: string },
      hooks: NativeP4SessionCoreHooks): Promise<void> => {
      if (operation === 'revert') throw new Error('Native rewind requires a prepared snapshot')
      if (mutationUsed) throw new Error('Native session mutation lease already used')
      mutationUsed = true
      const replacesSource = operation === 'delete' || operation === 'migrate'
      // Delete follows the selected file, including a cold retry after its writer exited.
      const check = operation === 'delete' ? selected : operation === 'migrate' ? guard : branchCurrent
      const guarded = { ...hooks, assertCurrent: () => { check(); hooks.assertCurrent() },
        beforeMutation: () => { check(); hooks.beforeMutation() } }
      if (replacesSource) {
        const state = backend ? await read(check) : undefined
        idle(check); hooks.assertCurrent()
        if (state && (state.isStreaming || state.isCompacting || state.pendingMessageCount > 0)) throw new Error('Native session source pending')
        ownsMutation = true
        if (operation === 'delete') await bridge.deleteSession(sessionPath, guarded)
        else {
          if (!args.destinationCwd) throw new Error('Registered migration destination required')
          await bridge.migrateSessionToProject(args.destinationCwd, guarded)
        }
      } else {
        await bridge.withSessionOperation(async () => {
          // Only the child is written. The private SDK writer checks the
          // selected leaf against the saved branch before publication.
          const sourceLeafId = backend ? await inspect('session-leaf') || null : args.expectedLeafId
          if (args.expectedLeafId !== undefined && args.expectedLeafId !== sourceLeafId) throw new Error('Native source leaf changed')
          guarded.assertCurrent()
          const branch = { ...guarded, sourceLeafId }
          if (operation === 'copy') await bridge.copySession(sessionPath, branch)
          else {
            if (!args.entryId) throw new Error('Actual fork entry required')
            await bridge.forkSession(sessionPath, args.entryId, branch)
          }
        })
      }
    },
    rename: (name: string, hooks: { beforeMutation(): void; committed(): void }): Promise<void> => {
      if (mutationUsed) return Promise.reject(new Error('Native session mutation lease already used'))
      mutationUsed = true
      return bridge.withSessionOperation(async () => {
        if (backend) await read(selected)
        await bridge.renameSession(name, sessionPath, { source: { cwd, sessionId }, assertCurrent: selected,
          beforeMutation: hooks.beforeMutation, committed: hooks.committed })
      })
    }
  }
}
