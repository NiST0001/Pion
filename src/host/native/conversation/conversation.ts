import { isAbsolute, resolve } from 'node:path'
import { isRetiredSlashCommand, parseDesktopSlashCommand, RETIRED_SLASH_COMMAND_NOTICE } from '../../../shared/slash-commands'
import { parseNativeP4Slash, type NativeP4CommandResult } from '../../../shared/desktop-protocol/native-p4-commands'
import { QueuedMessageTargetError, type ImageContent, type SessionInfo } from '../../../shared/types'
import {
  parseNativeConversationParams,
  type NativeConversationMethod, type NativeConversationTarget, type NativeConversationResponse,
  type NativeConversationErrorCode, type NativeConversationParameters, type NativeExistingConversationTarget
} from '../../../shared/desktop-protocol/native-conversation'
import type { NativeInputIds } from '../media/text-references'
import { SdkHostPatchError } from '../../sdk-host-patch-error'
import { NATIVE_DIAGNOSTICS_LIMIT, type NativeCommandDiagnostics, type NativeConversationDiagnostic } from '../../../shared/desktop-protocol/native-command-diagnostics'

export interface NativeConversationSendLease {
  /** A scoped observation of the already selected backend, with no startup. */
  info: SessionInfo
  mode: 'build' | 'plan'
  /** Reuse AgentBridge.send/queue under the captured backend/client identity. */
  dispatch(kind: 'send' | 'queue', message: string, images: ImageContent[], accepted: () => void, onInvoked?: () => void): Promise<void>
  /** Private composition capability; legacy ports retain conservative unknown delivery. */
  tracksSendInvocation?: boolean
}

export interface NativeConversationDependencies {
  /** Must invoke the existing IPC/AgentBridge handlers on this connection's owner.
   * Forward onAccepted and onInvoked to Bridge send/queue. Invocation records
   * the original RPC call, independently of provider-request completion.
   * Other callers must not mutate the active backend outside this service's lane. */
  invoke(method: string, params: unknown, onAccepted?: () => void, onInvoked?: () => void): Promise<unknown>
  /** The actual Bridge prompt/steer call reports invocation; local queue acceptance also owns input. */
  tracksSendInvocation?: boolean
  assertCurrent(): void
  executeCommand?(target: NativeConversationTarget, rawSlash: string, guard: () => void, clipboard?: NativeConversationParameters['conversation.send']['clipboard']): Promise<NativeP4CommandResult | null>
  /** Composition-only explicit Send preparation. Reuses Bridge's existing backend
   * startup/state synchronization; never expose as a general G1 method. */
  prepare(target: NativeConversationTarget, assertCurrent: () => void, expectedBackendId?: string): Promise<SessionInfo>
  /** Established-session input uses the original Bridge send routing, including
   * steering/compaction/transition queues, without startup or mode setters. */
  captureSend?(target: NativeExistingConversationTarget, assertCurrent: () => void): Promise<NativeConversationSendLease>
  /** Prepare a fresh, unused backend without applying prompt-based mode control. */
  prepareNew?(target: NativeConversationTarget, mode: 'build' | 'plan', assertCurrent: () => void): Promise<{
    info: SessionInfo; discard(): Promise<void>
  }>
  /** Explicit existing-session activation; mark the first mutation boundary. */
  prepareResume?(target: NativeExistingConversationTarget, assertCurrent: () => void, markInvoked: () => void, expectedLeafId?: string | null): Promise<SessionInfo>
  /** Saved-source identity check before Resume or unbound Send. Keep this port
   * preflight even though production Resume rechecks identity and the leaf at admission. */
  validateTarget(target: NativeConversationTarget, assertCurrent: () => void): Promise<void>
  resolveAttachments?(ids: string[], logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, messageLength: number): ImageContent[]
  resolveReferences?(ids: string[], logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, message: string): string
  rebindReferences?(logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, ids: readonly string[]): void
  consumeReferences?(ids: string[]): void
  preparedTarget?(logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, ids: NativeInputIds): void
  attachmentsAccepted?(ids: string[], actual: NativeConversationTarget): void
}
type ModelRecovery = { target: NativeExistingConversationTarget; backendId: string; discard?: () => Promise<void> }
type Selection = { intent: NativeConversationTarget; bound?: NativeConversationTarget; modelRecovery?: ModelRecovery; startUnknown?: boolean; generation: number; diagnostics?: NativeConversationDiagnostic[] }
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
const same = (a: NativeConversationTarget, b: NativeConversationTarget): boolean =>
  a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId
  && a.selectionRevision === b.selectionRevision
const idle = (info: SessionInfo): boolean => {
  const queue = info.queuedMessages
  return info.isStreaming === false && info.isCompacting === false && info.pendingMessageCount === 0
    && (!queue || (queue.steering.length === 0 && queue.followUp.length === 0 && queue.nativeFollowUpCount === 0))
}

/** One service per private connection. Selection is pure intent; every SDK mutation
 * is explicit and retains its lane until the original Promise settles.
 * Lexical absolute paths are correlation, not filesystem/sandbox authority. */
export function createNativeConversationService({ invoke, tracksSendInvocation = false, assertCurrent, prepare, captureSend, prepareNew, prepareResume, validateTarget, resolveAttachments, resolveReferences, rebindReferences, consumeReferences, preparedTarget, attachmentsAccepted, executeCommand }: NativeConversationDependencies) {
  let selected: Selection | undefined
  const selectionChecks = new WeakMap<Selection, { generation: number; check: () => void }>()
  let revision = 0
  let sending = false
  let aborting = false
  let dispatching = false
  let diagnosticActivity: { selection: Selection; operation: 'send' | 'resume' } | undefined
  let externalMutation: Promise<unknown> | undefined
  let sendWork: Promise<NativeConversationResponse> | undefined
  const discarded = new Set<Promise<void>>()
  let retired = false
  function replaceSelection(next?: Selection) {
    const old = selected
    selected = next
    if (!old?.modelRecovery?.discard) return
    // Capture the original work before installing the cleanup barrier. A
    // later selection may publish intent immediately, but its mutations must
    // not race disposal of the previous active backend.
    const cleanup = Promise.resolve(externalMutation ?? sendWork).catch(() => undefined).then(async () => {
      const recovery = old.modelRecovery
      if (!recovery?.discard) return // A dispatch already took ownership.
      delete old.modelRecovery
      appliedModes.delete(recovery.backendId)
      await recovery.discard()
    }).catch(error => { console.warn('[pion] unused conversation backend cleanup unverified:', error) })
    discarded.add(cleanup)
    void cleanup.then(() => discarded.delete(cleanup))
  }
  const quarantined = new Set<string>()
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
  const verify = (value: unknown, target: NativeConversationTarget, backendId?: string, allowQuarantined = false): SessionInfo => {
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
    if (!allowQuarantined && quarantined.has(live.backendId)) throw new Rejected('backend-quarantined')
    return info
  }
  function select(target: NativeConversationTarget, check?: () => void): NativeConversationResponse {
    // Same revision is idempotent only for the identical frozen intent.
    // High-water never decreases, so A -> B -> A cannot revive an old lease.
    if (target.selectionRevision < revision || (target.selectionRevision === revision
      && (check || !selected || !same(selected.intent, target)))) return response(target, 'not-sent', 'stale-selection')
    if (check) {
      check()
      // A catalog click may only replace pure intent. In particular a staged
      // Start owns a discard callback which can stop a writer/SDK process.
      if (sending || aborting || externalMutation || discarded.size || selected?.modelRecovery?.discard) {
        return response(target, 'not-sent', 'operation-pending')
      }
    }
    if (target.selectionRevision > revision) {
      revision = target.selectionRevision
      replaceSelection({ intent: target, generation: 0 })
    }
    return response(selected?.bound ?? target, 'accepted')
  }
  const failure = (error: unknown): NativeConversationErrorCode => error instanceof Rejected ? error.code
    : error instanceof SdkHostPatchError ? 'sdk-host-patch-required' : 'preparation-failed'

  const recordDiagnostic = (selection: Selection | undefined, operation: NativeConversationDiagnostic['operation'],
    outcome: NativeConversationDiagnostic['outcome'], category: NativeConversationErrorCode) => {
    if (!selection || selected !== selection || retired || ['stale-selection', 'cancelled', 'owner-retired'].includes(category)) return
    const entries = selection.diagnostics ??= []
    entries.unshift({ operation, outcome, category, at: new Date().toISOString() })
    entries.length = Math.min(entries.length, NATIVE_DIAGNOSTICS_LIMIT)
  }

  async function start(target: NativeConversationTarget, mode: 'build' | 'plan'): Promise<NativeConversationResponse> {
    let selection: Selection | undefined
    try {
      const draft = selection = match(target)
      if (draft.bound || target.sessionPath !== null || target.sessionId !== null) throw new Rejected('scope-unverified')
      if (draft.startUnknown) return response(target, 'unknown', 'preparation-failed')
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
          const observed = verify(await prepare(recovery.target, guard, recovery.backendId), recovery.target, recovery.backendId)
          guard()
          if (observed.messageCount !== 0) throw new Rejected('scope-unverified')
          if (!idle(observed)) throw new Rejected('operation-pending')
          return observed
        }
        if (!prepareNew) throw new Rejected('preparation-failed')
        const prepared = await prepareNew(target, mode, guard)
        try {
          const verified = verify(prepared.info, target)
          if (verified.liveState!.cwd !== target.cwd || verified.sessionFile !== path(verified.sessionFile!)
            || verified.liveState!.sessionPath !== verified.sessionFile || verified.messageCount !== 0) throw new Rejected('scope-unverified')
          if (!idle(verified)) throw new Rejected('operation-pending')
          guard()
          draft.modelRecovery = {
            target: Object.freeze({ ...target, cwd: verified.liveState!.cwd, sessionId: verified.sessionId, sessionPath: verified.sessionFile! }),
            backendId: verified.liveState!.backendId, discard: prepared.discard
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
        if (selection) selection.startUnknown = true
        return response(target, 'unknown', 'preparation-failed')
      }
      return response(target, 'not-sent', failure(error))
    }
  }

  async function resume(target: NativeExistingConversationTarget, expectedLeafId?: string | null): Promise<NativeConversationResponse> {
    let invoked = false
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
        guard()
        await validateTarget(target, guard)
        guard()
        const prepared = await prepareResume(target, guard, () => { guard(); invoked = true }, expectedLeafId)
        // Once verified, acceptance belongs to the original operation. A new
        // selection or a closed view merely prevents adopting that receipt.
        if (prepared?.sessionFile !== target.sessionPath || prepared.liveState?.sessionPath !== target.sessionPath
          || prepared.liveState?.cwd !== target.cwd) throw new Rejected('scope-unverified')
        const info = verify(prepared, target)
        try { guard(); selection.bound = target } catch { /* display retired */ }
        return info
      })
      return response(target, 'accepted', undefined, info)
    } catch (error) {
      const category = invoked ? 'resume-unknown' : failure(error)
      const outcome = invoked ? 'unknown' : 'not-sent'
      recordDiagnostic(selectionForDiagnostic, 'resume', outcome, category)
      return response(target, outcome, category)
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
      if (sending || aborting || externalMutation || discarded.size) return response(target, 'not-sent', 'operation-pending')
      sending = true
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
      } finally { sending = false }
    }
    if (!p.message.trim() && !p.attachmentIds?.length && !p.referenceIds?.length) return response(target, 'not-sent', 'empty-message')
    if (selection.startUnknown) return response(target, 'not-sent', 'backend-quarantined')
    if (sending || aborting || externalMutation || discarded.size) return response(target, 'not-sent', 'operation-pending')
    sending = true
    const generation = selection.generation
    const activity = diagnosticActivity = { selection, operation: 'send' as const }
    let invoked = false
    const recovery = selection.modelRecovery
    let actualTarget = selection.bound ?? recovery?.target ?? target
    let backendId: string | undefined
    try {
      const ids = [...(p.attachmentIds ?? [])]
      const referenceIds = [...(p.referenceIds ?? [])]
      const assertPreparedCurrent = () => current(selection, generation)
      if ((ids.length && !resolveAttachments) || (referenceIds.length && !resolveReferences)) throw new Rejected('scope-unverified')
      // Reference text remains Node-private. Validate actual UTF-8 text plus image
      // base64, including image-only sends, before any SDK startup.
      const resolveMessage = () => resolveReferences?.(referenceIds, selection.intent, actualTarget, assertPreparedCurrent, p.message) ?? p.message
      let sendMessage = resolveMessage()
      resolveAttachments?.(ids, selection.intent, actualTarget, assertPreparedCurrent, Buffer.byteLength(sendMessage, 'utf8'))
      await trusted(selection, generation)
      // An already adopted session has an active Bridge identity. Capture that
      // original Send path directly; re-preparing it would impose idle-only
      // mode/yolo setters and could restart a backend during ordinary input.
      const sendLease = selection.bound && captureSend
        ? await captureSend(selection.bound as NativeExistingConversationTarget, assertPreparedCurrent) : undefined
      if (sendLease) {
        current(selection, generation)
        if (sendLease.mode !== p.mode) throw new Rejected('scope-unverified')
      } else if (recovery) {
        // This draft may have no persisted history yet. Verify its existing
        // runtime before entering active-backend preparation; never reopen it.
        const recoveredInfo = verify(await call(selection, generation, 'session.state', { target: actualTarget }), actualTarget, recovery.backendId)
        if (!idle(recoveredInfo)) throw new Rejected('operation-pending')
      } else {
        if (actualTarget.sessionPath !== null) {
          assertPreparedCurrent()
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
      // Explicit preparation checks the active backend; the scoped state read
      // above can also see background sessions and alone cannot admit dispatch.
      const preparedInfo = sendLease?.info ?? (recovery ? await prepare(actualTarget, assertPreparedCurrent, recovery.backendId)
        : await prepare(actualTarget, assertPreparedCurrent))
      const info = verify(preparedInfo, actualTarget, recovery?.backendId)
      assertPreparedCurrent()
      backendId = info.liveState!.backendId
      const prepared: NativeExistingConversationTarget = Object.freeze({ ...target, sessionId: info.sessionId, sessionPath: path(info.sessionFile!) })
      actualTarget = prepared
      if (!sendLease) {
        await call(selection, generation, 'agent.yolo.set', { enabled: yoloApprovedBackends.has(backendId) })
        if (appliedModes.get(backendId) !== p.mode) {
          await call(selection, generation, 'agent.mode.set', { mode: p.mode })
          appliedModes.set(backendId, p.mode)
        }
      }
      await trusted(selection, generation)
      const liveInfo = verify(sendLease?.info ?? await call(selection, generation, 'session.state', { target: actualTarget }), actualTarget, backendId)
      current(selection, generation)
      if (recovery && !idle(liveInfo)) throw new Rejected('operation-pending')
      sendMessage = resolveMessage()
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
      const images = resolveAttachments?.(ids, selection.intent, actualTarget, assertPreparedCurrent, Buffer.byteLength(sendMessage, 'utf8')) ?? []
      current(selection, generation)
      const explicitPreparation = !!recovery?.discard
      const bindMedia = () => {
        // Move only the media used by this invocation; other drafts can share the logical scope.
        preparedTarget?.(selection.intent, actualTarget, assertPreparedCurrent, { attachmentIds: ids, referenceIds })
        if (referenceIds.length) rebindReferences?.(selection.intent, actualTarget, assertPreparedCurrent, referenceIds)
      }
      if (!explicitPreparation) {
        bindMedia()
        selection.bound = actualTarget
        delete selection.modelRecovery
      } else {
        // Dispatch may have escaped. Keep exact identity for quarantine/abort,
        // but never discard it or bind the logical draft on an unknown result.
        delete recovery!.discard
      }
      // Instrumented composition distinguishes Bridge admission from its actual
      // prompt/steer invocation. Legacy ports keep the conservative boundary.
      invoked = !(sendLease ? sendLease.tracksSendInvocation : tracksSendInvocation)
      dispatching = true
      let accepted = false
      const onInvoked = () => { invoked = true }
      const onAccepted = () => { invoked = true; accepted = true }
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
      return response(actualTarget, 'accepted', undefined, liveInfo)
    } catch (error) {
      if (invoked) {
        if (backendId) quarantined.add(backendId)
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
      sending = false
      dispatching = false
    }
  }

  async function abort(target: NativeConversationTarget): Promise<NativeConversationResponse> {
    let selection: Selection
    try { selection = match(target) } catch (e) { return response(target, 'not-sent', failure(e)) }
    // Retire preparation synchronously; selection changes/abort never release its
    // original await or admit a competing preparation.
    if (aborting || externalMutation || discarded.size) return response(target, 'not-sent', 'operation-pending')
    ++selection.generation
    if (sending && !dispatching) return response(selection.bound ?? target, 'not-sent', 'cancelled')
    const generation = selection.generation
    // First prepared Send deliberately keeps the draft unbound until the
    // dispatch receipt. Stop still needs the captured backend in that window.
    const recovery = selection.modelRecovery
    const dispatchLease = recovery && !recovery.discard && (dispatching || quarantined.has(recovery.backendId)) ? recovery : undefined
    const actualTarget = selection.bound ?? dispatchLease?.target ?? target
    if (actualTarget.sessionPath === null) return response(target, 'not-sent', 'scope-unverified')
    aborting = true
    let invoked = false
    let backendId: string | undefined
    try {
      // Unknown dispatch blocks more input, while a positively matched abort
      // remains available to request cleanup of that same backend.
      const info = verify(await call(selection, generation, 'session.state', { target: actualTarget }), actualTarget, dispatchLease?.backendId, true)
      backendId = info.liveState!.backendId
      current(selection, generation)
      invoked = true
      await invoke('agent.abort', { target: actualTarget, expectedBackendId: backendId })
      // Positive cleanup acceptance is an operation fact, independent of display retirement.
      return response(actualTarget, 'accepted')
    } catch (error) {
      if (invoked) {
        if (backendId) quarantined.add(backendId)
        return response(actualTarget, 'unknown', 'dispatch-unknown')
      }
      return response(actualTarget, 'not-sent', failure(error))
    } finally { aborting = false }
  }

  /** Composition-only mutation lane. Selection may retire while the original
   * Promise continues to exclude competing mutations. Callers with a captured
   * backend lease can pass its ID to check quarantine even after draft binding. */
  function withExternalMutation<T>(target: NativeConversationTarget, work: (guard: () => void) => Promise<T>, expectedBackendId?: string | null): Promise<T> {
    owner()
    const normalized = normalize(target)
    const candidate = selected
    const recovery = recoveryFor(candidate, normalized)
    const selection = candidate && recovery ? candidate : match(normalized)
    const generation = selection.generation
    if (sending || aborting || externalMutation) return Promise.reject(new Rejected('operation-pending'))
    if (recovery && expectedBackendId != null && expectedBackendId !== recovery.backendId) return Promise.reject(new Rejected('scope-unverified'))
    const backendId = expectedBackendId ?? recovery?.backendId
    const guard = () => {
      current(selection, generation)
      if (backendId !== undefined && quarantined.has(backendId)) throw new Rejected('backend-quarantined')
    }
    // Defer invocation until the slot is installed, including synchronous work.
    const priorCleanup = [...discarded]
    const original = Promise.resolve().then(async () => {
      guard()
      if (priorCleanup.length) await Promise.all(priorCleanup)
      guard()
      return work(guard)
    })
    externalMutation = original
    void original.then(() => { if (externalMutation === original) externalMutation = undefined },
      () => { if (externalMutation === original) externalMutation = undefined })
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
    /** Queue promotion shares dispatch admission and quarantine, while Stop can
     * still retire its generation and reach Bridge during the original Promise. */
    async dispatchQueuedSend(backendId: string, assertSelected: () => void,
      dispatch: (assertCurrent: () => void) => Promise<void>): Promise<void> {
      const guard = () => {
        assertSelected()
        if (quarantined.has(backendId)) throw new QueuedMessageTargetError('Queue backend is quarantined')
      }
      guard()
      if (sending || aborting || externalMutation || discarded.size) throw new QueuedMessageTargetError('Conversation mutation pending')
      sending = dispatching = true
      try { await dispatch(guard) } finally { sending = dispatching = false }
    },
    /** HOST-only synchronous takeover of a core/header-verified effect. Root
     * calls inside its empty-composer/epoch transaction; no SDK selection/start.
     * A fresh explicit revision is mandatory even for same-path revert. */
    adopt(verifiedTarget: NativeConversationTarget, oldIntentGuard: () => void, options?: Readonly<{ allowNewDraft: true }>): NativeConversationTarget {
      owner()
      oldIntentGuard()
      if (sending || aborting || externalMutation || discarded.size) throw new Rejected('operation-pending')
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
    async shutdownExternalMutations(): Promise<void> { await Promise.allSettled([externalMutation, ...discarded]) },
    /** Capture even the initially blank selection and any generation/binding changes. */
    captureSelection() {
      owner()
      const original = selected, generation = selected?.generation, bound = selected?.bound
      return () => {
        owner()
        if (original !== selected || generation !== selected?.generation || bound !== selected?.bound) throw new Rejected('stale-selection')
      }
    },
    /** Private synchronous invocation of the same select after catalog verification. */
    selectVerifiedCatalog(rawParams: string, check: () => void): NativeConversationResponse {
      owner()
      const p = parseNativeConversationParams('conversation.select', rawParams)
      if (p.catalogSource || !p.viewEpoch || !p.target.sessionPath) throw new Rejected('scope-unverified')
      const target = normalize(p.target)
      if (!same(target, p.target)) throw new Rejected('scope-unverified')
      return select(target, check)
    },
    /** Host-only selected identity; never metadata-create a client. */
    selectedTarget(): NativeConversationTarget | null { owner(); return selected ? { ...(selected.bound ?? selected.intent) } : null },
    /** Model-only access to a verified allocation. It leaves the draft and other scopes unbound. */
    modelTarget(target: NativeConversationTarget): NativeExistingConversationTarget | undefined {
      owner()
      const recovery = recoveryFor(selected, normalize(target))
      return recovery && { ...recovery.target }
    },
    modelBackendId(target: NativeConversationTarget): string | null {
      owner()
      return recoveryFor(selected, normalize(target))?.backendId ?? null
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
        ? dispatching ? 'dispatching' : 'preparing-send' : 'idle',
        recent: (selection.diagnostics ?? []).map(entry => ({ ...entry })),
        runtimeTarget: { ...(selection.bound ?? selection.modelRecovery?.target ?? selection.intent) } }
    },
    canonicalTarget(target: NativeConversationTarget): NativeConversationTarget { const selection = match(normalize(target)); return { ...(selection.bound ?? selection.intent) } },
    /** rawParams is primitive JSON text, matching the other G1 native parsers. */
    request(method: NativeConversationMethod, rawParams: unknown): Promise<NativeConversationResponse> {
      try {
        owner()
        const p = parseNativeConversationParams(method, rawParams)
        const target = normalize(p.target)
        if (method === 'conversation.select') {
          if ((p as NativeConversationParameters['conversation.select']).catalogSource) throw new Rejected('scope-unverified')
          return Promise.resolve(select(target))
        }
        if (method === 'conversation.start') {
          if (!same(target, p.target)) return Promise.resolve(response(p.target, 'not-sent', 'scope-unverified'))
          return start(target, (p as NativeConversationParameters['conversation.start']).mode)
        }
        if (method === 'conversation.resume') {
          if (!same(target, p.target) || target.sessionPath === null || target.sessionId === null) {
            return Promise.resolve(response(p.target, 'not-sent', 'scope-unverified'))
          }
          return resume(target as NativeExistingConversationTarget, (p as NativeConversationParameters['conversation.resume']).expectedLeafId)
        }
        if (method === 'conversation.abort') return abort(target)
        const work = send({ ...(p as NativeConversationParameters['conversation.send']), target })
        // Do not overwrite the actual send with a competing, rejected request.
        if (sending && !sendWork) {
          sendWork = work
          const done = () => { if (sendWork === work) sendWork = undefined }
          void work.then(done, done)
        }
        return work
      } catch (error) { return Promise.reject(error) }
    }
  }
}
