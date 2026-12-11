import { isAbsolute, resolve } from 'node:path'
import { QueuedMessageTargetError, type QueuedMessageEditResult } from '../../../shared/types'
import {
  parseNativeQueueParams, projectNativeQueueEdit,
  type NativeQueueMethod, type NativeQueueTarget, type NativeQueueParameters,
  type NativeQueueEditPayload, type NativeQueueResponse
} from '../../../shared/desktop-protocol/native-queue'

/** Passed intact to Bridge via the existing queue handlers or native send port.
 * Bridge must compare backendId/queueRevision synchronously in queuedMessageTarget. */
export interface NativeQueueBridgeRequest {
  cwd: string
  sessionFile: string
  runId: string
  backendId: string
  queueRevision: number
}
export interface NativeQueueSendGuard {
  sessionId: string
  assertCurrent(): void
}
export interface NativeQueueDependencies {
  invoke(method: NativeQueueMethod, request: NativeQueueBridgeRequest, sendGuard?: NativeQueueSendGuard): Promise<unknown>
  /** Synchronously checks owner AND exact cwd/path/sessionId/selectionRevision. No SDK/state query. */
  assertCurrent(target: NativeQueueTarget): void
  /** Captures the exact selection and cancellation generation for the entire send. */
  captureSendSelection(target: NativeQueueTarget): () => void
  /** Retain original run payload before consulting guard for GUI publication.
   * Even if guard throws after take, keep this run recoverable by exact runId.
   * Repeated queue-edited retrieval must reuse retention, preserving image order.
   * Throwing means unknown retention, never proof that Bridge's take did not happen. */
  retainEdit(result: QueuedMessageEditResult, target: NativeQueueTarget, guard: () => void):
    NativeQueueEditPayload | Promise<NativeQueueEditPayload>
}

/** Scope/run-local flights, held through the real invoke AND retention Promise.
 * No backend discovery/start, authentication, SDK reads, retries, or FIFO logic.
 * Parent GUI/transport must also fence publication after receiving each response. */
export function createNativeQueueService(deps: NativeQueueDependencies) {
  let retired = false
  const pending = new Map<string, Promise<NativeQueueResponse>>()
  const unresolvedEdits = new Map<string, NativeQueueParameters>()
  const editKey = (p: NativeQueueParameters) => JSON.stringify([
    p.target.cwd, p.target.sessionPath, p.target.sessionId, p.queue.backendId, p.queue.runId
  ])
  const current = (target: NativeQueueTarget) => {
    if (retired) throw new Error('Queue owner retired')
    deps.assertCurrent(target)
  }
  const publishable = (target: NativeQueueTarget, assertSendCurrent?: () => void) => {
    try { (assertSendCurrent ?? (() => current(target)))(); return true } catch { return false }
  }
  const response = (p: NativeQueueParameters, phase: NativeQueueResponse['phase'],
    errorCode?: NativeQueueResponse['errorCode'], payload?: NativeQueueEditPayload, assertSendCurrent?: () => void): NativeQueueResponse => {
    const publish = publishable(p.target, assertSendCurrent)
    return { target: p.target, runId: p.queue.runId, phase, publishable: publish,
      ...(errorCode ? { errorCode } : {}), ...(payload ? { payload } : {}) }
  }
  async function execute(method: NativeQueueMethod, p: NativeQueueParameters, sendGuard?: NativeQueueSendGuard): Promise<NativeQueueResponse> {
    const reply = (phase: NativeQueueResponse['phase'], errorCode?: NativeQueueResponse['errorCode'], payload?: NativeQueueEditPayload) =>
      response(p, phase, errorCode, payload, sendGuard?.assertCurrent)
    const request: NativeQueueBridgeRequest = Object.freeze({ cwd: p.target.cwd,
      sessionFile: p.target.sessionPath, runId: p.queue.runId,
      backendId: p.queue.backendId, queueRevision: p.queue.revision })
    // No await between the selection guard and the existing atomic Bridge target fence.
    try { if (sendGuard) sendGuard.assertCurrent(); else current(p.target) } catch { return reply('rejected', 'stale-owner') }
    const key = editKey(p)
    const recovering = unresolvedEdits.has(key)
    if (method === 'queue.edit' && !recovering) unresolvedEdits.set(key, p)
    let bridgeCompleted = false
    try {
      const result = await (sendGuard ? deps.invoke(method, request, sendGuard) : deps.invoke(method, request))
      bridgeCompleted = true
      if (method !== 'queue.edit') return reply(method === 'queue.remove' ? 'removed' : 'accepted')
      const edit = result as QueuedMessageEditResult | null
      if (!edit || edit.runId !== p.queue.runId || typeof edit.text !== 'string' || !Array.isArray(edit.images)) {
        throw new Error('Unverified queue edit result')
      }
      // Always retain a completed take, including after owner/selection retirement.
      // Bridge's queue-edited record also remains the source for exact-run recovery.
      const payload = projectNativeQueueEdit(await deps.retainEdit(edit, p.target, () => current(p.target)))
      unresolvedEdits.delete(key)
      return reply('edited', undefined, payload)
    } catch (error) {
      if (!bridgeCompleted && error instanceof QueuedMessageTargetError) {
        // A negative retry is no proof about the original unknown take.
        if (method === 'queue.edit' && !recovering) unresolvedEdits.delete(key)
        return reply('rejected', 'scope-unverified')
      }
      // Invoked throws (including synchronous ones) may follow a real mutation.
      return reply('unknown', 'operation-unknown')
    }
  }

  return {
    request(method: NativeQueueMethod, raw: unknown): Promise<NativeQueueResponse> {
      const p = parseNativeQueueParams(method, raw)
      if (![p.target.cwd, p.target.sessionPath].every(path => isAbsolute(path) && resolve(path) === path)) {
        return Promise.resolve(response(p, 'rejected', 'scope-unverified'))
      }
      if (!publishable(p.target)) return Promise.resolve(response(p, 'rejected', 'stale-owner'))
      const key = editKey(p)
      if (pending.has(key)) return Promise.resolve(response(p, 'rejected', 'operation-pending'))
      let sendGuard: NativeQueueSendGuard | undefined
      if (method === 'queue.send') {
        try {
          const assertSelected = deps.captureSendSelection(p.target)
          sendGuard = Object.freeze({ sessionId: p.target.sessionId, assertCurrent: () => {
            if (retired) throw new Error('Queue owner retired')
            assertSelected()
          } })
        } catch { return Promise.resolve(response(p, 'rejected', 'stale-owner')) }
      }
      // Install the slot before invoking any mutation.
      const actual = Promise.resolve().then(() => execute(method, p, sendGuard))
      // finally is part of the retained Promise; retire/drain never clears it early.
      const flight = actual.finally(() => { if (pending.get(key) === flight) pending.delete(key) })
      pending.set(key, flight)
      return flight
    },
    retire(): void { retired = true },
    async drain(): Promise<void> { await Promise.all(pending.values()) },
    get operationPending(): boolean { return pending.size > 0 }
  }
}
