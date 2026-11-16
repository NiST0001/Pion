import type { Readable, Writable } from 'node:stream'
import { TextDecoder } from 'node:util'
import { FrameDecoder, encodeFrame } from './frame-codec'
import { openAgentService, type AgentService, type AgentServicePaths } from './agent-service'
import { negotiateDesktopHello } from '../shared/desktop-protocol/handshake'
import { AGENT_HELLO, isAgentAccept, parseAgentRequest } from '../shared/desktop-protocol/agent'
import { isDesktopShutdown } from '../shared/desktop-protocol/profile'
import { agentReadOnlyMode, isAgentReadOnlyMethod } from './agent-read-only'
import { nativeDisplayPayload } from './native/conversation/display-payload'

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
  const enqueue = (value: unknown, successfulMethod?: 'attachments.preview' | 'generated.preview' | 'resources.preview'): Promise<void> => {
    if (!alive) return Promise.reject(new Error('Transport retired'))
    let frame: Uint8Array
    try { frame = encodeFrame(Buffer.from(JSON.stringify(nativeDisplayPayload(value, successfulMethod))), AGENT_FRAME_BYTES) }
    catch (error) { retire(); return Promise.reject(error) }
    if (outputBytes + frame.byteLength > OUTPUT_BUDGET) { retire(); return Promise.reject(new Error('Output budget exceeded')) }
    outputBytes += frame.byteLength
    const written = tail.then(async () => {
      if (!alive) throw new Error('Transport retired')
      await new Promise<void>((resolve, reject) => output.write(frame, error => error ? reject(error) : resolve()))
      if (!alive) throw new Error('Transport retired')
    })
    tail = written.finally(() => { outputBytes -= frame.byteLength })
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
          service = await openService(paths, publish)
          if (!alive) throw new Error('Transport retired')
          await enqueue(readOnly ? { kind: 'ready', agentEnabled: false, readOnly: true } : { kind: 'ready', agentEnabled: true })
          clearTimeout(timeout); state = 'ready'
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
          void service!.request(request).then(
            value => (state === 'ready' || state === 'stopping' && request.method === 'clipboard.ack') && alive ? enqueue({ kind: 'response', id: request.id, ok: true, value: value ?? null },
              request.method === 'attachments.preview' || request.method === 'generated.preview' || request.method === 'resources.preview' ? request.method : undefined) : undefined,
            () => (state === 'ready' || state === 'stopping' && request.method === 'clipboard.ack') && alive ? enqueue({ kind: 'response', id: request.id, ok: false, error: 'operation-failed' }) : undefined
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
