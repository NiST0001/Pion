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

export const AGENT_FRAME_BYTES = 1024 * 1024
const OUTPUT_BUDGET = 4 * AGENT_FRAME_BYTES
const MAX_REQUESTS = 32
const RESERVED_REPLIES = 4
const utf8 = new TextDecoder('utf-8', { fatal: true })

/** One inherited byte stream. Requests run concurrently; publication is bounded and ordered. */
export async function serveAgentPipe(input: Readable, output: Writable, paths: AgentServicePaths,
  openService: typeof openAgentService = openAgentService): Promise<void> {
  const readOnly = agentReadOnlyMode(paths.readOnly)
  paths = Object.freeze({ ...paths, readOnly })
  const decoder = new FrameDecoder(AGENT_FRAME_BYTES)
  let state: 'hello' | 'accept' | 'ready' | 'stopping' | 'stopped' = 'hello'
  const isStopped = () => state === 'stopped'
  let service: AgentService | undefined
  let alive = true
  let lastId = 0, sequence = 0, inFlight = 0, outputBytes = 0
  let tail: Promise<void> = Promise.resolve()
  const retire = () => { alive = false; service?.retire(); input.destroy() }
  const physicalClosed = () => { service?.notifyNativeDocumentClosed?.(); retire() }
  const disconnected = () => { physicalClosed() }
  let shutdownWork: Promise<void> | undefined
  const timeout = setTimeout(() => { retire() }, 5000)
  input.on('end', disconnected); input.on('close', disconnected); input.on('error', retire)
  output.on('error', retire); output.on('close', disconnected)
  const enqueue = (value: unknown, successfulMethod?: NativeDisplaySuccessMethod, viewReadId?: number): Promise<void> => {
    if (!alive) return Promise.reject(new Error('Transport retired'))
    const page = successfulMethod === 'session.history.page' && value && typeof value === 'object' && 'value' in value
      && value.value && typeof value.value === 'object' ? value.value : undefined
    let withImages = !!(page && historyImages(page))
    const serialize = (includeHistoryImages: boolean) =>
      Buffer.from(JSON.stringify(nativeDisplayPayload(value, successfulMethod, includeHistoryImages)))
    let frame: Uint8Array
    try {
      let payload = serialize(withImages)
      if (withImages && (payload.byteLength > AGENT_FRAME_BYTES || outputBytes + payload.byteLength + 4 > OUTPUT_BUDGET)) {
        // Preserve the original history projection, including file-change receipts.
        withImages = false
        payload = serialize(false)
      }
      frame = encodeFrame(payload, AGENT_FRAME_BYTES)
    } catch (error) {
      // These retained views handle a rejected read without losing their current page.
      // Apply this only to projection/encoding failure, not to transport failure.
      if (viewReadId !== undefined) return enqueue({ kind: 'response', id: viewReadId, ok: false, error: 'operation-failed' })
      retire(); return Promise.reject(error)
    }
    const reserved = frame.byteLength
    if (outputBytes + reserved > OUTPUT_BUDGET) { retire(); return Promise.reject(new Error('Output budget exceeded')) }
    outputBytes += reserved
    const written = tail.then(async () => {
      if (!alive) throw new Error('Transport retired')
      // A prior write may have held the queue across a selection retirement.
      if (withImages && page && !historyImages(page)) frame = encodeFrame(serialize(false), AGENT_FRAME_BYTES)
      await new Promise<void>((resolve, reject) => output.write(frame, error => error ? reject(error) : resolve()))
      if (!alive) throw new Error('Transport retired')
    })
    tail = written.finally(() => { outputBytes -= reserved })
    // A failed output always retires; the stored chain remains rejected to block further writes.
    void tail.catch(retire)
    return tail
  }
  const publish = (channel: string, value: unknown) => {
    if (state !== 'ready' || !alive) return
    if (sequence === Number.MAX_SAFE_INTEGER) { retire(); return }
    void enqueue({ kind: 'event', sequence: ++sequence, channel, value }).catch(() => {})
  }
  try {
    for await (const chunk of input) {
      if (!alive) throw new Error('Transport retired')
      if (!(chunk instanceof Uint8Array) || chunk.byteLength > 2 * (AGENT_FRAME_BYTES + 4)) throw new Error('Input budget exceeded')
      let offset = 0
      while (offset < chunk.byteLength) {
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
              await enqueue({ kind: 'stopped' })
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
            await enqueue({ kind: 'response', id: request.id, ok: false, error: 'operation-stopping' })
            continue
          }
          if (readOnly && !isAgentReadOnlyMethod(request.method)) {
            await enqueue({ kind: 'response', id: request.id, ok: false, error: 'operation-read-only' })
            continue
          }
          const reply = request.method === 'permission.resolve' || request.method === 'question.resolve' || request.method === 'clipboard.ack'
          if (inFlight >= (reply ? MAX_REQUESTS : MAX_REQUESTS - RESERVED_REPLIES)) {
            void enqueue({ kind: 'response', id: request.id, ok: false, error: 'operation-busy' }).catch(retire)
            continue
          }
          inFlight++
          const business = request.method === 'business.request' ? request.params as { domain: string; operation: string } : undefined
          const viewReadId = request.method === 'project.list' || (business?.domain === 'git' && business.operation === 'history') ? request.id : undefined
          void service!.request(request).then(
            value => (state === 'ready' || state === 'stopping' && request.method === 'clipboard.ack') && alive ? enqueue({ kind: 'response', id: request.id, ok: true, value: value ?? null },
              request.method === 'attachments.preview' || request.method === 'generated.preview' || request.method === 'resources.preview'
                || request.method === 'session.history.page' || request.method === 'session.state' || request.method === 'session.list'
                ? request.method : undefined,
              viewReadId) : undefined,
            (error: unknown) => (state === 'ready' || state === 'stopping' && request.method === 'clipboard.ack') && alive ? enqueue({
              kind: 'response', id: request.id, ok: false,
              error: request.method === 'attachments.importClipboard' && (error as { closeUnknown?: boolean } | null)?.closeUnknown === true
                ? 'operation-close-unknown' : 'operation-failed'
            }) : undefined
          ).catch(retire).finally(() => { inFlight-- })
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
    try { await service?.shutdown(); await shutdownWork } finally {
      if (!isStopped()) output.destroy()
      input.off('end', disconnected); input.off('close', disconnected); input.off('error', retire)
      output.off('error', retire); output.off('close', disconnected)
    }
  }
}
