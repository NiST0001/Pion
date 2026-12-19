import type { RunOperation } from '../../../shared/operations'
import {
  QueuedMessageTargetError,
  type QueuedMessageEditRequest,
  type QueuedMessagesSnapshot
} from '../../../shared/types'
import type { RunStore } from '../../run-store'
import { LiveSessionProjection } from '../live-session-state'
import { projectQueueSnapshot } from '../queue-projection'
import type { BackendRecord } from '../types'

export function hasRunDispatchEvidence(run: RunOperation): boolean {
  return run.dispatchedAt !== undefined || run.agentStartedAt !== undefined || run.tools.length > 0
}

function localRun(backend: BackendRecord, run: RunOperation | null): run is RunOperation {
  return run?.state === 'queued' && run.cwd === backend.cwd && run.sessionPath === backend.sessionPath
    && !hasRunDispatchEvidence(run)
}

/** Reject malformed requests and distinguish native revisions from legacy active-session targeting. */
export function usesNativeQueueFence(request: QueuedMessageEditRequest): boolean {
  if (!request || typeof request.runId !== 'string' || !request.runId
    || typeof request.cwd !== 'string' || !request.cwd
    || (request.sessionFile !== undefined && (typeof request.sessionFile !== 'string'
      || !request.sessionFile))) throw new QueuedMessageTargetError('无效的排队消息编辑参数')
  const native = request.backendId !== undefined || request.queueRevision !== undefined
  if (native && (typeof request.backendId !== 'string' || !request.backendId
    || typeof request.queueRevision !== 'number'
    || !Number.isSafeInteger(request.queueRevision) || request.queueRevision < 0)) {
    throw new QueuedMessageTargetError('无效的排队消息来源凭据')
  }
  return native
}

/** Backend-local display receipts. Dispatch, settlement and publication stay in AgentBridge. */
export class BackendQueue {
  private markers: { token: symbol; message: string }[] = []
  private readonly errors = new Map<string, Pick<BackendRecord, 'client' | 'cwd' | 'sessionPath'>>()

  constructor(private readonly backend: BackendRecord) {}

  rememberError(runId: string, run: RunOperation | null): void {
    if (!localRun(this.backend, run)) return
    const { client, cwd, sessionPath } = this.backend
    this.errors.set(runId, { client, cwd, sessionPath })
  }

  mark(message: string): symbol {
    const token = Symbol('steering insertion')
    this.markers.push({ token, message })
    const backend = this.backend
    backend.directSteering ??= []
    backend.directSteering.push(message)
    const raw = backend.rawQueue ?? { steering: [], followUp: [] }
    backend.rawQueue = { steering: [...raw.steering, message], followUp: [...raw.followUp] }
    return token
  }

  hasMarker(token: symbol): boolean {
    return this.markers.some(marker => marker.token === token)
  }

  unmark(token: symbol): boolean {
    const index = this.markers.findIndex(marker => marker.token === token)
    if (index < 0) return false
    const [{ message }] = this.markers.splice(index, 1)
    for (const items of [this.backend.directSteering, this.backend.rawQueue?.steering]) {
      const last = items?.lastIndexOf(message) ?? -1
      if (last >= 0) items?.splice(last, 1)
    }
    return true
  }

  private retainMarkers(messages: string[]): void {
    // Queue events may precede the RPC reply. Keep the newest equal-text markers.
    const counts = new Map<string, number>()
    for (const message of messages) counts.set(message, (counts.get(message) ?? 0) + 1)
    this.markers = this.markers.reverse().filter(({ message }) => {
      const count = counts.get(message) ?? 0
      if (!count) return false
      counts.set(message, count - 1)
      return true
    }).reverse()
  }

  snapshot(runs: Pick<RunStore, 'get'>): QueuedMessagesSnapshot {
    const backend = this.backend
    const raw = backend.rawQueue ?? { steering: [], followUp: [] }
    const imageCounts: number[] = raw.followUp.map(() => 0)
    const runIds: (string | null)[] = []
    const messages = (backend.localFollowUps ?? []).map(item => {
      const run = runs.get(item.runId)
      const local = localRun(backend, run)
      imageCounts.push(local ? run.prompt.images.length : 0)
      const runId = local ? item.runId : null
      runIds.push(runId)
      return item.text || (!runId && item.images.length > 0 ? '（图像消息）' : '')
    })
    const localIds = new Set(runIds)
    for (const [runId, receipt] of this.errors) {
      if (!localIds.has(runId) || receipt.client !== backend.client || receipt.cwd !== backend.cwd
        || receipt.sessionPath !== backend.sessionPath) this.errors.delete(runId)
    }
    const { queue, directSteering } = projectQueueSnapshot(
      raw, backend.directSteering ?? [], messages, runIds,
      [...this.errors.keys()].map(runId => ({ runId, code: 'admission-failed' }))
    )
    backend.directSteering = directSteering
    this.retainMarkers(directSteering)
    return {
      ...queue,
      followUpImageCounts: imageCounts.some(Boolean) ? imageCounts : undefined,
      admissionErrors: queue.admissionErrors ?? [],
      queueScope: { ...(backend.liveState ??= new LiveSessionProjection()).scope(backend.cwd, backend.sessionPath),
        revision: backend.queueRevision = (backend.queueRevision ?? 0) + 1 }
    }
  }

  target(request: QueuedMessageEditRequest, run: RunOperation | null, allowRetainedEdit: boolean) {
    const backend = this.backend
    const items = backend.localFollowUps ?? []
    const index = items.findIndex(item => item.runId === request.runId)
    const retainedEdit = allowRetainedEdit && index < 0 && run?.state === 'discarded' && run.stopReason === 'queue-edited'
    if (!run || (!retainedEdit && (index < 0 || run.state !== 'queued')) || hasRunDispatchEvidence(run)
      || run.cwd !== backend.cwd || run.sessionPath !== backend.sessionPath
      || backend.activeRunId === run.id || backend.promptDispatch?.runId === run.id) {
      throw new QueuedMessageTargetError('排队消息已被发送或移除')
    }
    if (request.backendId !== undefined && (request.backendId !== backend.liveState?.backendId || backend.queueRevision === undefined
      || request.queueRevision! > backend.queueRevision || (!retainedEdit && request.queueRevision !== backend.queueRevision))) {
      throw new QueuedMessageTargetError('排队消息修订已变化，请使用当前快照')
    }
    return { backend, items, index, run, retainedEdit }
  }
}
