import { resolve } from 'node:path'
import type { NativeSendAccepted } from '../../../shared/desktop-protocol/native-conversation'
import { capabilityBackendIdle, capabilityCommandFrom, capabilityNeedsApplication } from '../capability-state'
import type { ImageContent } from '../../../shared/types'
import type { RunOperation } from '../../../shared/operations'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type SendPort = Pick<BridgeRuntime,
  | 'activeKey' | 'applyDesiredMode' | 'assertDispatchLease' | 'assertHistoryAvailable'
  | 'assertSessionLoadAllowed' | 'backendKeysBySessionPath' | 'backendPool' | 'backendQueue'
  | 'backendStillOwned' | 'capabilityControl' | 'capabilityHasPendingInteraction' | 'client' | 'createRun'
  | 'desiredModes' | 'dispatchLifecycle' | 'dispatchNextLocalFollowUp' | 'dispatchPrompt'
  | 'dispatchSteering' | 'ensureActiveBackend' | 'existingNativeBackend' | 'getActiveBackend'
  | 'hostServicesClosing' | 'interruptOwnedTurn' | 'pushQueueSnapshot' | 'pushRunningSessionPaths'
  | 'pushSessionInfo' | 'readCapabilityCommands' | 'recoverPromptFailure' | 'refreshSidebarSessions'
  | 'releaseSettledBackend' | 'reserveDispatch' | 'resetRunCheckpoint' | 'retryKnownCapabilityApplication'
  | 'runStore' | 'scheduleCapabilityApplications' | 'sessionInfoSnapshots' | 'startBackend' | 'stopping'
  | 'syncBackendSession' | 'win'
>

/** Prompt when idle, steer when mid-run. Starts only this session's backend. */
export async function send(bridge: SendPort, message: string, images: ImageContent[] = [], assertPrepared?: () => void,
  onAccepted?: NativeSendAccepted, onInvoked?: () => void): Promise<void> {
  assertPrepared?.()
  const backend = assertPrepared ? bridge.getActiveBackend() : await bridge.ensureActiveBackend()
  assertPrepared?.()
  if (!backend) throw new Error('Native prepared backend unavailable')
  if (capabilityNeedsApplication(backend)) {
    enqueueCapturedBackend(bridge, backend, null, message, images, onAccepted)
    bridge.retryKnownCapabilityApplication(backend)
    return
  }
  if (backend.compacting) {
    // Capture before compaction_end can invalidate an asynchronous state read.
    bridge.assertHistoryAvailable()
    enqueueCapturedBackend(bridge, backend, null, message, images, onAccepted)
    return
  }
  const lease = bridge.reserveDispatch(backend)
  const state = await backend.client.getState().catch(() => null)
  assertPrepared?.()
  bridge.assertDispatchLease(lease)
  bridge.assertHistoryAvailable()
  if (capabilityNeedsApplication(backend)) {
    enqueueCapturedBackend(bridge, backend, state, message, images, onAccepted)
    bridge.retryKnownCapabilityApplication(backend)
    return
  }
  if (state?.isStreaming && !state.isCompacting && !backend.compacting) {
    // Enter uses Pi's steering path, but it is an immediate insertion rather
    // than a user follow-up. Keep it out of the visible queue card.
    const marker = bridge.backendQueue(backend).mark(message)
    bridge.pushQueueSnapshot(backend)
    const client = backend.client
    const activeRunId = backend.activeRunId
    try {
      await bridge.dispatchSteering(backend, message, images, marker, undefined, onAccepted, onInvoked)
    } catch (error) {
      // A missing steering receipt does not prove it was never inserted.
      // Keep it hidden as a direct input; do not expose it as a queued retry.
      if (lease.ownsReservation() && backend.client === client && backend.activeRunId === activeRunId) {
        bridge.interruptOwnedTurn(backend, activeRunId)
      }
      throw error
    }
  } else if (
    state?.isCompacting
    || backend.busy
    || backend.compacting
    || backend.localQueueDispatching
    || backend.localQueueDispatchPromise
    || backend.promptDispatch
    || backend.controlDispatchPromises?.size
    || backend.runCompletionPromise
  ) {
    // Protect the dispatch/compaction transition instead of racing a prompt
    // or trying to steer during compaction. Existing local follow-ups do not
    // force Enter into this branch; an idle backend sends Enter immediately.
    enqueueCapturedBackend(bridge, backend, state, message, images, onAccepted)
  } else {
    // Reserve the backend before checkpoint/mode preparation. Both calls are
    // asynchronous, and RpcClient.prompt itself returns before agent_start.
    backend.busy = true
    let run: RunOperation | undefined
    try {
      bridge.resetRunCheckpoint(backend)
      await bridge.applyDesiredMode(backend, lease)
      bridge.assertDispatchLease(lease)
      assertPrepared?.()
      run = bridge.createRun(backend, state, message, images, 'prompt', 'dispatching')
      await bridge.dispatchPrompt(backend, run.id, message, images, lease, onInvoked, assertPrepared, onAccepted)
    } catch (error) {
      bridge.recoverPromptFailure(backend, lease, run, error)
      throw error
    }
  }
  await bridge.syncBackendSession(backend)
  if (bridge.activeKey === backend.key) {
    await Promise.all([bridge.pushSessionInfo(), bridge.refreshSidebarSessions()])
  }
}

function enqueueCapturedBackend(bridge: SendPort, backend: BackendRecord, state: Awaited<ReturnType<BackendRecord['client']['getState']>> | null,
  message: string, images: ImageContent[], onAccepted?: NativeSendAccepted): RunOperation {
  if (!bridge.backendStillOwned(backend)) throw new Error('Agent 会话已关闭')
  const idle = capabilityNeedsApplication(backend) && capabilityBackendIdle(backend)
    && !backend.localFollowUps?.length && !backend.pendingRunIds.length
  const run = bridge.createRun(backend, state, message, images, 'follow-up', 'queued')
  backend.localFollowUps ??= []
  backend.localFollowUps.push({ runId: run.id, text: message, images })
  if (idle) backend.capability!.idleInputRunId = run.id
  onAccepted?.('queued')
  bridge.pushQueueSnapshot(backend)
  bridge.dispatchNextLocalFollowUp(backend)
  return run
}

function hasFollowUpWork(backend: BackendRecord): boolean {
  return Boolean(capabilityNeedsApplication(backend) || backend.busy || backend.compacting || backend.localQueueDispatching
    || backend.localQueueDispatchPromise || backend.promptDispatch || backend.runCompletionPromise
    || backend.steeringDispatchPromises?.size || backend.controlDispatchPromises?.size || backend.localFollowUps?.length)
}

/** Tab appends immediately during a reply; idle Tab starts one new reply. */
export async function queue(bridge: SendPort, message: string, images: ImageContent[] = [], assertPrepared?: () => void,
  onAccepted?: NativeSendAccepted, onInvoked?: () => void): Promise<void> {
  assertPrepared?.()
  const backend = assertPrepared ? bridge.getActiveBackend() : await bridge.ensureActiveBackend()
  assertPrepared?.()
  if (!backend) throw new Error('Native prepared backend unavailable')
  bridge.assertHistoryAvailable()
  if (capabilityNeedsApplication(backend)) {
    enqueueCapturedBackend(bridge, backend, null, message, images, onAccepted)
    bridge.retryKnownCapabilityApplication(backend)
    return
  }
  if (hasFollowUpWork(backend)) {
    // Pure enqueue does not need an SDK state receipt or a dispatch lease.
    // A normal start/settle during an RPC read must not reject a Tab draft,
    // and an occupied RPC must not delay taking its text and image payload.
    enqueueCapturedBackend(bridge, backend, null, message, images, onAccepted)
    return
  }
  const client = backend.client
  const state = await client.getState().catch(() => null)
  assertPrepared?.()
  if (!bridge.backendStillOwned(backend) || backend.client !== client) throw new Error('Agent 会话已关闭')
  bridge.assertHistoryAvailable()
  if (state?.isStreaming || state?.isCompacting || hasFollowUpWork(backend)) {
    enqueueCapturedBackend(bridge, backend, state, message, images, onAccepted)
    return
  }
  // Only actual idle execution reserves a fresh lease, after the state read.
  // Subsequent execution still rejects lifecycle changes; pure queueing does
  // not borrow that stricter execution-generation authority.
  const lease = bridge.reserveDispatch(backend)
  backend.busy = true
  let run: RunOperation | undefined
  try {
    bridge.resetRunCheckpoint(backend)
    await bridge.applyDesiredMode(backend, lease)
    bridge.assertDispatchLease(lease)
    assertPrepared?.()
    run = bridge.createRun(backend, state, message, images, 'follow-up', 'dispatching')
    await bridge.dispatchPrompt(backend, run.id, message, images, lease, onInvoked, assertPrepared, onAccepted)
  } catch (error) {
    bridge.recoverPromptFailure(backend, lease, run, error)
    throw error
  }
  await bridge.syncBackendSession(backend)
}

export async function startVerificationRepair(
  bridge: SendPort,
  sessionPath: string | undefined,
  cwd: string,
  message: string,
  signal?: AbortSignal,
  assertCurrent?: () => void,
  register?: (run: RunOperation) => void,
  sourceRunId?: string
): Promise<RunOperation | null> {
  const assertNotCancelled = () => {
    if (signal?.aborted) {
      const error = new Error('验证修复已取消')
      error.name = 'AbortError'
      throw error
    }
    assertCurrent?.()
  }
  assertNotCancelled()
  bridge.assertHistoryAvailable()
  if (!sessionPath) return null
  const target = resolve(sessionPath)
  const root = resolve(cwd)
  bridge.assertSessionLoadAllowed(target)
  const key = bridge.backendKeysBySessionPath.get(target) ?? target
  let backend = bridge.backendPool.get(key)
  let assertSource: (() => void) | undefined
  if (sourceRunId !== undefined) {
    const source = backend
    if (!source || source.cwd !== root || source.sessionPath !== target || !bridge.backendStillOwned(source)
      || source.activeRunId || source.queueSettledRunId !== sourceRunId) return null
    const client = source.client
    const generation = source.queueSettledGeneration
    if (generation === undefined || bridge.dispatchLifecycle(source).generation !== generation) return null
    assertSource = () => {
      if (!bridge.backendStillOwned(source) || source.client !== client || source.cwd !== root || source.sessionPath !== target
        || source.queueSettledRunId !== sourceRunId || source.queueSettledGeneration !== generation
        || bridge.dispatchLifecycle(source).generation !== generation) throw new Error('验证修复所属轮次已改变')
    }
    const completion = source.runCompletionPromise
    const prompt = source.promptDispatch
    if (prompt && prompt.runId !== sourceRunId) return null
    // The completion listener only awaits verification admission. The owned
    // verification execution can join this barrier before dispatching repair.
    // FIFO and capability application retain their normal idle checks.
    if (completion || prompt) {
      await Promise.allSettled([completion, prompt?.promise, source.localQueueDispatchPromise])
    }
    assertNotCancelled()
    assertSource()
  }
  if (!backend) {
    const pending = bridge.backendPool.getStart(key)
    assertNotCancelled()
    backend = await (pending ?? bridge.startBackend(key, root, target))
  } else {
    await backend.startPromise
  }
  assertNotCancelled()
  assertSource?.()
  bridge.assertHistoryAvailable()
  if (backend.cwd !== root || backend.sessionPath !== target || !bridge.backendStillOwned(backend)
    || !capabilityBackendIdle(backend) || backend.pendingRunIds.length || backend.localFollowUps?.length
    || bridge.capabilityHasPendingInteraction(backend)) return null
  const client = backend.client
  const lease = bridge.reserveDispatch(backend)
  const assertOwner = () => {
    assertNotCancelled()
    assertSource?.()
    bridge.assertHistoryAvailable()
    bridge.assertSessionLoadAllowed(target)
    bridge.assertDispatchLease(lease)
    if (backend.client !== client || backend.cwd !== root || backend.sessionPath !== target
    ) throw new Error('验证修复所属后端已改变')
  }
  const state = await client.getState()
  assertOwner()
  if (!capabilityBackendIdle(backend) || backend.pendingRunIds.length || backend.localFollowUps?.length
    || bridge.capabilityHasPendingInteraction(backend) || state.sessionFile !== target
    || state.isStreaming !== false || state.isCompacting !== false || state.pendingMessageCount !== 0) return null
  // Reserve through preparation and the actual prompt Promise. Cancellation
  // stops admission; it never releases an invoked RPC's receipt early.
  backend.busy = true
  let run: RunOperation | undefined
  try {
    assertOwner()
    bridge.resetRunCheckpoint(backend)
    assertOwner()
    await bridge.applyDesiredMode(backend, lease, signal, assertOwner, async () => assertOwner())
    assertOwner()
    run = bridge.createRun(backend, state, message, [], 'verification-repair', 'dispatching')
    const repair = run
    await bridge.dispatchPrompt(backend, repair.id, message, [], lease, undefined, () => {
      assertOwner()
      register?.(repair)
    })
    // Preserve the real repair identity for VerificationService even when
    // cancellation arrived after invocation; its signal prevents re-verification.
    if (signal?.aborted) return bridge.runStore.get(run.id) ?? run
    if (!lease.ownsReservation() || backend.client !== client || backend.cwd !== root || backend.sessionPath !== target) {
      throw new Error('验证修复所属后端已改变')
    }
    await bridge.syncBackendSession(backend)
    if (signal?.aborted) return bridge.runStore.get(run.id) ?? run
    if (!lease.ownsReservation() || backend.client !== client || backend.cwd !== root || backend.sessionPath !== target) {
      throw new Error('验证修复所属后端已改变')
    }
    return bridge.runStore.get(run.id) ?? run
  } catch (error) {
    bridge.recoverPromptFailure(backend, lease, run, error)
    throw error
  }
}

export async function applyDesiredMode(
  bridge: SendPort,
  backend: BackendRecord, lease = bridge.reserveDispatch(backend), signal?: AbortSignal,
  beforeInvoke?: (ownControl?: Promise<unknown>) => void, recheckState?: () => Promise<void>
): Promise<void> {
  signal?.throwIfAborted()
  bridge.assertDispatchLease(lease)
  const desired = bridge.desiredModes.get(backend.key) ?? 'build'
  if (backend.modePrimed === desired) return
  if (backend.capability) {
    const commands = await bridge.readCapabilityCommands(backend)
    signal?.throwIfAborted()
    bridge.assertDispatchLease(lease)
    if (!backend.capability.planCommandPath || !capabilityCommandFrom(commands, 'plan', backend.capability.planCommandPath)) throw new Error('Oneiron 计划模式命令来源未确认，未发送命令')
    if (recheckState) await recheckState()
  }
  await bridge.capabilityControl(backend, () => backend.client.prompt(desired === 'plan' ? '/plan start' : '/plan exit'), signal, beforeInvoke)
  bridge.assertDispatchLease(lease)
  backend.modePrimed = desired
}

/** Release only an owned positive SDK settle, never an idle state/control response alone. */
export function releaseSettledBackend(bridge: SendPort, backend: BackendRecord, client: BackendRecord['client'],
  generation: number, runId: string | undefined): void {
  if (!runId || !bridge.backendStillOwned(backend) || backend.client !== client
    || backend.queueSettledRunId !== runId || backend.queueSettledGeneration !== generation
    || bridge.dispatchLifecycle(backend).generation !== generation || backend.activeRunId
    || backend.compacting || backend.promptDispatch || backend.controlDispatchPromises?.size
    || backend.steeringDispatchPromises?.size || backend.runCompletionPromise
    || backend.checkpointCreatePromise || backend.checkpointRefreshPromise) return
  backend.busy = false
  bridge.pushRunningSessionPaths()
  bridge.dispatchNextLocalFollowUp(backend)
}

export async function abort(bridge: SendPort): Promise<void> {

  const client = bridge.client
  const backend = bridge.getActiveBackend()
  if (!client || !backend) return
  await abortBackend(bridge, backend, client)
}

/** Explicit native control never selects, opens or replaces a runtime. */
export async function abortNativeConversation(
  bridge: SendPort,
  target: { cwd: string; sessionPath: string | null; sessionId: string | null }, expectedBackendId?: string
): Promise<void> {
  const backend = bridge.existingNativeBackend(target, candidate => bridge.backendPool.get(candidate.key) === candidate
    && candidate.phase === 'running' && candidate.historyStop?.client !== candidate.client)
  if (!backend || (expectedBackendId !== undefined && backend.liveState?.backendId !== expectedBackendId)) {
    throw new Error('Native conversation backend changed')
  }
  const client = backend.client
  const cached = bridge.sessionInfoSnapshots?.get(backend)
  if (cached?.client === client && cached.sessionPath === backend.sessionPath && cached.info.sessionId !== target.sessionId) {
    throw new Error('Native conversation identity changed')
  }
  if (bridge.hostServicesClosing || bridge.stopping || bridge.backendPool.get(backend.key) !== backend
    || !bridge.win || bridge.win.isDestroyed?.() || bridge.win.webContents.isDestroyed?.()) {
    throw new Error('Native conversation backend is retired')
  }
  await abortBackend(bridge, backend, client)
}

async function abortBackend(bridge: SendPort, backend: BackendRecord, client: BackendRecord['client']): Promise<void> {
  const lifecycle = bridge.dispatchLifecycle(backend)
  const generation = lifecycle.generation
  const token = lifecycle.token
  const runId = backend.activeRunId ?? backend.queueSettledRunId
  let accept!: () => void
  let reject!: (error: unknown) => void
  const receipt = new Promise<void>((resolve, fail) => { accept = resolve; reject = fail })
  const pending = backend.controlDispatchPromises ??= new Set()
  // Register before invoking: abort may synchronously emit agent_settled.
  pending.add(receipt)
  backend.busy = true
  try {
    try { void client.abort().then(accept, reject) } catch (error) { reject(error) }
    await receipt
  } finally {
    pending.delete(receipt)
    bridge.scheduleCapabilityApplications()
    const settledGeneration = backend.queueSettledGeneration
    if (lifecycle.token === token && settledGeneration !== undefined
      && (settledGeneration === generation || settledGeneration === generation + 1)) {
      bridge.releaseSettledBackend(backend, client, settledGeneration, runId)
    }
  }
}
