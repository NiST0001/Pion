import { isAbsolute, resolve } from 'node:path'
import { parseDesktopSlashCommand } from '../../../shared/slash-commands'
import { parseNativeP4Slash, type NativeP4CommandResult } from '../../../shared/desktop-protocol/native-p4-commands'
import type { ImageContent, SessionInfo } from '../../../shared/types'
import {
  parseNativeConversationParams,
  type NativeConversationMethod, type NativeConversationTarget, type NativeConversationResponse,
  type NativeConversationErrorCode, type NativeConversationParameters
} from '../../../shared/desktop-protocol/native-conversation'

export interface NativeConversationDependencies {
  /** Must invoke the existing IPC/AgentBridge handlers on this connection's owner.
   * Other callers must not mutate the active backend outside this service's lane. */
  invoke(method: string, params: unknown): Promise<unknown>
  assertCurrent(): void
  executeCommand?(target: NativeConversationTarget, rawSlash: string, guard: () => void, clipboard?: NativeConversationParameters['conversation.send']['clipboard']): Promise<NativeP4CommandResult | null>
  /** Composition-only explicit Send preparation. Reuses Bridge's existing backend
   * startup/state synchronization; never expose as a general G1 method. */
  prepare(target: NativeConversationTarget, assertCurrent: () => void): Promise<SessionInfo>
  /** Existing targets require authoritative no-follow history header validation
   * before any SDK switch/create/start. Null new-session intent skips this hook. */
  validateTarget(target: NativeConversationTarget, assertCurrent: () => void): Promise<void>
  resolveAttachments?(ids: string[], logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, messageLength: number): ImageContent[]
  resolveReferences?(ids: string[], logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, message: string): string
  rebindReferences?(logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void): void
  consumeReferences?(ids: string[]): void
  preparedTarget?(logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void): void
  attachmentsAccepted?(ids: string[], actual: NativeConversationTarget): void
}
type Selection = { intent: NativeConversationTarget; bound?: NativeConversationTarget; generation: number }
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

/** One service per private connection. Selection is pure intent; every SDK mutation
 * is explicit send/abort and retains its lane until the original Promise settles.
 * Lexical absolute paths are correlation, not filesystem/sandbox authority. */
export function createNativeConversationService({ invoke, assertCurrent, prepare, validateTarget, resolveAttachments, resolveReferences, rebindReferences, consumeReferences, preparedTarget, attachmentsAccepted, executeCommand }: NativeConversationDependencies) {
  let selected: Selection | undefined
  let revision = 0
  let sending = false
  let aborting = false
  let dispatching = false
  let externalMutation: Promise<unknown> | undefined
  let retired = false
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
  const failure = (error: unknown): NativeConversationErrorCode => error instanceof Rejected ? error.code : 'preparation-failed'

  async function send(p: NativeConversationParameters['conversation.send']): Promise<NativeConversationResponse> {
    const target = p.target
    let selection: Selection
    try { selection = match(target) } catch (e) { return response(target, 'not-sent', failure(e)) }
    // Intercept the shared complete core directory, including malformed arguments,
    // before trust checks, start, queue or any model-affecting operation.
    const command = parseNativeP4Slash(p.message)
    const commandResponse = (result: NativeP4CommandResult): NativeConversationResponse =>
      ({ ...response(target, 'not-sent', 'native-command'), command: result })
    if (command && p.kind === 'queue') return commandResponse({ status: 'display', text: '原生命令请使用发送执行；草稿保留，未入队。' })
    if (command || (executeCommand && p.message.trim().startsWith('/') && p.kind === 'send')) {
      if (sending || aborting || externalMutation) return response(target, 'not-sent', 'operation-pending')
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
    if (sending || aborting || externalMutation) return response(target, 'not-sent', 'operation-pending')
    sending = true
    const generation = selection.generation
    let invoked = false
    let info: SessionInfo | undefined
    let actualTarget = selection.bound ?? target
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
      // No speculative session.state: Bridge's metadata fallback can SDK-open
      // an unstarted file. Only explicit Send may await the real startup lane.
      info = verify(await prepare(actualTarget, assertPreparedCurrent), actualTarget)
      assertPreparedCurrent()
      backendId = info.liveState!.backendId
      actualTarget = Object.freeze({ ...target, sessionId: info.sessionId!, sessionPath: path(info.sessionFile!) })
      await call(selection, generation, 'agent.yolo.set', { enabled: yoloApprovedBackends.has(backendId) })
      if (appliedModes.get(backendId) !== p.mode) {
        await call(selection, generation, 'agent.mode.set', { mode: p.mode })
        appliedModes.set(backendId, p.mode)
      }
      await trusted(selection, generation)
      info = verify(await call(selection, generation, 'session.state', { target: actualTarget }), actualTarget, backendId)
      current(selection, generation)
      // The attempt begins immediately before invoking: even synchronous throws
      // and owner retirement after invocation preserve unknown delivery.
      sendMessage = resolveMessage()
      const images = resolveAttachments?.(ids, selection.intent, actualTarget, assertPreparedCurrent, Buffer.byteLength(sendMessage, 'utf8')) ?? []
      current(selection, generation)
      // Commit the logical-to-actual image scope only at the invocation boundary.
      preparedTarget?.(selection.intent, actualTarget, assertPreparedCurrent)
      rebindReferences?.(selection.intent, actualTarget, assertPreparedCurrent)
      selection.bound = actualTarget
      invoked = true
      dispatching = true
      await invoke(p.kind === 'queue' ? 'agent.queue' : 'agent.send', { message: sendMessage, ...(images.length ? { images } : {}) })
      // Original SDK/RunStore now owns its captured images. Cleanup never changes acceptance.
      try { attachmentsAccepted?.(ids, actualTarget) } catch { /* Private snapshots remain until shutdown. */ }
      try { consumeReferences?.(referenceIds) } catch { /* Cleanup never changes SDK acceptance. */ }
      // Actual dispatch acceptance survives display/selection retirement. The
      // connection/UI fences its own late response; no further mutation follows.
      return response(actualTarget, 'accepted', undefined, info)
    } catch (error) {
      if (invoked) {
        if (backendId) quarantined.add(backendId)
        return response(actualTarget, 'unknown', 'dispatch-unknown')
      }
      // A proven pre-invocation rejection correlates to the original UI intention.
      // Merely allocating an SDK path never turns it into an unknown sent message.
      return response(target, 'not-sent', failure(error))
    } finally {
      sending = false
      dispatching = false
    }
  }

  async function abort(target: NativeConversationTarget): Promise<NativeConversationResponse> {
    let selection: Selection
    try { selection = match(target) } catch (e) { return response(target, 'not-sent', failure(e)) }
    // Retire preparation synchronously; selection changes/abort never release its
    // original await or admit a competing preparation.
    if (aborting || externalMutation) return response(target, 'not-sent', 'operation-pending')
    ++selection.generation
    if (sending && !dispatching) return response(selection.bound ?? target, 'not-sent', 'cancelled')
    const generation = selection.generation
    const actualTarget = selection.bound ?? target
    if (actualTarget.sessionPath === null) return response(target, 'not-sent', 'scope-unverified')
    aborting = true
    let invoked = false
    let backendId: string | undefined
    try {
      // Unknown dispatch blocks more input, while a positively matched abort
      // remains available to request cleanup of that same backend.
      const info = verify(await call(selection, generation, 'session.state', { target: actualTarget }), actualTarget, undefined, true)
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
    /** Composition-only mutation lane. Selection may retire display while the
     * original Promise continues holding admission against send/abort/mutation.
     * The callback must call guard at each actual writer boundary after awaits. */
    withExternalMutation<T>(target: NativeConversationTarget, work: (guard: () => void) => Promise<T>): Promise<T> {
      const selection = match(normalize(target))
      const generation = selection.generation
      if (sending || aborting || externalMutation) return Promise.reject(new Rejected('operation-pending'))
      const guard = () => current(selection, generation)
      // Defer invocation until the slot is installed, including synchronous work.
      const original = Promise.resolve().then(() => { guard(); return work(guard) })
      externalMutation = original
      void original.then(() => { if (externalMutation === original) externalMutation = undefined },
        () => { if (externalMutation === original) externalMutation = undefined })
      return original
    },
    /** HOST-only synchronous takeover of a core/header-verified effect. Root
     * calls inside its empty-composer/epoch transaction; no SDK selection/start.
     * A fresh explicit revision is mandatory even for same-path revert. */
    adopt(verifiedTarget: NativeConversationTarget, oldIntentGuard: () => void, options?: Readonly<{ allowNewDraft: true }>): NativeConversationTarget {
      owner()
      oldIntentGuard()
      if (sending || aborting || externalMutation) throw new Rejected('operation-pending')
      const target = normalize(verifiedTarget)
      const newDraft = target.sessionPath === null && target.sessionId === null && options?.allowNewDraft === true
      if ((!newDraft && (!target.sessionPath || !target.sessionId)) || !Number.isSafeInteger(target.selectionRevision)
        || target.selectionRevision <= revision) throw new Rejected('stale-selection')
      // Final old-choice check immediately precedes the synchronous publication.
      oldIntentGuard()
      revision = target.selectionRevision
      selected = { intent: target, generation: 0 }
      return { ...target }
    },
    /** Shutdown waits actual external work; retirement never substitutes a race. */
    async shutdownExternalMutations(): Promise<void> { await externalMutation?.then(() => undefined, () => undefined) },
    /** Host-only selected identity; never metadata-create a client. */
    selectedTarget(): NativeConversationTarget | null { owner(); return selected ? { ...(selected.bound ?? selected.intent) } : null },
    /** Host-only scope guards; never expose these as G1 methods or start a backend. */
    assertSelected(target: NativeConversationTarget): () => void {
      const selection = match(normalize(target))
      const generation = selection.generation
      return () => current(selection, generation)
    },
    canonicalTarget(target: NativeConversationTarget): NativeConversationTarget { const selection = match(normalize(target)); return { ...(selection.bound ?? selection.intent) } },
    /** rawParams is primitive JSON text, matching the other G1 native parsers. */
    request(method: NativeConversationMethod, rawParams: unknown): Promise<NativeConversationResponse> {
      try {
        owner()
        const p = parseNativeConversationParams(method, rawParams)
        const target = normalize(p.target)
        if (method === 'conversation.select') {
          // Same revision is idempotent only for the identical frozen intent.
          // High-water never decreases, so A -> B -> A cannot revive an old lease.
          if (target.selectionRevision < revision || (target.selectionRevision === revision
            && (!selected || !same(selected.intent, target)))) return Promise.resolve(response(target, 'not-sent', 'stale-selection'))
          if (target.selectionRevision > revision) {
            revision = target.selectionRevision
            selected = { intent: target, generation: 0 }
          }
          return Promise.resolve(response(selected?.bound ?? target, 'accepted'))
        }
        return method === 'conversation.abort' ? abort(target)
          : send({ ...(p as NativeConversationParameters['conversation.send']), target })
      } catch (error) { return Promise.reject(error) }
    }
  }
}
