import { isAbsolute, resolve } from 'node:path'
import { isRetiredSlashCommand, parseDesktopSlashCommand, RETIRED_SLASH_COMMAND_NOTICE } from '../../../shared/slash-commands'
import { parseNativeP4Slash, type NativeP4CommandResult } from '../../../shared/desktop-protocol/native-p4-commands'
import { QueuedMessageTargetError, type ImageContent, type SessionInfo } from '../../../shared/types'
import {
  parseNativeConversationParams, sameTarget as same,
  type NativeConversationMethod, type NativeConversationTarget, type NativeConversationResponse, type NativeSendAccepted,
  type NativeConversationErrorCode, type NativeConversationParameters, type NativeExistingConversationTarget
} from '../../../shared/desktop-protocol/native-conversation'
import type { NativeInputIds } from '../media/text-references'
import { SdkHostPatchError } from '../../sdk-host-patch-error'
import { type NativeCommandDiagnostics, type NativeConversationDiagnostic } from '../../../shared/desktop-protocol/native-command-diagnostics'

export interface NativeConversationSendLease {
  /** A scoped observation of the already selected backend, with no startup. */
  info: SessionInfo
  mode: 'build' | 'plan'
  /** Reuse AgentBridge.send/queue under the captured backend/client identity. */
  dispatch(kind: 'send' | 'queue', message: string, images: ImageContent[], accepted: NativeSendAccepted, onInvoked?: () => void): Promise<void>
  /** Private composition capability; legacy ports retain conservative unknown delivery. */
  tracksSendInvocation?: boolean
}

export interface NativeConversationStartLease {
  info: SessionInfo
  discard(): Promise<void>
  /** An idle capability refresh may reallocate an unwritten SDK session. */
  currentTarget?(): NativeExistingConversationTarget
  waitForCapabilities?(guard: () => void): Promise<void>
}

export interface NativeConversationDependencies {
  /** Must invoke the existing IPC/AgentBridge handlers on this connection's owner.
   * Forward onAccepted and onInvoked to Bridge send/queue. Invocation records
   * the original RPC call, independently of provider-request completion.
   * Other callers must not mutate the active backend outside this service's lane. */
  invoke(method: string, params: unknown, onAccepted?: NativeSendAccepted, onInvoked?: () => void): Promise<unknown>
  /** The actual Bridge prompt/steer call reports invocation; local queue acceptance also owns input. */
  tracksSendInvocation?: boolean
  assertCurrent(): void
  /** Publish host bookkeeping with the accepted logical intent before another request can change it. */
  selectionAccepted?(intent: NativeConversationTarget, logicalSelectionChanged: boolean, viewEpoch: number | undefined): void
  executeCommand?(target: NativeConversationTarget, rawSlash: string, guard: () => void, clipboard?: NativeConversationParameters['conversation.send']['clipboard']): Promise<NativeP4CommandResult | null>
  /** Composition-only explicit Send preparation. Reuses Bridge's existing backend
   * startup/state synchronization; never expose as a general G1 method. */
  prepare(target: NativeConversationTarget, assertCurrent: () => void, expectedBackendId?: string): Promise<SessionInfo>
  /** Established-session input uses the original Bridge send routing, including
   * steering/compaction/transition queues, without startup or mode setters. */
  captureSend?(target: NativeExistingConversationTarget, assertCurrent: () => void): Promise<NativeConversationSendLease>
  /** Prepare a fresh, unused backend without applying prompt-based mode control. */
  prepareNew?(target: NativeConversationTarget, mode: 'build' | 'plan', assertCurrent: () => void): Promise<NativeConversationStartLease>
  /** Explicit existing-session activation, including the original startup Promise. */
  prepareResume?(target: NativeExistingConversationTarget, assertCurrent: () => void): Promise<SessionInfo>
  /** Source check for legacy Send ports without the combined switch/prepare path. */
  validateTarget?(target: NativeConversationTarget, assertCurrent: () => void): Promise<void>
  resolveAttachments?(ids: string[], logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, checkOnly: boolean): ImageContent[]
  resolveReferences?(ids: string[], logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, message: string, checkOnly: boolean): string
  rebindReferences?(logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, ids: readonly string[]): void
  consumeReferences?(ids: string[]): void
  preparedTarget?(logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, ids: NativeInputIds): void
  attachmentsAccepted?(ids: string[], actual: NativeConversationTarget): void
}
type ModelRecovery = {
  readonly target: NativeExistingConversationTarget; backendId: string; staged?: true
  discard?: () => Promise<void>; waitForCapabilities?: NativeConversationStartLease['waitForCapabilities']
}
type Selection = { intent: NativeConversationTarget; bound?: NativeConversationTarget; modelRecovery?: ModelRecovery; generation: number; instanceCheck?: () => void; diagnostics?: NativeConversationDiagnostic[] }
class Rejected extends Error {
  constructor(readonly code: NativeConversationErrorCode) { super(code) }
}
const path = (value: string): string => {
  if (!isAbsolute(value) || value.includes('\0')) throw new Error('Explicit absolute conversation path required')
  return resolve(value)
}
const normalize = (target: NativeConversationTarget): NativeConversationTarget => Object.freeze({
  ...target, cwd: path(target.cwd), sessionPath: target.sessionPath === null ? null : path(target.sessionPath)
})
const idle = (info: SessionInfo): boolean => {
  const queue = info.queuedMessages
  return info.isStreaming === false && info.isCompacting === false && info.pendingMessageCount === 0
    && (!queue || (queue.steering.length === 0 && queue.followUp.length === 0 && queue.nativeFollowUpCount === 0))
}

/** One service per private connection. Selection is pure intent; every SDK mutation
 * is explicit and retains its lane until the original Promise settles.
 * Lexical absolute paths are correlation, not filesystem/sandbox authority. */
export function createNativeConversationService({ invoke, tracksSendInvocation = false, assertCurrent, selectionAccepted, prepare, captureSend, prepareNew, prepareResume, validateTarget, resolveAttachments, resolveReferences, rebindReferences, consumeReferences, preparedTarget, attachmentsAccepted, executeCommand }: NativeConversationDependencies) {
  let selected: Selection | undefined
  const selectionChecks = new WeakMap<Selection, { generation: number; check: () => void }>()
  let revision = 0
  const sending = new Set<Selection>()
  const aborting = new Set<Selection>()
  const dispatching = new Set<Selection>()
  let diagnosticActivity: { selection: Selection; operation: 'send' | 'resume' } | undefined
  const externalMutations = new Map<Selection, Promise<unknown>>()
  const sendWork = new Map<Selection, Promise<NativeConversationResponse>>()
  const sameRuntime = (a: Selection, b: Selection) => {
    if (a === b) return true
    const left = a.bound ?? a.modelRecovery?.target ?? a.intent
    const right = b.bound ?? b.modelRecovery?.target ?? b.intent
    return left.sessionPath !== null && left.cwd === right.cwd && left.sessionPath === right.sessionPath
  }
  const hasWork = (selections: Iterable<Selection>, selection: Selection) =>
    [...selections].some(other => sameRuntime(other, selection))
  const busy = (selection: Selection) => hasWork(sending, selection) || hasWork(aborting, selection)
    || hasWork(externalMutations.keys(), selection)
  const discarded = new Set<Promise<void>>()
  let retired = false
  function replaceSelection(next?: Selection) {
    const old = selected
    selected = next
    if (!old?.modelRecovery?.discard) return
    // Disposal belongs to the previous selection and its actual work.
    const cleanup = Promise.resolve(externalMutations.get(old) ?? sendWork.get(old)).catch(() => undefined).then(async () => {
      const recovery = old.modelRecovery
      if (!recovery?.discard) return // A dispatch already took ownership.
      delete old.modelRecovery
      appliedModes.delete(recovery.backendId)
      yoloApprovedBackends.delete(recovery.backendId)
      await recovery.discard()
    }).catch(error => { console.warn('[oneiron] unused conversation backend cleanup unverified:', error) })
    discarded.add(cleanup)
    void cleanup.then(() => discarded.delete(cleanup))
  }
  // Existing Bridge rejects even a redundant mode.set while streaming. Reuse
  // only this exclusive lane's positively completed application on the same
  // real backend; a requested mode change still goes through Bridge admission.
  const appliedModes = new Map<string, 'build' | 'plan'>()
  // Explicit host approval belongs to the actual backend incarnation only.
  // SDK metadata, session names and paths never seed this set.
  const yoloApprovedBackends = new Set<string>()
  const response = (target: NativeConversationTarget, phase: NativeConversationResponse['phase'],
    errorCode?: NativeConversationErrorCode, info?: SessionInfo): NativeConversationResponse =>
    ({ target, phase, ...(errorCode ? { errorCode } : {}), ...(info ? { info } : {}) })
  const owner = () => {
    if (retired) throw new Rejected('owner-retired')
    try { assertCurrent() } catch { retired = true; throw new Rejected('owner-retired') }
  }
  const current = (selection: Selection, generation: number) => {
    owner()
    if (selected !== selection) throw new Rejected('stale-selection')
    if (selection.generation !== generation) throw new Rejected('cancelled')
  }
  const match = (target: NativeConversationTarget): Selection => {
    owner()
    if (!selected || (!same(selected.intent, target) && !(selected.bound && same(selected.bound, target)))) {
      throw new Rejected('stale-selection')
    }
    return selected
  }
  const recoveryFor = (selection: Selection | undefined, target: NativeConversationTarget): ModelRecovery | undefined => {
    const recovery = selection?.modelRecovery
    if (selection && recovery && (same(selection.intent, target) || same(recovery.target, target))) return recovery
  }
  const call = async (selection: Selection, generation: number, method: string, params: unknown = {}) => {
    current(selection, generation)
    const value = await invoke(method, params)
    current(selection, generation)
    return value
  }
  const trusted = async (selection: Selection, generation: number) => {
    const trust = await call(selection, generation, 'project.trust.get', { cwd: selection.intent.cwd })
    if (!trust || typeof trust !== 'object' || (trust as { decision?: unknown }).decision !== 'trusted') {
      throw new Rejected('project-untrusted')
    }
  }
  const verify = (value: unknown, target: NativeConversationTarget, backendId?: string): SessionInfo => {
    const info = value as SessionInfo | null
    const live = info?.liveState
    if (!info || !live || typeof live.backendId !== 'string' || !live.backendId
      || typeof live.cwd !== 'string' || path(live.cwd) !== target.cwd
      || typeof info.sessionId !== 'string' || !info.sessionId
      || typeof info.sessionFile !== 'string' || !info.sessionFile
      || typeof live.sessionPath !== 'string' || path(live.sessionPath) !== path(info.sessionFile)
      || (target.sessionId !== null && info.sessionId !== target.sessionId)
      || (target.sessionPath !== null && path(info.sessionFile) !== target.sessionPath)
      || (backendId !== undefined && live.backendId !== backendId)) throw new Rejected('scope-unverified')
    return info
  }
  function select(target: NativeConversationTarget, viewEpoch?: number): NativeConversationResponse {
    // Same revision is idempotent only for the identical frozen intent.
    // High-water never decreases, so A -> B -> A cannot revive an old lease.
    if (target.selectionRevision < revision || (target.selectionRevision === revision
      && (!selected || !same(selected.intent, target)))) return response(target, 'not-sent', 'stale-selection')
    const logicalSelectionChanged = target.selectionRevision > revision
    if (logicalSelectionChanged) {
      revision = target.selectionRevision
      replaceSelection({ intent: target, generation: 0 })
    }
    selectionAccepted?.(target, logicalSelectionChanged, viewEpoch)
    // Select acknowledges intent only. The existing selection still owns its backend binding.
    return response(target, 'accepted')
  }
  const failure = (error: unknown): NativeConversationErrorCode => error instanceof Rejected ? error.code
    : error instanceof SdkHostPatchError ? 'sdk-host-patch-required' : 'preparation-failed'

  const recordDiagnostic = (selection: Selection | undefined, operation: NativeConversationDiagnostic['operation'],
    outcome: NativeConversationDiagnostic['outcome'], category: NativeConversationErrorCode) => {
    if (!selection || selected !== selection || retired || ['stale-selection', 'cancelled', 'owner-retired'].includes(category)) return
    const entries = selection.diagnostics ??= []
    entries.unshift({ operation, outcome, category, at: new Date().toISOString() })
  }

  async function start(target: NativeConversationTarget, mode: 'build' | 'plan'): Promise<NativeConversationResponse> {
    try {
      const draft = match(target)
      if (draft.bound || target.sessionPath !== null || target.sessionId !== null) throw new Rejected('scope-unverified')
      const info = await withExternalMutation(target, async guard => {
        await trusted(draft, draft.generation)
        guard()
        const recovery = draft.modelRecovery
        // Replay verifies the existing lease without allocating or changing mode.
        // The mode on Send is authoritative; Start only stages the initial choice.
        if (recovery) {
          // A failed legacy first Send can also expose a model recovery target.
          // It does not own the disposable startup lease required by Start.
          if (!recovery.discard) throw new Rejected('scope-unverified')
          if (recovery.waitForCapabilities) await recovery.waitForCapabilities(guard)
          const observed = verify(await prepare(recovery.target, guard, recovery.backendId), recovery.target, recovery.backendId)
          guard()
          if (observed.messageCount !== 0) throw new Rejected('scope-unverified')
          return observed
        }
        if (!prepareNew) throw new Rejected('preparation-failed')
        const prepared = await prepareNew(target, mode, guard)
        try {
          const verified = verify(prepared.info, target)
          if (verified.messageCount !== 0) throw new Rejected('scope-unverified')
          guard()
          const initial = Object.freeze({ ...target, sessionId: verified.sessionId, sessionPath: path(verified.sessionFile!) })
          draft.modelRecovery = {
            get target() { return prepared.currentTarget?.() ?? initial },
            backendId: verified.liveState!.backendId, staged: true, discard: prepared.discard,
            waitForCapabilities: prepared.waitForCapabilities
          }
          return verified
        } catch (error) {
          await prepared.discard()
          throw error
        }
      })
      return response(target, 'accepted', undefined, info)
    } catch (error) {
      if ((error as { closeUnknown?: boolean } | null)?.closeUnknown === true) {
        return response(target, 'unknown', 'preparation-failed')
      }
      return response(target, 'not-sent', failure(error))
    }
  }

  async function resume(target: NativeExistingConversationTarget): Promise<NativeConversationResponse> {
    let selectionForDiagnostic: Selection | undefined
    let activity: { selection: Selection; operation: 'resume' } | undefined
    try {
      const selection = selectionForDiagnostic = match(target)
      const generation = selection.generation
      if (!prepareResume) throw new Rejected('preparation-failed')
      const originalActivity = activity = { selection, operation: 'resume' }
      const info = await withExternalMutation(target, async guard => {
        diagnosticActivity = originalActivity
        await trusted(selection, generation)
        const prepared = await prepareResume(target, guard)
        guard()
        const info = verify(prepared, target)
        selection.bound = target
        return info
      })
      return response(target, 'accepted', undefined, info)
    } catch (error) {
      const category = failure(error)
      recordDiagnostic(selectionForDiagnostic, 'resume', 'not-sent', category)
      return response(target, 'not-sent', category)
    } finally {
      if (activity && diagnosticActivity === activity) diagnosticActivity = undefined
    }
  }

  async function send(p: NativeConversationParameters['conversation.send']): Promise<NativeConversationResponse> {
    const target = p.target
    let selection: Selection
    try { selection = match(target) } catch (e) { return response(target, 'not-sent', failure(e)) }
    // Intercept the shared complete core directory, including malformed arguments,
    // before trust checks, start, queue or any model-affecting operation.
    const command = parseNativeP4Slash(p.message)
    const commandResponse = (result: NativeP4CommandResult): NativeConversationResponse =>
      ({ ...response(target, 'not-sent', 'native-command'), command: result })
    if (isRetiredSlashCommand(p.message)) return commandResponse({ status: 'unsupported', text: RETIRED_SLASH_COMMAND_NOTICE })
    if (command && p.kind === 'queue') return commandResponse({ status: 'display', text: '原生命令请使用发送执行；草稿保留，未入队。' })
    if (command || (executeCommand && p.message.trim().startsWith('/') && p.kind === 'send')) {
      if (busy(selection)) return response(target, 'not-sent', 'operation-pending')
      sending.add(selection)
      const commandGeneration = selection.generation
      const guard = () => current(selection, commandGeneration)
      try {
        // Capture the existing selection lease before any send-side retirement.
        // Compact alone may invoke a model; its trust gate remains independent.
        if (command?.name === 'compact') await trusted(selection, commandGeneration)
        guard()
        const result = await executeCommand?.(selection.bound ?? target, p.message, guard, p.clipboard)
        guard()
        if (result) return commandResponse(result.navigation
          ? { ...result, navigation: { ...result.navigation, target: { ...target } } }
          : result)
        if (command || parseDesktopSlashCommand(p.message)) return commandResponse({ status: 'unsupported', text: '此原生命令尚未接入；草稿保留。' })
      } catch (error) {
        if (!command) return response(target, 'not-sent', failure(error))
        return commandResponse({ status: 'unavailable', text: error instanceof Rejected && error.code === 'project-untrusted'
          ? '压缩需先明确批准项目信任；草稿保留。' : '命令未完成或结果待确认；草稿保留，请勿自动重试。' })
      } finally { sending.delete(selection) }
    }
    if (!p.message.trim() && !p.attachmentIds?.length && !p.referenceIds?.length) return response(target, 'not-sent', 'empty-message')
    if (busy(selection)) return response(target, 'not-sent', 'operation-pending')
    sending.add(selection)
    const generation = selection.generation
    const activity = diagnosticActivity = { selection, operation: 'send' as const }
    let invoked = false
    const recovery = selection.modelRecovery
    let actualTarget = selection.bound ?? recovery?.target ?? target
    try {
      const ids = [...(p.attachmentIds ?? [])]
      const referenceIds = [...(p.referenceIds ?? [])]
      const assertPreparedCurrent = () => current(selection, generation)
      if ((ids.length && !resolveAttachments) || (referenceIds.length && !resolveReferences)) throw new Rejected('scope-unverified')
      // Check membership before startup. Resolve bytes only against the final dispatch scope.
      const messageFor = (checkOnly: boolean) => referenceIds.length
        ? resolveReferences!(referenceIds, selection.intent, actualTarget, assertPreparedCurrent, p.message, checkOnly) : p.message
      const imagesFor = (checkOnly: boolean) => ids.length
        ? resolveAttachments!(ids, selection.intent, actualTarget, assertPreparedCurrent, checkOnly) : []
      messageFor(true)
      imagesFor(true)
      await trusted(selection, generation)
      if (recovery?.discard && recovery.waitForCapabilities) {
        await recovery.waitForCapabilities(assertPreparedCurrent)
        assertPreparedCurrent()
        actualTarget = recovery.target
      }
      // An already adopted session has an active Bridge identity. Capture that
      // original Send path directly; re-preparing it could invoke the idle-only
      // Plan setter or restart a backend during ordinary input.
      let switchedInfo: SessionInfo | undefined
      if (!selection.bound && !recovery && actualTarget.sessionPath !== null && prepareResume) {
        switchedInfo = verify(await prepareResume(actualTarget as NativeExistingConversationTarget, assertPreparedCurrent), actualTarget)
        assertPreparedCurrent()
      }
      const sendLease = (selection.bound || switchedInfo) && captureSend
        ? await captureSend(actualTarget as NativeExistingConversationTarget, assertPreparedCurrent) : undefined
      if (sendLease) {
        current(selection, generation)
        if (sendLease.mode !== p.mode) throw new Rejected('scope-unverified')
      } else if (!recovery && !switchedInfo) {
        if (actualTarget.sessionPath !== null) {
          assertPreparedCurrent()
          if (!validateTarget) throw new Rejected('preparation-failed')
          await validateTarget(actualTarget, assertPreparedCurrent)
          assertPreparedCurrent()
        }
        await call(selection, generation, 'agent.start', { cwd: target.cwd })
        if (!selection.bound) {
          if (actualTarget.sessionPath !== null) {
            const result = await call(selection, generation, 'session.switch', { sessionPath: actualTarget.sessionPath })
            if ((result as { cancelled?: boolean } | null)?.cancelled) throw new Rejected('cancelled')
          } else {
            await call(selection, generation, 'session.new')
          }
        }
      }
      const preparedInfo = sendLease?.info ?? switchedInfo ?? (recovery ? await prepare(actualTarget, assertPreparedCurrent, recovery.backendId)
        : await prepare(actualTarget, assertPreparedCurrent))
      const info = verify(preparedInfo, actualTarget, recovery?.backendId ?? switchedInfo?.liveState?.backendId)
      assertPreparedCurrent()
      const backendId = info.liveState!.backendId
      const prepared: NativeExistingConversationTarget = Object.freeze({ ...target, sessionId: info.sessionId, sessionPath: path(info.sessionFile!) })
      actualTarget = prepared
      if (!sendLease) {
        // An approved backend already has the explicit setter's result.
        // The preparation fallback only resets unapproved instances.
        if (!yoloApprovedBackends.has(backendId)) await call(selection, generation, 'agent.yolo.set', { enabled: false })
        if (appliedModes.get(backendId) !== p.mode) {
          await call(selection, generation, 'agent.mode.set', { mode: p.mode })
          appliedModes.set(backendId, p.mode)
        }
      }
      await trusted(selection, generation)
      const liveInfo = verify(sendLease?.info ?? await call(selection, generation, 'session.state', { target: actualTarget }), actualTarget, backendId)
      current(selection, generation)
      const sendMessage = messageFor(false)
      // Bridge's scoped get_state projection populates all three own fields,
      // even when the SDK has no selected model. Slash commands may run without one.
      if (liveInfo.isStreaming === false && liveInfo.isCompacting === false && !sendMessage.startsWith('/')
        && (['provider', 'model', 'modelId'] as const).every(key => Object.hasOwn(liveInfo, key) && liveInfo[key] === undefined)) {
        current(selection, generation)
        if (!recovery && !selection.bound && selection.intent.sessionPath === null && selection.intent.sessionId === null && idle(liveInfo)) {
          selection.modelRecovery = { target: prepared, backendId }
        }
        throw new Rejected('model-unavailable')
      }
      const images = imagesFor(false)
      current(selection, generation)
      const explicitPreparation = recovery?.staged === true
      const bindMedia = () => {
        // Move only the media used by this invocation; other drafts can share the logical scope.
        preparedTarget?.(selection.intent, actualTarget, assertPreparedCurrent, { attachmentIds: ids, referenceIds })
        if (referenceIds.length) rebindReferences?.(selection.intent, actualTarget, assertPreparedCurrent, referenceIds)
      }
      if (!explicitPreparation) {
        bindMedia()
        selection.bound = actualTarget
        delete selection.modelRecovery
      }
      // Transfer disposal ownership only when original dispatch may have
      // escaped; a pre-invocation failure still owns the unused draft lease.
      dispatching.add(selection)
      let accepted = false
      const onInvoked = () => {
        invoked = true
        if (recovery?.staged) delete recovery.discard
      }
      let diverted: NativeConversationResponse['diverted']
      const onAccepted: NativeSendAccepted = reason => { onInvoked(); accepted = true; diverted = reason }
      if (!(sendLease ? sendLease.tracksSendInvocation : tracksSendInvocation)) onInvoked()
      try {
        if (sendLease) await sendLease.dispatch(p.kind, sendMessage, images, onAccepted, onInvoked)
        else await invoke(p.kind === 'queue' ? 'agent.queue' : 'agent.send', { message: sendMessage, ...(images.length ? { images } : {}),
          ...(explicitPreparation ? { target: actualTarget, expectedBackendId: backendId } : {}) }, onAccepted, onInvoked)
      } catch (error) {
        // Original Bridge dispatch can succeed before metadata/sidebar sync
        // fails. Its actual acceptance owns the draft and media outcome,
        // including the first Send that has no captured lease yet.
        if (!accepted) throw error
      }
      if (explicitPreparation) {
        try { bindMedia() } catch { /* Keep private snapshots if the original selection retired. */ }
      }
      selection.bound = actualTarget
      delete selection.modelRecovery
      // Original SDK/RunStore now owns its captured images. Cleanup never changes acceptance.
      try { attachmentsAccepted?.(ids, actualTarget) } catch { /* Private snapshots remain until shutdown. */ }
      try { consumeReferences?.(referenceIds) } catch { /* Cleanup never changes SDK acceptance. */ }
      // Actual dispatch acceptance survives display/selection retirement. The
      // connection/UI fences its own late response; no further mutation follows.
      const result = response(actualTarget, 'accepted', undefined, liveInfo)
      if (diverted) result.diverted = diverted
      return result
    } catch (error) {
      if (invoked) {
        recordDiagnostic(selection, 'send', 'unknown', 'dispatch-unknown')
        return response(actualTarget, 'unknown', 'dispatch-unknown')
      }
      // A proven pre-invocation rejection correlates to the original UI intention.
      // Merely allocating an SDK path never turns it into an unknown sent message.
      const category = failure(error)
      recordDiagnostic(selection, 'send', 'not-sent', category)
      return response(target, 'not-sent', category)
    } finally {
      if (diagnosticActivity === activity) diagnosticActivity = undefined
      sending.delete(selection)
      dispatching.delete(selection)
    }
  }

  async function abort(target: NativeConversationTarget): Promise<NativeConversationResponse> {
    let selection: Selection
    try { selection = match(target) } catch (e) { return response(target, 'not-sent', failure(e)) }
    // Retire preparation synchronously; selection changes/abort never release its
    // original await or admit a competing preparation.
    if (hasWork(aborting, selection) || hasWork(externalMutations.keys(), selection)) return response(target, 'not-sent', 'operation-pending')
    ++selection.generation
    if (sending.has(selection) && !dispatching.has(selection)) return response(selection.bound ?? target, 'not-sent', 'cancelled')
    const generation = selection.generation
    // First prepared Send deliberately keeps the draft unbound until the
    // dispatch receipt. Stop still needs the captured backend in that window.
    const recovery = selection.modelRecovery
    const dispatchLease = recovery?.staged && (dispatching.has(selection) || !recovery.discard) ? recovery : undefined
    const actualTarget = selection.bound ?? dispatchLease?.target ?? target
    if (actualTarget.sessionPath === null) return response(target, 'not-sent', 'scope-unverified')
    aborting.add(selection)
    try {
      current(selection, generation)
      await invoke('agent.abort', { target: actualTarget,
        ...(dispatchLease ? { expectedBackendId: dispatchLease.backendId } : {}) })
      // Positive cleanup acceptance is an operation fact, independent of display retirement.
      return response(actualTarget, 'accepted')
    } catch (error) {
      return response(actualTarget, 'not-sent', failure(error))
    } finally { aborting.delete(selection) }
  }

  /** Composition-only mutation lane. Selection may retire while the original
   * Promise continues to exclude competing mutations. A caller's captured backend
   * ID must match any staged draft lease. */
  function withExternalMutation<T>(target: NativeConversationTarget, work: (guard: () => void) => Promise<T>, expectedBackendId?: string | null): Promise<T> {
    owner()
    const normalized = normalize(target)
    const candidate = selected
    const recovery = recoveryFor(candidate, normalized)
    const selection = candidate && recovery ? candidate : match(normalized)
    const generation = selection.generation
    if (busy(selection)) return Promise.reject(new Rejected('operation-pending'))
    if (recovery && expectedBackendId != null && expectedBackendId !== recovery.backendId) return Promise.reject(new Rejected('scope-unverified'))
    const guard = () => current(selection, generation)
    // Defer invocation until the slot is installed, including synchronous work.
    const original = Promise.resolve().then(() => {
      guard()
      return work(guard)
    })
    externalMutations.set(selection, original)
    const release = () => { if (externalMutations.get(selection) === original) externalMutations.delete(selection) }
    void original.then(release, release)
    return original
  }

  return {
    /** Host-only, called before an external setter in withExternalMutation.
     * Invalidate even when that setter rejects or its completion becomes stale. */
    invalidateBackendMode(backendId: string): void {
      owner()
      appliedModes.delete(backendId)
    },
    /** Host-only positive SDK control receipt; never learned from UI/history. */
    recordBackendMode(backendId: string, mode: 'build' | 'plan'): void {
      owner()
      if (!backendId || (mode !== 'build' && mode !== 'plan')) throw new Rejected('scope-unverified')
      appliedModes.set(backendId, mode)
    },
    /** Host-only: composition records approval only after the explicit setter
     * succeeds and its captured backend/selection guard remains current. */
    setBackendYoloApproval(backendId: string, enabled: boolean): void {
      owner()
      if (!backendId) throw new Rejected('scope-unverified')
      if (enabled) yoloApprovedBackends.add(backendId)
      else yoloApprovedBackends.delete(backendId)
    },
    withExternalMutation,
    /** Queue promotion shares the actual dispatch slot. Stop may still retire
     * its generation and reach Bridge during the original Promise. */
    async dispatchQueuedSend(assertSelected: () => void,
      dispatch: (assertCurrent: () => void) => Promise<void>): Promise<void> {
      assertSelected()
      const selection = selected
      if (!selection || busy(selection)) throw new QueuedMessageTargetError('Conversation mutation pending')
      sending.add(selection); dispatching.add(selection)
      try { await dispatch(assertSelected) } finally { sending.delete(selection); dispatching.delete(selection) }
    },
    /** HOST-only synchronous takeover of a core/header-verified effect. Root
     * calls inside its empty-composer/epoch transaction; no SDK selection/start.
     * A fresh explicit revision is mandatory even for same-path revert. */
    adopt(verifiedTarget: NativeConversationTarget, oldIntentGuard: () => void, options?: Readonly<{ allowNewDraft: true }>): NativeConversationTarget {
      owner()
      oldIntentGuard()
      const target = normalize(verifiedTarget)
      const newDraft = target.sessionPath === null && target.sessionId === null && options?.allowNewDraft === true
      if ((!newDraft && (!target.sessionPath || !target.sessionId)) || !Number.isSafeInteger(target.selectionRevision)
        || target.selectionRevision <= revision) throw new Rejected('stale-selection')
      // Final old-choice check immediately precedes the synchronous publication.
      oldIntentGuard()
      revision = target.selectionRevision
      replaceSelection({ intent: target, generation: 0 })
      return { ...target }
    },
    retire(): void { retired = true; replaceSelection() },
    /** Bridge stop must begin before waiting for work that may be blocked on SDK RPC. */
    async shutdownExternalMutations(): Promise<void> { await Promise.allSettled([...externalMutations.values(), ...discarded]) },
    /** Host-only selected identity; never metadata-create a client. */
    selectedTarget(): NativeConversationTarget | null { owner(); return selected ? { ...(selected.bound ?? selected.intent) } : null },
    /** Start owns the SDK identity until first Send binds the logical draft. */
    preparedRuntime(target: NativeConversationTarget) {
      owner()
      const recovery = recoveryFor(selected, normalize(target))
      if (recovery?.staged) return { target: recovery.target, backendId: recovery.backendId }
    },
    /** Model-only access also includes recovery after a missing-model failure. */
    modelTarget(target: NativeConversationTarget): NativeExistingConversationTarget | undefined {
      owner()
      const recovery = recoveryFor(selected, normalize(target))
      return recovery && { ...recovery.target }
    },
    modelBackendId(target: NativeConversationTarget): string | null {
      owner()
      return recoveryFor(selected, normalize(target))?.backendId ?? null
    },
    /** Host-only selection identity, independent of Stop's preparation generation.
     * Reuse the witness across history pages; callers still own source validation. */
    assertSelectionInstance(target: NativeConversationTarget): () => void {
      const selection = match(normalize(target))
      return selection.instanceCheck ??= () => {
        owner()
        if (selected !== selection) throw new Rejected('stale-selection')
      }
    },
    /** Host-only scope guards; never expose these as G1 methods or start a backend. */
    assertSelected(target: NativeConversationTarget): () => void {
      const selection = match(normalize(target))
      const generation = selection.generation
      // Reuse the check, never its result. A new selection or an Abort gets a
      // distinct capture even when the peer repeats its previous target.
      const cached = selectionChecks.get(selection)
      if (cached?.generation === generation) return cached.check
      const check = () => current(selection, generation)
      selectionChecks.set(selection, { generation, check })
      return check
    },
    diagnostics(target: NativeConversationTarget): Pick<NativeCommandDiagnostics, 'activity' | 'recent'> & { runtimeTarget: NativeConversationTarget } {
      const selection = match(normalize(target))
      const operation = diagnosticActivity?.selection === selection ? diagnosticActivity.operation : undefined
      return { activity: operation === 'resume' ? 'preparing-resume' : operation === 'send'
        ? dispatching.has(selection) ? 'dispatching' : 'preparing-send' : 'idle',
        recent: (selection.diagnostics ?? []).map(entry => ({ ...entry })),
        runtimeTarget: { ...(selection.bound ?? selection.modelRecovery?.target ?? selection.intent) } }
    },
    canonicalTarget(target: NativeConversationTarget): NativeConversationTarget { const selection = match(normalize(target)); return { ...(selection.bound ?? selection.intent) } },
    async request(method: NativeConversationMethod, rawParams: unknown): Promise<NativeConversationResponse> {
      return this.requestParsed(method, parseNativeConversationParams(method, rawParams))
    },
    requestParsed(method: NativeConversationMethod, p: NativeConversationParameters[NativeConversationMethod]): Promise<NativeConversationResponse> {
      try {
        owner()
        const target = normalize(p.target)
        if (method === 'conversation.select') {
          // Older peers still send catalogSource; selection uses the ordinary intent and view epoch.
          return Promise.resolve(select(target, (p as NativeConversationParameters['conversation.select']).viewEpoch))
        }
        if (method === 'conversation.start') {
          if (!same(target, p.target)) return Promise.resolve(response(p.target, 'not-sent', 'scope-unverified'))
          return start(target, (p as NativeConversationParameters['conversation.start']).mode)
        }
        if (method === 'conversation.resume') {
          if (!same(target, p.target) || target.sessionPath === null || target.sessionId === null) {
            return Promise.resolve(response(p.target, 'not-sent', 'scope-unverified'))
          }
          return resume(target as NativeExistingConversationTarget)
        }
        if (method === 'conversation.abort') return abort(target)
        const selection = selected
        const work = send({ ...(p as NativeConversationParameters['conversation.send']), target })
        // Keep each original send through actual settlement, including retired selections.
        if (selection && sending.has(selection) && !sendWork.has(selection)) {
          sendWork.set(selection, work)
          const done = () => { if (sendWork.get(selection) === work) sendWork.delete(selection) }
          void work.then(done, done)
        }
        return work
      } catch (error) { return Promise.reject(error) }
    }
  }
}
