import type { Readable, Writable } from 'node:stream'
import { TextDecoder } from 'node:util'
import { FrameDecoder, encodeFrame } from './frame-codec'
import { openAgentService, type AgentService, type AgentServicePaths } from './agent-service'
import { negotiateDesktopHello } from '../shared/desktop-protocol/handshake'
import { AGENT_HELLO, isAgentAccept, parseAgentRequest } from '../shared/desktop-protocol/agent'
import { isDesktopShutdown } from '../shared/desktop-protocol/profile'
import { agentReadOnlyMode, isAgentReadOnlyMethod } from './agent-read-only'
import { nativeDisplayPayload, type NativeDisplaySuccessMethod } from './native/conversation/display-payload'
import { historyImages } from './native/conversation/history-user-images'
import { encodedHistoryIndexes, encodedHistoryPages, historyPublications, type HistoryPublication } from './native/conversation/history-transfer'
import { encodeHistoryEnvelope } from './native/conversation/history-encoding'
import type { NativeHistoryPageResponse } from '../shared/desktop-protocol/native-history'
import type { SessionInfo } from '../shared/types'

export const AGENT_FRAME_BYTES = 1024 * 1024
const OUTPUT_BUDGET = 4 * AGENT_FRAME_BYTES
const MAX_REQUESTS = 32
const RESERVED_REPLIES = 4
const utf8 = new TextDecoder('utf-8', { fatal: true })

const serialize = (value: unknown, method?: NativeDisplaySuccessMethod, images = false) =>
  Buffer.from(JSON.stringify(nativeDisplayPayload(value, method, images)))
const controlFrame = (value: unknown) => encodeFrame(Buffer.from(JSON.stringify(value)), AGENT_FRAME_BYTES)
type FailureCode = 'operation-failed' | 'operation-close-unknown' | 'operation-busy' | 'operation-stopping' | 'operation-read-only'
const failedFrame = (id: number, error: FailureCode = 'operation-failed') => controlFrame({ kind: 'response', id, ok: false, error })
const maximumFailure = (error: FailureCode) => failedFrame(Number.MAX_SAFE_INTEGER, error).byteLength
const stoppedFrame = controlFrame({ kind: 'stopped' })
// Each dispatched slot may owe one failure, plus one undispatched refusal and
// one stop receipt. These are part of the same hard 4 MiB total.
const RECEIPT_BUDGET = MAX_REQUESTS * Math.max(maximumFailure('operation-failed'), maximumFailure('operation-close-unknown'))
  + Math.max(maximumFailure('operation-busy'), maximumFailure('operation-stopping'), maximumFailure('operation-read-only'))
  + stoppedFrame.byteLength
export const AGENT_OUTPUT_DATA_BYTES = OUTPUT_BUDGET - RECEIPT_BUDGET

type OutputItem = {
  frame: Uint8Array
  receipt?: boolean
  read?: { id: number; publication?: HistoryPublication; last?: boolean }
  legacy?: { stripped: Uint8Array; check: () => void }
  catalogPublished?: (published: boolean) => void
}
const heldBytes = (item: OutputItem) => item.frame.byteLength + (item.legacy?.stripped.byteLength ?? 0)

function retiredRead(publication: HistoryPublication | undefined): boolean {
  if (!publication) return false
  try { publication.current(); return false } catch { publication.canReuse = false; return true }
}

function stateWithoutReplay(value: unknown) {
  const response = value as { value: (SessionInfo & { nativeControls?: unknown }) | null }
  const info = response.value
  const live = info?.liveState
  if (!info?.nativeControls || !live?.events?.length) return undefined
  // Keep the verified source and controls, but leave this revision eligible
  // for replay. Ordinary bounded snapshots can also be empty or truncated.
  return { ...response, value: { ...info, liveState: { ...live, events: [], truncated: true, _pionReplayOmitted: true } } }
}

/** One inherited byte stream. Requests run concurrently; publication is bounded and ordered.
 * The optional observer measures framed bytes held by this pipe, including its active write. */
export async function serveAgentPipe(input: Readable, output: Writable, paths: AgentServicePaths,
  openService: typeof openAgentService = openAgentService, observeOutputBytes?: (bytes: number) => void): Promise<void> {
  const readOnly = agentReadOnlyMode(paths.readOnly)
  paths = Object.freeze({ ...paths, readOnly })
  const decoder = new FrameDecoder(AGENT_FRAME_BYTES)
  let state: 'hello' | 'accept' | 'ready' | 'stopping' | 'finishing' | 'stopped' = 'hello'
  const isStopped = () => state === 'stopped'
  const canParse = () => state !== 'finishing' && !isStopped()
  let service: AgentService | undefined
  let alive = true
  let lastId = 0, sequence = 0, inFlight = 0, dataBytes = 0, receiptBytes = 0
  let tail: Promise<void> = Promise.resolve()
  let refusalPending = false
  let wakeRefusal: (() => void) | undefined
  let parsedRefusal: Promise<void> | undefined
  let wakeParser: (() => void) | undefined
  const queuedReads = new Set<OutputItem>()
  const retire = () => { alive = false; wakeRefusal?.(); wakeParser?.(); service?.retire(); input.destroy() }
  const physicalClosed = () => { service?.notifyNativeDocumentClosed?.(); retire() }
  const disconnected = () => { physicalClosed() }
  let shutdownWork: Promise<void> | undefined
  const timeout = setTimeout(() => { retire() }, 5000)
  input.on('end', disconnected); input.on('close', disconnected); input.on('error', retire)
  output.on('error', retire); output.on('close', disconnected)
  const trackBytes = () => observeOutputBytes?.(dataBytes + receiptBytes)
  const hasRoom = (bytes: number) => dataBytes + bytes <= AGENT_OUTPUT_DATA_BYTES
  const loseRead = (item: OutputItem) => {
    const { id, publication } = item.read!
    if (publication) publication.canReuse = false
    const failed = failedFrame(id)
    dataBytes -= heldBytes(item)
    item.frame = failed
    item.read = undefined; item.legacy = undefined
    item.receipt = true
    receiptBytes += item.frame.byteLength
    queuedReads.delete(item)
    trackBytes()
  }
  const chooseLegacyFrame = (item: OutputItem, withImages: boolean) => {
    const { stripped } = item.legacy!
    dataBytes -= withImages ? stripped.byteLength : item.frame.byteLength
    if (!withImages) item.frame = stripped
    item.legacy = undefined
    trackBytes()
  }
  const makeRoom = (bytes: number) => {
    // Only slots which have not entered write may shrink; preserve original
    // frame order and prefer stale reads and optional media over failing live reads.
    for (const item of queuedReads) {
      if (hasRoom(bytes)) return
      if (retiredRead(item.read?.publication)) loseRead(item)
      else if (item.legacy) chooseLegacyFrame(item, false)
    }
    for (const item of queuedReads) {
      if (hasRoom(bytes)) return
      loseRead(item)
    }
  }
  const writeInOrder = (item: OutputItem, reclaimable = false): Promise<void> => {
    if (!alive) return Promise.reject(new Error('Transport retired'))
    const bytes = heldBytes(item)
    if (item.receipt ? receiptBytes + bytes > RECEIPT_BUDGET : !hasRoom(bytes)) {
      retire(); return Promise.reject(new Error('Output budget exceeded'))
    }
    if (item.receipt) receiptBytes += bytes
    else dataBytes += bytes
    if (reclaimable) queuedReads.add(item)
    trackBytes()
    const written = tail.then(async () => {
      if (!alive) throw new Error('Transport retired')
      queuedReads.delete(item)
      // Recheck at the original write slot, including zero suffixes and stripped frames.
      if (retiredRead(item.read?.publication)) loseRead(item)
      else if (item.legacy) {
        let withImages = true
        try { item.legacy.check() } catch { withImages = false }
        chooseLegacyFrame(item, withImages)
      }
      await new Promise<void>((resolve, reject) => output.write(item.frame, error => {
        try {
          if (!error && alive && item.read?.last) item.read.publication!.publishedLast()
          item.catalogPublished?.(!error && alive && !item.receipt && state === 'ready')
        } catch (failure) { reject(failure); return }
        if (error) reject(error)
        else resolve()
      }))
      if (!alive) throw new Error('Transport retired')
    })
    tail = written.finally(() => {
      queuedReads.delete(item)
      if (item.receipt) receiptBytes -= heldBytes(item)
      else dataBytes -= heldBytes(item)
      trackBytes()
    })
    // A failed output always retires; the stored chain remains rejected to block further writes.
    void tail.catch(retire)
    return tail
  }
  const enqueueSmall = (frame: Uint8Array) => writeInOrder({ frame, receipt: true })
  // Keep one bounded undispatched refusal. A subsequent refusal waits on
  // that receipt's own callback (or retirement), never on the whole output tail.
  const writeRefusal = async (id: number, error: FailureCode) => {
    if (refusalPending) await new Promise<void>(resolve => { wakeRefusal = resolve })
    if (!alive) throw new Error('Transport retired')
    refusalPending = true
    const written = enqueueSmall(failedFrame(id, error)).finally(() => {
      refusalPending = false
      const wake = wakeRefusal
      wakeRefusal = undefined
      wake?.()
    })
    if (error === 'operation-busy') void written.catch(retire)
    else await written
  }
  const refuse = async (id: number, error: FailureCode) => {
    // The single parser owns this refusal even before a receipt slot frees up.
    const refusal = parsedRefusal = writeRefusal(id, error)
    try {
      await new Promise<void>((resolve, reject) => {
        wakeParser = resolve
        void refusal.then(resolve, reject)
      })
      if (!alive) throw new Error('Transport retired')
    } finally {
      wakeParser = undefined
      parsedRefusal = undefined
    }
  }
  const enqueue = (value: unknown, successfulMethod?: NativeDisplaySuccessMethod | 'session.history.index',
    projectionFailure?: { id: number; onBudget: boolean }, catalogPublished?: (published: boolean) => void): Promise<void> => {
    if (!alive) return Promise.reject(new Error('Transport retired'))
    const projectionFailureId = projectionFailure?.id
    const index = successfulMethod === 'session.history.index'
    const history = (index || successfulMethod === 'session.history.page') && value && typeof value === 'object' && 'value' in value
      && value.value && typeof value.value === 'object' ? value.value : undefined
    const page = index ? undefined : history
    const displayMethod = index ? undefined : successfulMethod
    const publication = history && historyPublications.get(history)
    const rejectRead = (id: number) => {
      if (publication) publication.canReuse = false
      catalogPublished?.(false)
      return enqueueSmall(failedFrame(id))
    }
    // The dispatch owns the ID; the private map authenticates the response object.
    if (projectionFailureId !== undefined && retiredRead(publication)) return rejectRead(projectionFailureId)
    let last: boolean | undefined
    let legacy: OutputItem['legacy']
    let frame: Uint8Array
    try {
      const encodedPage = page && encodedHistoryPages.get(page)
      const encoded = index && history ? encodedHistoryIndexes.get(history) : encodedPage
      const check = page && historyImages(page)?.check
      const plain = () => encoded && projectionFailureId !== undefined
        ? encodeHistoryEnvelope(projectionFailureId, encoded.plain) : serialize(value, displayMethod)
      let payload: Buffer | undefined
      if (encodedPage?.withImages && !check && publication) publication.canReuse = false
      if (check) {
        try {
          payload = encodedPage && projectionFailureId !== undefined
            ? encodedPage.withImages ? encodeHistoryEnvelope(projectionFailureId, encodedPage.withImages) : undefined
            : serialize(value, displayMethod, true)
        } catch { /* optional images */ }
        if (!payload || payload.byteLength > AGENT_FRAME_BYTES || !hasRoom(payload.byteLength + 4)) {
          if (publication) publication.canReuse = false
          payload = undefined
        } else if (!publication) {
          const stripped = plain()
          // Keep only bounded projections and the private guard, never the original page.
          if (stripped.byteLength <= AGENT_FRAME_BYTES && hasRoom(payload.byteLength + stripped.byteLength + 8)) {
            legacy = { stripped: encodeFrame(stripped, AGENT_FRAME_BYTES), check }
          } else payload = stripped
        }
      }
      payload ??= plain()
      last = page && publication ? encodedPage?.last ?? (page as NativeHistoryPageResponse).transfer!.done : undefined
      if (projectionFailure?.onBudget && !hasRoom(payload.byteLength + 4 + (legacy?.stripped.byteLength ?? 0))) {
        return rejectRead(projectionFailure.id)
      }
      frame = encodeFrame(payload, AGENT_FRAME_BYTES)
    } catch (error) {
      if (!readOnly && successfulMethod === 'session.state') {
        // Retry encoding only; never repeat the SDK read.
        const metadata = stateWithoutReplay(value)
        if (metadata) return enqueue(metadata, successfulMethod, projectionFailure)
      }
      if (projectionFailureId !== undefined) return rejectRead(projectionFailureId)
      retire(); return Promise.reject(error)
    }
    if (!hasRoom(frame.byteLength)) makeRoom(frame.byteLength)
    return writeInOrder({ frame, legacy, catalogPublished,
      read: projectionFailureId === undefined ? undefined : { id: projectionFailureId, publication, last }
    }, projectionFailure?.onBudget)
  }
  const publish = (channel: string, value: unknown) => {
    if (state !== 'ready' || !alive) return
    if (sequence === Number.MAX_SAFE_INTEGER) { retire(); return }
    void enqueue({ kind: 'event', sequence: ++sequence, channel, value }).catch(() => {})
  }
  try {
    for await (const chunk of input) {
      if (!alive) throw new Error('Transport retired')
      if (!canParse()) continue // Drain raw input so buffered bytes do not hide EOF.
      if (!(chunk instanceof Uint8Array) || chunk.byteLength > 2 * (AGENT_FRAME_BYTES + 4)) throw new Error('Input budget exceeded')
      let offset = 0
      while (offset < chunk.byteLength && canParse()) {
        const result = decoder.read(chunk.subarray(offset)); offset += result.bytesRead
        if (!result.frame) continue
        const text = utf8.decode(result.frame)
        if (state === 'hello') {
          const selected = negotiateDesktopHello(AGENT_HELLO, text)
          if (!selected.ok) throw new Error('Negotiation failed')
          await enqueue(JSON.parse(AGENT_HELLO))
          await enqueue({ kind: 'desktop-selected', ...selected.version, families: selected.families })
          state = 'accept'
        } else if (state === 'accept') {
          if (!isAgentAccept(text)) throw new Error('Version acknowledgement failed')
          // This deadline covers the peer handshake, not loading an existing profile.
          // Startup and its drain retain the actual service/lock until settled.
          clearTimeout(timeout)
          service = await openService(paths, publish)
          if (!alive) throw new Error('Transport retired')
          await enqueue(readOnly ? { kind: 'ready', agentEnabled: false, readOnly: true } : { kind: 'ready', agentEnabled: true })
          state = 'ready'
        } else if (state === 'ready' || state === 'stopping') {
          if (state === 'ready' && isDesktopShutdown(text)) {
            if (offset !== chunk.byteLength) throw new Error('Trailing shutdown input')
            state = 'stopping'; service!.retire()
            shutdownWork = (async () => {
              await service!.shutdown()
              // Seal admission before taking the refusal barrier. Let the input loop
              // drain bytes independently while the already-parsed refusal joins FIFO.
              state = 'finishing'
              const refusal = parsedRefusal
              wakeParser?.()
              if (refusal) await refusal
              await enqueueSmall(stoppedFrame)
              if (!alive) throw new Error('Transport retired')
              await new Promise<void>((resolve, reject) => {
                const finish = () => { cleanup(); resolve() }
                const fail = () => { cleanup(); reject(new Error('Output close unverified')) }
                const cleanup = () => { output.off('finish', finish); output.off('error', fail); output.off('close', fail) }
                output.once('finish', finish); output.once('error', fail); output.once('close', fail); output.end()
              })
              state = 'stopped'; input.destroy()
            })()
            void shutdownWork.catch(retire)
            continue
          }
          const request = parseAgentRequest(text)
          if (request.id <= lastId) throw new Error('Request identity invalid')
          lastId = request.id
          if (state === 'stopping' && request.method !== 'clipboard.ack') {
            await refuse(request.id, 'operation-stopping')
            continue
          }
          if (readOnly && !isAgentReadOnlyMethod(request.method)) {
            await refuse(request.id, 'operation-read-only')
            continue
          }
          const reply = request.method === 'permission.resolve' || request.method === 'question.resolve' || request.method === 'clipboard.ack'
          if (inFlight >= (reply ? MAX_REQUESTS : MAX_REQUESTS - RESERVED_REPLIES)) {
            await refuse(request.id, 'operation-busy')
            continue
          }
          if (!alive) throw new Error('Transport retired')
          inFlight++
          const business = request.method === 'business.request' ? request.params as { domain: string; operation: string } : undefined
          const conflictRead = business?.domain === 'git' && business.operation === 'readConflict'
          const models = business?.domain === 'models'
          const read = conflictRead || (business?.domain === 'git' && business.operation === 'history')
            || (models && (business.operation === 'snapshot' || business.operation === 'pageSnapshot' || business.operation === 'authState'))
            || request.method === 'project.list' || request.method === 'project.catalog' || request.method === 'session.state'
            || request.method === 'session.list' || request.method === 'session.entries' || request.method === 'reading.get'
            || request.method === 'session.history.page' || request.method === 'session.history.index'
          const projectionFailure = read || models ? { id: request.id, onBudget: read } : undefined
          let catalogPublished: ((published: boolean) => void) | undefined
          const settleCatalog = (published: boolean) => {
            const settle = catalogPublished
            catalogPublished = undefined
            settle?.(published)
          }
          const result = request.method === 'project.catalog'
            ? service!.request(request, settle => { catalogPublished = settle })
            // Keep synchronous model admission errors on the same request path as RPC rejection.
            : models ? (async () => service!.request(request))() : service!.request(request)
          void result.then(
            value => (state === 'ready' || state === 'stopping' && request.method === 'clipboard.ack') && alive ? enqueue({ kind: 'response', id: request.id, ok: true, value: value ?? null },
              conflictRead ? 'business.git.readConflict' : request.method === 'attachments.preview' || request.method === 'generated.preview' || request.method === 'resources.preview'
                || request.method === 'session.history.page' || request.method === 'session.history.index'
                || request.method === 'session.state' || request.method === 'session.list'
                ? request.method : undefined,
              projectionFailure, catalogPublished && settleCatalog) : undefined,
            (error: unknown) => (state === 'ready' || state === 'stopping' && request.method === 'clipboard.ack') && alive
              ? enqueueSmall(failedFrame(request.id,
                request.method === 'attachments.importClipboard' && (error as { closeUnknown?: boolean } | null)?.closeUnknown === true
                  ? 'operation-close-unknown' : 'operation-failed')) : undefined
          ).finally(() => { inFlight--; settleCatalog(false) }).catch(retire)
        } else throw new Error('Connection stopping')
      }
    }
    if (isStopped()) return
    decoder.finish()
    throw new Error('Connection ended without shutdown')
  } catch (error) {
    if (!isStopped()) throw error
  } finally {
    clearTimeout(timeout); retire(); input.destroy()
    try {
      try { await service?.shutdown() } finally {
        if (!isStopped()) output.destroy()
      }
      await shutdownWork
    } finally {
      // On disconnect destroy the writer before waiting for its active callback;
      // remaining FIFO items release their buffers without entering write.
      await tail.catch(() => {})
      input.off('end', disconnected); input.off('close', disconnected); input.off('error', retire)
      output.off('error', retire); output.off('close', disconnected)
    }
  }
}
