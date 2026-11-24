import type { Readable, Writable } from 'node:stream'
import { TextDecoder } from 'node:util'
import { FrameDecoder, encodeFrame } from './frame-codec'
import { openProfileService, type ProfileService } from './profile-service'
import { negotiateDesktopHello } from '../shared/desktop-protocol/handshake'
import { PROFILE_HELLO, isDesktopShutdown, isProfileAccept, parseProfileRequest } from '../shared/desktop-protocol/profile'

export const PROFILE_FRAME_BYTES = 16_384
const decoderText = new TextDecoder('utf-8', { fatal: true })

/** Private inherited pipes only. No listener/socket, renderer path, dynamic IPC or SDK access. */
export async function serveProfilePipe(input: Readable, output: Writable, userData: string,
  openService: typeof openProfileService = openProfileService): Promise<void> {
  const decoder = new FrameDecoder(PROFILE_FRAME_BYTES)
  let state: 'hello' | 'accept' | 'ready' | 'stopping' | 'stopped' = 'hello'
  let alive = true
  let service: ProfileService | undefined
  let lastId = 0
  let eventSequence = 0
  const retire = () => { alive = false; service?.retire(); input.destroy() }
  const disconnected = () => { if (state !== 'stopping' && state !== 'stopped') retire() }
  const assertTransport = () => { if (!alive) throw new Error('Desktop transport retired') }
  const timeout = setTimeout(() => { retire(); input.destroy(new Error('Desktop handshake expired')) }, 5000)
  input.on('end', disconnected)
  input.on('close', disconnected)
  input.on('error', retire)
  output.on('error', retire)
  output.on('close', disconnected)
  const write = async (value: unknown) => {
    assertTransport()
    const frame = encodeFrame(Buffer.from(JSON.stringify(value)), PROFILE_FRAME_BYTES)
    // Single outstanding write; callback settlement supplies backpressure without an unbounded queue.
    await new Promise<void>((resolve, reject) => {
      output.write(frame, error => error ? reject(error) : resolve())
    })
    assertTransport()
  }
  try {
    for await (const chunk of input) {
      assertTransport()
      if (!(chunk instanceof Uint8Array) || chunk.byteLength > 2 * (PROFILE_FRAME_BYTES + 4)) throw new Error('Desktop input budget exceeded')
      let offset = 0
      while (offset < chunk.byteLength) {
        const result = decoder.read(chunk.subarray(offset))
        offset += result.bytesRead
        if (!result.frame) continue
        const text = decoderText.decode(result.frame)
        if (state === 'hello') {
          const selected = negotiateDesktopHello(PROFILE_HELLO, text)
          if (!selected.ok) throw new Error('Desktop negotiation failed')
          await write(JSON.parse(PROFILE_HELLO))
          await write({ kind: 'desktop-selected', ...selected.version, families: selected.families })
          state = 'accept'
        } else if (state === 'accept') {
          if (!isProfileAccept(text)) throw new Error('Desktop version acknowledgement failed')
          service = await openService(userData)
          assertTransport()
          await write({ kind: 'ready', agentEnabled: false })
          clearTimeout(timeout)
          state = 'ready'
        } else if (state === 'ready') {
          if (isDesktopShutdown(text)) {
            if (offset !== chunk.byteLength) throw new Error('Desktop trailing shutdown input')
            state = 'stopping'
            service!.retire()
            await service!.shutdown()
            await write({ kind: 'stopped' })
            await new Promise<void>((resolve, reject) => {
              const finish = () => { cleanup(); resolve() }
              const fail = () => { cleanup(); reject(new Error('Desktop output close unverified')) }
              const cleanup = () => { output.off('finish', finish); output.off('error', fail); output.off('close', fail) }
              output.once('finish', finish); output.once('error', fail); output.once('close', fail)
              output.end()
            })
            state = 'stopped'
            return
          }
          const request = parseProfileRequest(text)
          if (request.id <= lastId) throw new Error('Desktop request identity reused')
          lastId = request.id
          let response: { kind: 'response'; id: number; ok: true; value: unknown }
            | { kind: 'response'; id: number; ok: false; error: 'operation-failed' }
          try { response = { kind: 'response', id: request.id, ok: true, value: await service!.request(request) } }
          catch { response = { kind: 'response', id: request.id, ok: false, error: 'operation-failed' } }
          await write(response)
          if (response.ok && (request.method === 'theme.set' || request.method === 'questions.set')) {
            await write({ kind: 'event', sequence: ++eventSequence, causeId: request.id,
              topic: request.method === 'theme.set' ? 'theme.changed' : 'questions.changed', value: response.value })
          }
        } else throw new Error('Desktop connection stopping')
      }
    }
    decoder.finish()
    throw new Error('Desktop connection ended without shutdown')
  } finally {
    clearTimeout(timeout)
    retire()
    input.destroy()
    // An unknown store/FD close rejects here; the pipe never acknowledges an unverified drain.
    try { await service?.shutdown() } finally {
      if (state !== 'stopped') output.destroy()
      input.off('end', disconnected); input.off('close', disconnected); input.off('error', retire)
      output.off('error', retire); output.off('close', disconnected)
    }
  }
}
