import { isAbsolute, resolve } from 'node:path'
import type {
  NativeConversationTarget, NativeExistingConversationTarget, NativeSendAccepted
} from '../../../shared/desktop-protocol/native-conversation'
import type { NativeConversationStartLease, NativeConversationSendLease } from '../../../host/native/conversation/conversation'
import { capabilityNeedsApplication } from '../capability-state'
import type { AgentMode, ImageContent, SessionInfo } from '../../../shared/types'
import { selectExistingNativeBackend } from './session-source'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type ConversationPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable' | 'backendPool'
  | 'backendStillOwned' | 'bindBackendSession' | 'captureSessionInfoScope' | 'desiredModes'
  | 'ensureActiveBackend' | 'existingNativeBackend' | 'getActiveBackend' | 'getNativeConversationState'
  | 'getProjectTrust' | 'historyRevision' | 'host' | 'hostServicesClosing' | 'nativeBackendAvailable'
  | 'nativeBackendRunning' | 'nativeDrafts' | 'newSessionKey' | 'pendingRequests' | 'pendingScopeOwned'
  | 'prepareNativeConversation' | 'projectedQueueSnapshot' | 'pushRunningSessionPaths'
  | 'querySessionInfo' | 'queue' | 'readNativeModeFact' | 'requireNativeActiveBackend'
  | 'retryKnownCapabilityApplication' | 'sdkRoot' | 'selectListedSession' | 'send'
  | 'sessionInfoScopeOwned' | 'sessionInfoSnapshots' | 'sessionSelectionGeneration'
  | 'startCapabilityApplication' | 'stopHistoryWriter' | 'stopping' | 'syncBackendSession'
  | 'yoloSessions'
>

/** Allocate one exact draft backend through the tracked startup path. Mode is
 * staged here; the existing Send path applies it before dispatch. */
export async function prepareNativeNewConversation(
  bridge: ConversationPort,
  target: NativeConversationTarget,
  mode: AgentMode,
  assertCurrent: () => void
): Promise<NativeConversationStartLease> {
  const cwd = resolve(target.cwd)
  assertCurrent()
  bridge.assertHistoryAvailable()
  if (target.sessionPath !== null || target.sessionId !== null || cwd !== target.cwd
    || bridge.stopping
    || bridge.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Native draft startup unavailable')

  const generation = ++bridge.sessionSelectionGeneration
  const key = bridge.newSessionKey(cwd)
  bridge.nativeDrafts.set(key, null)
  bridge.desiredModes.set(key, mode)
  bridge.activeKey = key
  bridge.activeCwd = cwd
  bridge.activeSessionPath = undefined
  const assertSelection = () => {
    assertCurrent()
    if (bridge.stopping || bridge.sessionSelectionGeneration !== generation || bridge.activeKey !== key
      || bridge.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Native draft startup retired')
  }
  const discard = async () => {
    const draft = bridge.nativeDrafts.get(key)
    if (!bridge.nativeDrafts.delete(key)) return
    const backend = bridge.backendPool.get(key)
    if (backend && draft && (backend !== draft.backend || backend.client !== draft.client
      || backend.activeRunId || backend.pendingRunIds.length || backend.localFollowUps?.length
      || (bridge.sessionInfoSnapshots?.get(backend)?.info.messageCount ?? 0) > 0)) return
    bridge.desiredModes.delete(key)
    bridge.yoloSessions.delete(key)
    if (bridge.activeKey === key) {
      bridge.activeKey = null
      bridge.activeSessionPath = undefined
      ++bridge.sessionSelectionGeneration
    }
    // If global stop already started it owns this exact process and drains it.
    // On startup failure createBackend owns the stop attempt and quarantine.
    if (backend && !bridge.stopping) {
      if (backend.historyStopFailed) throw Object.assign(new Error('Draft writer exit unverified'), { closeUnknown: true })
      backend.historyMutation = true
      await bridge.stopHistoryWriter(backend)
      bridge.pushRunningSessionPaths()
    }
  }
  try {
    const info = await bridge.prepareNativeConversation(target, assertSelection)
    assertSelection()
    const backend = bridge.getActiveBackend()
    if (!backend) throw new Error('Native draft backend unavailable')
    const draft = { backend, client: backend.client, backendId: info.liveState!.backendId,
      target: Object.freeze({ ...target, sessionPath: info.sessionFile!, sessionId: info.sessionId }) }
    bridge.nativeDrafts.set(key, draft)
    if (capabilityNeedsApplication(backend)) throw new Error('Native draft capability receipt unavailable')
    // Join the same idle operation before resolving media. A newer committed
    // generation may already be waiting when the previous one settles.
    const waitForCapabilities = async (guard: () => void) => {
      guard()
      if (backend.capability?.state === 'failed') bridge.retryKnownCapabilityApplication(backend)
      while (backend.capability?.applyPromise || capabilityNeedsApplication(backend)) {
        const applying = backend.capability?.applyPromise ?? bridge.startCapabilityApplication(backend)
        if (!applying) throw new Error('Native draft capability receipt unavailable')
        await applying
        guard()
      }
    }
    return { info, discard, currentTarget: () => draft.target, waitForCapabilities }
  } catch (error) {
    await discard()
    throw error
  }
}

/** Observe an already bound session; dispatch stays on the original send/queue paths. */
export async function captureNativeConversationSend(
  bridge: ConversationPort,
  target: NativeExistingConversationTarget,
  assertCurrent: () => void
): Promise<NativeConversationSendLease> {
  assertCurrent()
  const backend = bridge.getActiveBackend()
  const backendId = backend?.liveState?.backendId
  if (!backend || !backendId) throw new Error('Native conversation backend unavailable')
  const client = backend.client
  const scope = bridge.captureSessionInfoScope(backend)
  const selection = bridge.sessionSelectionGeneration
  const revision = bridge.historyRevision
  const sdkRoot = bridge.sdkRoot
  const assertCaptured = () => {
    assertCurrent()
    bridge.assertHistoryAvailable()
    if (bridge.requireNativeActiveBackend(target, backendId) !== backend
      || !bridge.sessionInfoScopeOwned(backend, scope) || backend.client !== client
      || bridge.sessionSelectionGeneration !== selection || bridge.historyRevision !== revision
      || bridge.activeCwd !== target.cwd || bridge.sdkRoot !== sdkRoot) {
      throw new Error('Native conversation send retired')
    }
  }
  assertCaptured()
  const cached = bridge.sessionInfoSnapshots?.get(backend)
  const info = cached && bridge.sessionInfoScopeOwned(backend, cached) ? cached.info : await bridge.querySessionInfo(backend)
  assertCaptured()
  const mode = backend.modePrimed
  if (!info || info.sessionFile !== target.sessionPath || info.sessionId !== target.sessionId
    || (mode !== 'build' && mode !== 'plan')) throw new Error('Native conversation send identity unverified')
  return {
    info, mode, tracksSendInvocation: true,
    dispatch: (kind, message, images, accepted, onInvoked) => {
      assertCaptured()
      return kind === 'send' ? bridge.send(message, images, assertCaptured, accepted, onInvoked)
        : bridge.queue(message, images, assertCaptured, accepted, onInvoked)
    }
  }
}

/** First Send must never replace its prepared backend or enqueue a capability reload. */
export function dispatchNativePrepared(bridge: ConversationPort, target: NativeConversationTarget, backendId: string, kind: 'send' | 'queue',
  message: string, images?: ImageContent[], onAccepted?: NativeSendAccepted, onInvoked?: () => void): Promise<void> {
  const backend = bridge.requireNativeActiveBackend(target, backendId)
  const client = backend.client
  const assertPrepared = () => {
    if (bridge.requireNativeActiveBackend(target, backendId) !== backend || backend.client !== client) {
      throw new Error('Native draft backend changed')
    }
  }
  const accepted: NativeSendAccepted = diverted => { bridge.nativeDrafts.delete(backend.key); onAccepted?.(diverted) }
  const invoked = () => { bridge.nativeDrafts.delete(backend.key); onInvoked?.() }
  return kind === 'send' ? bridge.send(message, images, assertPrepared, accepted, invoked)
    : bridge.queue(message, images, assertPrepared, accepted, invoked)
}

export function requireNativeActiveBackend(
  bridge: ConversationPort,
  target: Pick<NativeConversationTarget, 'cwd' | 'sessionPath' | 'sessionId'>, backendId: string
): BackendRecord {
  const backend = bridge.getActiveBackend()
  const draft = backend && bridge.nativeDrafts?.get(backend.key)
  // The caller's owned backend ID is bound to the session by its live RPC
  // receipt. The mutable display snapshot is not a second admission gate.
  if (!backend || !bridge.nativeBackendAvailable(backend) || backend.liveState?.backendId !== backendId
    || bridge.activeSessionPath !== target.sessionPath || backend.sessionPath !== target.sessionPath || backend.cwd !== target.cwd
    || bridge.getProjectTrust(backend.cwd).decision !== 'trusted'
    || (draft && (draft.backend !== backend || draft.client !== backend.client || draft.backendId !== backendId
      || draft.target.sessionId !== target.sessionId || capabilityNeedsApplication(backend)))) {
    throw new Error('Native prepared backend unavailable')
  }
  return backend
}

/** Composition-only native Send/Resume. Metadata/selection stay read-only. */
export async function prepareNativeConversation(
  bridge: ConversationPort,
  target: { cwd: string; sessionPath: string | null; sessionId: string | null },
  assertCurrent: () => void,
  { resume = false, expectedBackendId }: { resume?: boolean; expectedBackendId?: string } = {}
): Promise<SessionInfo> {
  const cwd = target.cwd
  const targetPath = target.sessionPath ?? undefined
  const revision = bridge.historyRevision
  const assertTrusted = () => {
    if (bridge.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Native conversation project is untrusted')
  }
  const assertAdmission = () => {
    assertCurrent()
    bridge.assertHistoryAvailable()
    if (bridge.stopping || bridge.historyRevision !== revision) {
      throw new Error('Native conversation selection changed')
    }
  }
  assertAdmission()
  assertTrusted()
  let selection = bridge.sessionSelectionGeneration
  if (resume) {
    if (!targetPath || !target.sessionId) throw new Error('Native conversation requires an existing session')
    const switched = await bridge.selectListedSession(targetPath, { cwd, sessionId: target.sessionId, guard: assertAdmission, assertTrusted })
    if (!switched) throw new Error('Native conversation selection changed')
    selection = switched.generation
  }
  const key = bridge.activeKey
  const initialPath = bridge.activeSessionPath
  const initialBackend = bridge.getActiveBackend()
  const initialClient = initialBackend?.client
  const assertSelection = () => {
    assertAdmission()
    if (!key || bridge.activeKey !== key || bridge.activeCwd !== cwd
      || bridge.sessionSelectionGeneration !== selection
      || (targetPath !== undefined && bridge.activeSessionPath !== targetPath)
      || (initialPath !== undefined && bridge.activeSessionPath !== initialPath)
      || (initialBackend && (bridge.getActiveBackend() !== initialBackend || initialBackend.client !== initialClient))) {
      throw new Error('Native conversation selection changed')
    }
  }
  assertSelection()
  const backend = expectedBackendId === undefined ? await bridge.ensureActiveBackend(assertSelection, resume)
    : bridge.requireNativeActiveBackend(target, expectedBackendId)
  const client = backend.client
  const assertBackend = () => {
    assertSelection()
    if (backend.key !== key || bridge.getActiveBackend() !== backend || backend.client !== client
      || backend.cwd !== cwd || !bridge.backendStillOwned(backend) || backend.phase !== 'running'
      || backend.historyStop?.client === client || backend.capability?.applyPromise
      || (targetPath !== undefined && backend.sessionPath !== targetPath)) {
      throw new Error('Native conversation backend changed')
    }
  }
  assertBackend()
  // Saved Resume already has an exact path. Use the one authoritative STATE
  // below for both its identity and the original lifecycle binding. Draft
  // allocation still synchronizes first so STATE projects its allocated path.
  if (!resume) {
    await bridge.syncBackendSession(backend)
    assertBackend()
  }
  const sessionPath = backend.sessionPath
  if (!sessionPath || bridge.activeSessionPath !== sessionPath) throw new Error('Native conversation session is unavailable')
  const info = await bridge.getNativeConversationState()
  assertBackend()
  assertTrusted()
  if (!info?.sessionId || info.sessionFile !== sessionPath || backend.sessionPath !== sessionPath
    || bridge.activeSessionPath !== sessionPath || !info.liveState?.backendId
    || info.liveState.cwd !== cwd || info.liveState.sessionPath !== sessionPath
    || (target.sessionId !== null && info.sessionId !== target.sessionId)) {
    throw new Error('Native conversation identity is unverified')
  }
  if (resume && !backend.historyMutation) {
    bridge.bindBackendSession(backend, sessionPath, info)
    assertBackend()
    // Binding can restore genuine unsent runs. Include that local queue view.
    info.queuedMessages = bridge.projectedQueueSnapshot(backend)
  }
  const mode = bridge.readNativeModeFact(backend, info)
  if (info.nativeControls) info.nativeControls.mode = mode ?? null
  return info
}

export function nativeBackendRunning(bridge: ConversationPort, backend: BackendRecord): boolean {
  return bridge.backendStillOwned(backend) && backend.phase === 'running' && !!backend.liveState?.backendId
    && backend.historyStop?.client !== backend.client && !bridge.hostServicesClosing
}

export function nativeBackendAvailable(bridge: ConversationPort, backend: BackendRecord): boolean {
  return bridge.nativeBackendRunning(backend) && !backend.capability?.applyPromise
}

export function existingNativeBackend(
  bridge: ConversationPort,
  target: { cwd: string; sessionPath: string | null; sessionId: string | null } | null,
  available: (backend: BackendRecord) => boolean = backend => bridge.nativeBackendAvailable(backend)
): BackendRecord | null {
  return selectExistingNativeBackend(target, () => bridge.backendPool.values(), available)
}

/** Resolve one explicit pending click against the original private request.
 * The peer supplies correlation only; the existing owned RPC supplies the ID. */
export async function nativePendingTarget(
  bridge: ConversationPort,
  input: { kind: 'permission' | 'question'; requestId: string; cwd: string; sessionPath: string },
  assertCurrent: () => void,
  verifyOwner: () => Promise<void>
) {
  const { kind, requestId, cwd, sessionPath } = input
  const reject = () => { throw new Error('Pending session identity unavailable') }
  if (!isAbsolute(cwd) || resolve(cwd) !== cwd || !isAbsolute(sessionPath) || resolve(sessionPath) !== sessionPath) return reject()
  const getPending = () => kind === 'permission' ? bridge.pendingRequests.getToolPermission(requestId)
    : bridge.pendingRequests.getExtensionUi(requestId)
  const pending = getPending()
  const captured = pending?.scope
  const backend = captured?.backend
  if (!pending || !backend || !captured) return reject()
  const scope = bridge.captureSessionInfoScope(backend)
  const liveId = backend.liveState?.backendId
  const current = () => {
    assertCurrent()
    const expiry = pending.request.timeoutAt
    if (bridge.host?.nativeScopedEvents !== true || bridge.hostServicesClosing || !liveId
      || getPending() !== pending || pending.scope !== captured || pending.backendKey !== backend.key
      || (expiry !== null && !(expiry > Date.now()))
      || (kind === 'question' && (('source' in pending.request && pending.request.source === 'provider-auth')
        || ('scope' in pending.request && pending.request.scope === 'global')
        || ('secret' in pending.request && pending.request.secret === true)
        || pending.request.cwd !== cwd || pending.request.sessionPath !== sessionPath))
      || !bridge.pendingScopeOwned(captured, backend) || !bridge.nativeBackendAvailable(backend)
      || !bridge.sessionInfoScopeOwned(backend, scope) || backend.liveState?.backendId !== liveId
      || backend.cwd !== cwd || backend.sessionPath !== sessionPath) reject()
  }
  current()
  const state = await captured.client.getState()
  await verifyOwner()
  current()
  const sessionId = state.sessionId
  if (state.sessionFile !== sessionPath || typeof sessionId !== 'string' || !sessionId
    || bridge.existingNativeBackend({ cwd, sessionPath, sessionId }) !== backend) return reject()
  return { cwd, sessionPath, sessionId }
}
