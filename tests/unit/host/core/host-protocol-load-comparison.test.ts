import { performance } from 'node:perf_hooks'
import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, agentEventChunks, agentResponseChunks, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { AGENT_HELLO } from '../../../../src/shared/desktop-protocol/agent'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

// Synthetic only: no profile/SDK/Agent/GUI/network. Timings are observations, not assertions.
it('measures actual logical G1 encoder stringify amplification and complete reassembly', () => {
  const stringify = JSON.stringify
  for (const mib of [1, 4, 8]) {
    const value = { kind: 'response', id: 1, ok: true, value: { text: 'x'.repeat(mib * AGENT_FRAME_BYTES) } }
    let start = performance.now()
    const projected = nativeDisplayPayload(value)
    const projectionMs = performance.now() - start
    start = performance.now()
    const payload = Buffer.from(stringify(projected))
    const serializeMs = performance.now() - start
    let calls = 0, serializedChars = 0
    const spy = vi.spyOn(JSON, 'stringify').mockImplementation(((...args: Parameters<typeof JSON.stringify>) => {
      const result = stringify(...args)
      calls++; serializedChars += result?.length ?? 0
      return result
    }) as typeof JSON.stringify)
    start = performance.now()
    let frames: Uint8Array[]
    try { frames = [...agentResponseChunks(1, payload)] } finally { spy.mockRestore() }
    const chunkMs = performance.now() - start
    expect(calls).toBe(frames!.length + 1)
    start = performance.now()
    const pieces = frames.map(frame => {
      const buffer = Buffer.from(frame)
      expect(buffer.readUInt32BE()).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
      return JSON.parse(buffer.subarray(4).toString()).data as string
    })
    const physicalParseMs = performance.now() - start
    start = performance.now()
    const logical = pieces.join('')
    const aggregateMs = performance.now() - start
    start = performance.now()
    const result = JSON.parse(logical)
    const logicalParseMs = performance.now() - start
    expect(result).toEqual(value)
    process.stdout.write('PROTOCOL_ENCODING ' + JSON.stringify({ mib, bytes: payload.length, frames: frames.length,
      projectionMs, serializeMs, chunkMs, physicalParseMs, aggregateMs, logicalParseMs,
      stringifyCalls: calls, stringifyChars: serializedChars, amplification: serializedChars / payload.length }) + '\n')
  }
})

it('scans exact escaped UTF-8 boundaries across sequence growth and both complete envelopes', () => {
  const text = ('😀\\\"\0\b\t\n\f\r\u001f中\ud800!\udc00').repeat(220_000)
  const payload = Buffer.from(JSON.stringify({ text }))
  for (const chunks of [agentResponseChunks(Number.MAX_SAFE_INTEGER, payload), agentEventChunks(Number.MAX_SAFE_INTEGER, payload)]) {
    const frames = [...chunks].map(frame => {
      const buffer = Buffer.from(frame)
      expect(buffer.readUInt32BE()).toBe(buffer.length - 4)
      expect(buffer.length - 4).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
      return JSON.parse(buffer.subarray(4).toString())
    })
    expect(frames.length).toBeGreaterThan(10)
    expect(frames.map(frame => frame.data).join('')).toBe(payload.toString())
    for (let sequence = 0; sequence < frames.length; sequence++) {
      const frame = frames[sequence]
      expect(frame.sequence).toBe(sequence)
      expect(frame.done).toBe(sequence === frames.length - 1)
      expect(frame.data).not.toMatch(/[\uD800-\uDBFF]$/u)
      expect(frame.data).not.toMatch(/^[\uDC00-\uDFFF]/u)
      const next = frames[sequence + 1]
      if (next) {
        const codepoint = String.fromCodePoint(next.data.codePointAt(0))
        expect(Buffer.byteLength(JSON.stringify({ ...frame, data: frame.data + codepoint }))).toBeGreaterThan(AGENT_FRAME_BYTES)
      }
    }
  }
})

it('uses the final done flag byte exactly without reserving a soft margin', () => {
  for (const binding of [{ kind: 'response-chunk', id: Number.MAX_SAFE_INTEGER }, { kind: 'event-chunk', eventSequence: Number.MAX_SAFE_INTEGER }]) {
    const overhead = Buffer.byteLength(JSON.stringify({ ...binding, sequence: 0, done: true, data: '' }))
    const payload = Buffer.from('x'.repeat(AGENT_FRAME_BYTES - overhead))
    const frames = [...(binding.kind === 'response-chunk' ? agentResponseChunks(binding.id!, payload) : agentEventChunks(binding.eventSequence!, payload))]
    expect(frames).toHaveLength(1)
    expect(Buffer.from(frames[0]!).readUInt32BE()).toBe(AGENT_FRAME_BYTES)
    expect(JSON.parse(Buffer.from(frames[0]!).subarray(4).toString()).data).toBe(payload.toString())
  }
})

it.each(['session.history.index', 'session.state', 'conversation.resume'] as const)('writes ready %s between large event fragments while preserving event order and shutdown drain', async method => {
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  let publish!: (channel: string, value: unknown) => unknown
  let releaseFirst: (() => void) | undefined
  let released = false, dispatchedAt = 0, indexWrittenAt = 0, eventDoneAt = 0
  const start = performance.now()
  const write = output._write.bind(output)
  output._write = (chunk, encoding, callback) => {
    const frame = JSON.parse(Buffer.from(chunk).subarray(4).toString())
    if (frame.kind === 'response' && frame.id === 1) indexWrittenAt = performance.now() - start
    write(chunk, encoding, error => {
      if (frame.kind === 'event-chunk' && frame.sequence === 0 && !released) releaseFirst = () => { released = true; callback(error) }
      else { if (frame.kind === 'event-chunk' && frame.done) eventDoneAt = performance.now() - start; callback(error) }
    })
  }
  const request = vi.fn(async () => { dispatchedAt = performance.now() - start; return { index: { landmarks: [{ entryId: 'u1' }] } } })
  let retired = 0, shutdowns = 0
  const server = serveAgentPipe(input, output, {
    userData: '/unused', sdkAgentDir: '/unused', nodeExecutable: '/unused', runtimeEntry: '/unused', readOnly: false,
  }, async (_paths, onEvent) => {
    publish = onEvent
    return { request, retire() { retired++ }, shutdown: async () => { shutdowns++ } } as never
  })
  void server.catch(() => {})
  try {
    await peer.text(AGENT_HELLO); await peer.next(); await peer.next()
    await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'], responseChunks: true, eventChunks: true })
    await peer.next(); await new Promise<void>(resolve => setImmediate(resolve))
    const publishStart = performance.now()
    publish('pion:agent-status', { text: 'x'.repeat(4 * AGENT_FRAME_BYTES) })
    const publishSynchronousMs = performance.now() - publishStart
    await peer.next()
    const target = { cwd: '/project', sessionPath: '/sdk/s.jsonl', sessionId: 's', selectionRevision: 1 }
    const params = method === 'session.history.index' ? { target, sourceRevision: null }
      : method === 'conversation.resume' ? { target } : null
    await peer.send({ kind: 'request', id: 1, method, params })
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(request).toHaveBeenCalledTimes(1)
    expect(indexWrittenAt).toBe(0)
    expect(releaseFirst).toBeTypeOf('function')
    const releaseAt = performance.now() - start
    releaseFirst!(); releaseFirst = undefined
    const frame = await peer.next()
    expect(frame).toMatchObject({ kind: 'response', id: 1, ok: true, value: { index: { landmarks: [{ entryId: 'u1' }] } } })
    expect(eventDoneAt).toBe(0)
    publish('pion:agent-status', { text: 'successor' })
    await peer.send({ kind: 'shutdown' })
    let next
    do { next = await peer.next() } while (next.kind === 'event-chunk')
    expect(next).toMatchObject({ kind: 'event', sequence: 2, value: { text: 'successor' } })
    expect((await peer.next()).kind).toBe('stopped'); await server
    expect(indexWrittenAt).toBeLessThanOrEqual(eventDoneAt)
    expect(shutdowns).toBeGreaterThanOrEqual(1)
    expect(retired).toBeGreaterThan(0)
    process.stdout.write('PROTOCOL_FIFO ' + JSON.stringify({ publishSynchronousMs, dispatchedAt, releaseAt,
      eventDoneAt, indexWrittenAt, requestCalls: request.mock.calls.length, shutdowns, retired, serverSettled: true }) + '\n')
  } finally { releaseFirst?.(); input.destroy(); output.destroy(); await server.catch(() => {}) }
})
