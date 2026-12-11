import type { Readable, Writable } from 'node:stream'
import { TextDecoder } from 'node:util'
import { FrameDecoder, encodeFrame } from './frame-codec'
import { openAgentService, type AgentService, type AgentServicePaths } from './agent-service'
import { negotiateDesktopHello } from '../shared/desktop-protocol/handshake'
import { AGENT_HELLO, AGENT_CACHED_DISPLAY_DOMAINS, AgentEventNotDispatchedError, AgentRequestParameterError, isAgentAccept, parseAgentRequest } from '../shared/desktop-protocol/agent'
import { isDesktopShutdown } from '../shared/desktop-protocol/profile'
import { agentReadOnlyMode, isAgentReadOnlyMethod } from './agent-read-only'
import { nativeDisplayPayload, type NativeDisplaySuccessMethod } from './native/conversation/display-payload'
import { historyImages } from './native/conversation/history-user-images'
import { encodedHistoryIndexes, encodedHistoryPages, historyPublications, type HistoryPublication } from './native/conversation/history-transfer'
import { encodeHistoryEnvelope } from './native/conversation/history-encoding'
import type { NativeHistoryPageResponse } from '../shared/desktop-protocol/native-history'
import type { SessionInfo } from '../shared/types'
import { NATIVE_DISPLAY_INVALIDATED, nativeDisplayInvalidationDomains } from '../shared/desktop-protocol/native-display-invalidation'
import { IPC_EVENTS } from '../shared/ipc'

export const AGENT_FRAME_BYTES = 1024 * 1024
const utf8 = new TextDecoder('utf-8', { fatal: true })
const recoveryDomains = (channel: string) => nativeDisplayInvalidationDomains(channel) | (AGENT_CACHED_DISPLAY_DOMAINS[channel] ?? 0)

const serialize = (value: unknown, method?: NativeDisplaySuccessMethod, images = false) =>
  Buffer.from(JSON.stringify(nativeDisplayPayload(value, method, images)))
const controlFrame = (value: unknown) => encodeFrame(Buffer.from(JSON.stringify(value)), AGENT_FRAME_BYTES)
type FailureCode = 'operation-failed' | 'operation-close-unknown' | 'operation-stopping' | 'operation-read-only'
const failedFrame = (id: number, error: FailureCode = 'operation-failed') => controlFrame({ kind: 'response', id, ok: false, error })
const stoppedFrame = controlFrame({ kind: 'stopped' })

/** Split logical JSON, measuring the complete escaped physical G1 frame. */
function* agentMessageChunks(binding: { kind: 'response-chunk'; id: number } | { kind: 'event-chunk'; eventSequence: number },
  payload: Buffer): Generator<Uint8Array> {
  const json = utf8.decode(payload)
  const bindingJson = JSON.stringify(binding).slice(0, -1)
  let offset = 0, sequence = 0
  while (offset < json.length) {
    const prefix = `${bindingJson},"sequence":${sequence},"done":`
    // false, data key, string quotes and closing brace; true saves one byte.
    const overhead = Buffer.byteLength(prefix) + 'false,"data":""}'.length
    let end = offset, bytes = 0
    while (end < json.length) {
      const code = json.charCodeAt(end)
      let width = 1, size: number
      if (code === 0x22 || code === 0x5c) size = 2
      else if (code < 0x20) size = code === 8 || code === 9 || code === 10 || code === 12 || code === 13 ? 2 : 6
      else if (code < 0x80) size = 1
      else if (code < 0x800) size = 2
      else if (code >= 0xd800 && code <= 0xdfff) {
        const next = json.charCodeAt(end + 1)
        if (code <= 0xdbff && next >= 0xdc00 && next <= 0xdfff) { width = 2; size = 4 }
        else size = 6 // JSON.stringify's well-formed lone-surrogate escape.
      } else size = 3
      const stop = end + width
      if (overhead + bytes + size - (stop === json.length ? 1 : 0) > AGENT_FRAME_BYTES) break
      bytes += size; end = stop
    }
    if (end === offset) throw new Error('Message chunk encoding failed')
    const encoded = Buffer.from(`${prefix}${end === json.length},"data":${JSON.stringify(json.slice(offset, end))}}`)
    yield encodeFrame(encoded, AGENT_FRAME_BYTES)
    offset = end; sequence++
  }
}

export const agentResponseChunks = (id: number, payload: Buffer) => agentMessageChunks({ kind: 'response-chunk', id }, payload)
export const agentEventChunks = (eventSequence: number, payload: Buffer) => agentMessageChunks({ kind: 'event-chunk', eventSequence }, payload)

type OutputItem = {
  frame: Uint8Array
  chunks?: Generator<Uint8Array>
  response?: boolean
  logicalBytes?: number
  receipt?: boolean
  hint?: { domains: number; sequence: number }
  read?: { id: number; publication?: HistoryPublication; last?: boolean }
  legacy?: { stripped: Uint8Array; check: () => void }
  catalogPublished?: (published: boolean) => void
}
const heldBytes = (item: OutputItem) => (item.logicalBytes ?? item.frame.byteLength) + (item.legacy?.stripped.byteLength ?? 0)

function retiredRead(publication: HistoryPublication | undefined): boolean {
  if (!publication) return false
  try { publication.current(); return false } catch { publication.canReuse = false; return true }
}

function stateWithoutReplay(value: unknown) {
  type Info = SessionInfo & { nativeControls?: unknown }
  const response = value as { value: (Info & { info?: Info }) | null }
  const result = response.value
  const info = result?.info ?? result
  const live = info?.liveState
  if (!info?.nativeControls || !live?.events?.length) return undefined
  // Keep the verified source and controls, but leave this revision eligible
  // for replay. Conversation start/resume/send nest the same State in info;
  // retain their actual phase and target, including accepted send receipts.
  const metadata = { ...info, liveState: { ...live, events: [], truncated: true, _pionReplayOmitted: true } }
  return { ...response, value: result?.info ? { ...result, info: metadata } : metadata }
}

/** One inherited byte stream. Requests run concurrently; publication is ordered.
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
  let responseChunks = false, eventChunks = false
  let lastId = 0, sequence = 0, dataBytes = 0, receiptBytes = 0
  let hintBytes = 0, hintSlots = 0, dirtyDomains = 0
  let queuedHint: OutputItem | undefined
  let flushDirty: () => void = () => {}
  let tail: Promise<void> = Promise.resolve()
  const readyResponses = new Set<() => Promise<void>>()
  let refusalPending = false
  let wakeRefusal: (() => void) | undefined
  let parsedRefusal: Promise<void> | undefined
  let wakeParser: (() => void) | undefined
  const retire = () => { alive = false; wakeRefusal?.(); wakeParser?.(); service?.retire(); input.destroy() }
  const physicalClosed = () => { service?.notifyNativeDocumentClosed?.(); retire() }
  const disconnected = () => { physicalClosed() }
  let shutdownWork: Promise<void> | undefined
  input.on('end', disconnected); input.on('close', disconnected); input.on('error', retire)
  output.on('error', retire); output.on('close', disconnected)
  const trackBytes = () => observeOutputBytes?.(dataBytes + receiptBytes + hintBytes)
  const loseRead = (item: OutputItem) => {
    const { id, publication } = item.read!
    if (publication) publication.canReuse = false
    const failed = failedFrame(id)
    dataBytes -= heldBytes(item)
    item.frame = failed
    item.read = undefined; item.legacy = undefined
    item.chunks = undefined; item.logicalBytes = undefined
    item.receipt = true
    receiptBytes += item.frame.byteLength
    trackBytes()
  }
  const chooseLegacyFrame = (item: OutputItem, withImages: boolean) => {
    const { stripped } = item.legacy!
    dataBytes -= withImages ? stripped.byteLength : item.frame.byteLength
    if (!withImages) item.frame = stripped
    item.legacy = undefined
    trackBytes()
  }
  const writeInOrder = (item: OutputItem): Promise<void> => {
    if (!alive) return Promise.reject(new Error('Transport retired'))
    const bytes = heldBytes(item)
    if (item.hint) hintBytes += bytes
    else if (item.receipt) receiptBytes += bytes
    else dataBytes += bytes
    trackBytes()
    let resolveResponse: (() => void) | undefined, rejectResponse: ((error: unknown) => void) | undefined
    const responseWritten = item.response ? new Promise<void>((resolve, reject) => {
      resolveResponse = resolve; rejectResponse = reject
    }) : undefined
    let written: Promise<void> | undefined
    const write = (): Promise<void> => {
      if (written) return written
      readyResponses.delete(write)
      written = (async () => {
        if (!alive) throw new Error('Transport retired')
        if (queuedHint === item) queuedHint = undefined
        // Recheck at the actual write slot, including zero suffixes and stripped frames.
        if (retiredRead(item.read?.publication)) loseRead(item)
        else if (item.legacy) {
          let withImages = true
          try { item.legacy.check() } catch { withImages = false }
          chooseLegacyFrame(item, withImages)
        }
        // Later logical events retain FIFO. Ready responses may use the gap
        // between physical fragments, after the previous actual callback.
        if (item.chunks) {
          for (const frame of item.chunks) {
            if (!alive) throw new Error('Transport retired')
            // A later physical response fragment still belongs to the same read.
            const lost = retiredRead(item.read?.publication)
            if (lost) loseRead(item)
            await new Promise<void>((resolve, reject) => output.write(lost ? item.frame : frame, error => {
              if (error) reject(error)
              else resolve()
            }))
            if (lost) break
            for (const response of [...readyResponses]) await response()
          }
          if (alive && item.read?.last) item.read.publication!.publishedLast()
          item.catalogPublished?.(alive && !item.receipt && state === 'ready')
        } else await new Promise<void>((resolve, reject) => output.write(item.frame, error => {
          try {
            if (!error && alive && item.read?.last) item.read.publication!.publishedLast()
            item.catalogPublished?.(!error && alive && !item.receipt && state === 'ready')
          } catch (failure) { reject(failure); return }
          if (error) reject(error)
          else resolve()
        }))
        if (!alive) throw new Error('Transport retired')
      })().finally(() => {
        if (item.hint) { hintBytes -= heldBytes(item); hintSlots-- }
        else if (item.receipt) receiptBytes -= heldBytes(item)
        else dataBytes -= heldBytes(item)
        trackBytes()
        flushDirty()
      })
      if (responseWritten) void written.then(resolveResponse, rejectResponse)
      return written
    }
    if (item.response) readyResponses.add(write)
    const queued = tail.then(write, async error => {
      // Release queued ownership on retirement without entering the writer.
      await write().catch(() => {})
      throw error
    })
    tail = queued
    // A failed output always retires; the stored chain remains rejected to block further writes.
    void tail.catch(retire)
    // A bypassed response settles at its own actual callback, independent of tail.
    return responseWritten ?? queued
  }
  const enqueueSmall = (frame: Uint8Array, response = false) => writeInOrder({ frame, receipt: true, response })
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
    await written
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
    projectionFailure?: { id: number }, catalogPublished?: (published: boolean) => void): Promise<void> => {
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
      return enqueueSmall(failedFrame(id), true)
    }
    // The dispatch owns the ID; the private map authenticates the response object.
    if (projectionFailureId !== undefined && retiredRead(publication)) return rejectRead(projectionFailureId)
    let last: boolean | undefined
    let legacy: OutputItem['legacy']
    let frame: Uint8Array
    let largePayload: Buffer | undefined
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
        if (!payload || payload.byteLength > AGENT_FRAME_BYTES && !responseChunks) {
          if (publication) publication.canReuse = false
          payload = undefined
        } else if (!publication) {
          const stripped = plain()
          // Keep only bounded projections and the private guard, never the original page.
          if (stripped.byteLength <= AGENT_FRAME_BYTES) {
            legacy = { stripped: encodeFrame(stripped, AGENT_FRAME_BYTES), check }
          } else payload = stripped
        }
      }
      payload ??= plain()
      last = page && publication ? encodedPage?.last ?? (page as NativeHistoryPageResponse).transfer!.done : undefined
      if (payload.byteLength > AGENT_FRAME_BYTES && responseChunks && projectionFailureId !== undefined) {
        largePayload = payload
        frame = new Uint8Array()
      } else frame = encodeFrame(payload, AGENT_FRAME_BYTES)
    } catch (error) {
      if (!readOnly && projectionFailureId !== undefined) {
        // Retry encoding only; never repeat an SDK read or mutation.
        const metadata = stateWithoutReplay(value)
        if (metadata) return enqueue(metadata, successfulMethod, projectionFailure, catalogPublished)
      }
      if (projectionFailureId !== undefined) return rejectRead(projectionFailureId)
      retire(); return Promise.reject(error)
    }
    if (largePayload && projectionFailureId !== undefined) {
      // One logical slot keeps shutdown behind all response fragments. Small
      // ready responses still use its physical gaps, just as for large events.
      return writeInOrder({ frame, chunks: agentResponseChunks(projectionFailureId, largePayload),
        logicalBytes: largePayload.byteLength, catalogPublished,
        read: { id: projectionFailureId, publication, last } })
    }
    return writeInOrder({ frame, legacy, catalogPublished, response: projectionFailureId !== undefined,
      read: projectionFailureId === undefined ? undefined : { id: projectionFailureId, publication, last }
    })
  }
  const queueEvent = (channel: string, value: unknown, hint = false): boolean => {
    if (sequence === Number.MAX_SAFE_INTEGER) { retire(); return false }
    // Encode and admit before assigning a sequence. Queued sequence IDs stay fixed.
    const payload = serialize({ kind: 'event', sequence: sequence + 1, channel, value })
    const item: OutputItem = payload.byteLength > AGENT_FRAME_BYTES && eventChunks
      ? { frame: new Uint8Array(), chunks: agentEventChunks(sequence + 1, payload), logicalBytes: payload.byteLength }
      : { frame: encodeFrame(payload, AGENT_FRAME_BYTES) }
    if (hint) {
      hintSlots++
      item.hint = { domains: (value as { domains: number }).domains, sequence: sequence + 1 }
      queuedHint = item
    }
    void writeInOrder(item).catch(() => {})
    sequence++
    return true
  }
  flushDirty = () => {
    if (!alive || state !== 'ready' || !dirtyDomains) return
    const domains = dirtyDomains
    dirtyDomains = 0
    try {
      if (queuedHint) {
        // A queued successor has not entered output.write. Merge only its fixed
        // bitset, retaining its original sequence.
        const hint = queuedHint.hint!
        const merged = hint.domains | domains
        const frame = controlFrame({ kind: 'event', sequence: hint.sequence,
          channel: NATIVE_DISPLAY_INVALIDATED, value: { domains: merged } })
        hintBytes += frame.byteLength - queuedHint.frame.byteLength
        queuedHint.frame = frame
        hint.domains = merged
        trackBytes()
      } else if (hintSlots < 2) queueEvent(NATIVE_DISPLAY_INVALIDATED, { domains }, true)
      else dirtyDomains |= domains
    } catch { retire() }
  }
  const publish = (channel: string, value: unknown) => {
    if (state !== 'ready' || !alive) return
    const domains = recoveryDomains(channel)
    flushDirty()
    try {
      if ((!domains || !dirtyDomains) && queueEvent(channel, value)) return
      // State replay can be dropped while preserving controls and replay eligibility.
      if (!dirtyDomains && channel === IPC_EVENTS.AgentState) {
        const metadata = stateWithoutReplay({ value })
        if (metadata && queueEvent(channel, metadata.value)) return
      }
    } catch {
      if (channel === IPC_EVENTS.AgentState) {
        try {
          const metadata = stateWithoutReplay({ value })
          if (!dirtyDomains && metadata && queueEvent(channel, metadata.value)) return
        } catch { /* Recover from the cached source below. */ }
      }
    }
    if (channel === 'pion:native-clipboard') throw new AgentEventNotDispatchedError('Clipboard event was not queued')
    if (!domains) return false
    dirtyDomains |= domains
    flushDirty()
  }
  try {
    for await (const chunk of input) {
      if (!alive) throw new Error('Transport retired')
      if (!canParse()) continue // Drain raw input so buffered bytes do not hide EOF.
      if (!(chunk instanceof Uint8Array)) throw new Error('Invalid input bytes')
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
          const capabilities = JSON.parse(text)
          responseChunks = capabilities.responseChunks === true
          eventChunks = capabilities.eventChunks === true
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
          let request
          try { request = parseAgentRequest(text) }
          catch (error) {
            if (!(error instanceof AgentRequestParameterError) || error.requestId <= lastId) throw error
            lastId = error.requestId
            await refuse(error.requestId, 'operation-failed')
            continue
          }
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
          if (!alive) throw new Error('Transport retired')
          const business = request.method === 'business.request' ? request.params as { domain: string; operation: string } : undefined
          const conflictRead = business?.domain === 'git' && business.operation === 'readConflict'
          // Projection failures settle only the original request.
          const projectionFailure = { id: request.id }
          let catalogPublished: ((published: boolean) => void) | undefined
          const settleCatalog = (published: boolean) => {
            const settle = catalogPublished
            catalogPublished = undefined
            settle?.(published)
          }
          // Synchronous admission failures share the same per-request settlement.
          const result = (async () => request.method === 'project.catalog'
            ? service!.request(request, settle => { catalogPublished = settle })
            : service!.request(request))()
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
                  ? 'operation-close-unknown' : 'operation-failed'), true) : undefined
          ).finally(() => { settleCatalog(false) }).catch(retire)
        } else throw new Error('Connection stopping')
      }
    }
    if (isStopped()) return
    decoder.finish()
    throw new Error('Connection ended without shutdown')
  } catch (error) {
    if (!isStopped()) throw error
  } finally {
    retire(); input.destroy()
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
