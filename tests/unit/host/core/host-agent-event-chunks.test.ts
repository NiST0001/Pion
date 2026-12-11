import { PassThrough } from 'node:stream'
import { createHash } from 'node:crypto'
import { expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { AGENT_HELLO, AgentEventNotDispatchedError } from '../../../../src/shared/desktop-protocol/agent'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

const paths = { userData: '/unused', sdkAgentDir: '/unused', nodeExecutable: '/unused', runtimeEntry: '/unused', readOnly: false }

it('writes full clipboard events in callback-ordered G1 chunks, allowing responses ahead of the next event', async () => {
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  let publish!: (channel: string, value: unknown) => unknown
  let releaseFirst: (() => void) | undefined, releaseFinal: (() => void) | undefined
  const writes: Record<string, any>[] = []
  const write = output._write.bind(output)
  output._write = (chunk, encoding, callback) => {
    const frame = JSON.parse(Buffer.from(chunk).subarray(4).toString())
    expect(Buffer.from(chunk).readUInt32BE()).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
    writes.push(frame)
    write(chunk, encoding, error => {
      if (!error && frame.kind === 'event-chunk' && frame.sequence === 0) releaseFirst = () => callback()
      else if (!error && frame.kind === 'event-chunk' && frame.done) releaseFinal = () => callback()
      else callback(error)
    })
  }
  const service = { request: vi.fn(async () => ({ alive: true })), retire() {}, shutdown: async () => {} }
  const server = serveAgentPipe(input, output, paths, async (_paths, onEvent) => {
    publish = onEvent; return service as never
  })
  void server.catch(() => {})
  try {
    await peer.text(AGENT_HELLO); await peer.next(); await peer.next()
    await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'], responseChunks: true, eventChunks: true })
    await peer.next()
    await new Promise<void>(resolve => setImmediate(resolve))
    const text = '正文\\\"\n🙂'.repeat(250_000)
    const value = { version: 1, id: '00000000-0000-4000-8000-000000000001', ownerEpoch: 17,
      documentId: '00000000-0000-4000-8000-000000000002', requestId: 91, contextDigest: '0'.repeat(64),
      textBytes: Buffer.byteLength(text), textSha256: createHash('sha256').update(text).digest('hex'), text }
    expect(() => publish('pion:native-clipboard', value)).not.toThrow()
    publish('pion:agent-status', { marker: 'next' })
    await peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
    let frame = await peer.next()
    expect(frame).toMatchObject({ kind: 'event-chunk', eventSequence: 1, sequence: 0, done: false })
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(writes.filter(value => value.kind === 'event-chunk')).toHaveLength(1)
    releaseFirst!(); releaseFirst = undefined
    if (typeof frame.data !== 'string') throw new Error('Expected event chunk data')
    let data = frame.data, sequence = 1
    expect(await peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true })
    for (;;) {
      frame = await peer.next()
      expect(frame).toMatchObject({ kind: 'event-chunk', eventSequence: 1, sequence: sequence++ })
      if (typeof frame.data !== 'string') throw new Error('Expected event chunk data')
      data += frame.data
      if (frame.done) break
    }
    expect(JSON.parse(data)).toEqual({ kind: 'event', sequence: 1, channel: 'pion:native-clipboard', value })
    expect(writes.some(value => value.kind === 'event' && value.sequence === 2)).toBe(false)
    expect(releaseFinal).toBeTypeOf('function')
    releaseFinal!(); releaseFinal = undefined
    expect(await peer.next()).toMatchObject({ kind: 'event', sequence: 2, channel: 'pion:agent-status', value: { marker: 'next' } })
    expect(service.request).toHaveBeenCalledTimes(1)
    await peer.send({ kind: 'shutdown' }); expect((await peer.next()).kind).toBe('stopped'); await server
  } finally { releaseFirst?.(); releaseFinal?.(); input.destroy(); output.destroy(); await server.catch(() => {}) }
}, 30_000)

it('keeps old clients compatible and reports an unsupported oversized clipboard event before dispatch', async () => {
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  let publish!: (channel: string, value: unknown) => unknown
  const server = serveAgentPipe(input, output, paths, async (_paths, onEvent) => {
    publish = onEvent
    return { request: async () => null, retire() {}, shutdown: async () => {} } as never
  })
  void server.catch(() => {})
  try {
    await peer.text(AGENT_HELLO); await peer.next(); await peer.next()
    await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'], responseChunks: true })
    await peer.next()
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(() => publish('pion:native-clipboard', { text: 'x'.repeat(AGENT_FRAME_BYTES) })).toThrow(AgentEventNotDispatchedError)
    publish('pion:agent-status', { ok: true })
    expect(await peer.next()).toMatchObject({ kind: 'event', sequence: 1, value: { ok: true } })
    await peer.send({ kind: 'shutdown' }); expect((await peer.next()).kind).toBe('stopped'); await server
  } finally { input.destroy(); output.destroy(); await server.catch(() => {}) }
})
