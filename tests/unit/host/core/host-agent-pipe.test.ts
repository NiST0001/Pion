import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { encodeFrame } from '../../../../src/host/frame-codec'
import type { openAgentService } from '../../../../src/host/agent-service'
import { AGENT_HELLO, parseAgentRequest, type AgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { HistoryPublication, historyPublications } from '../../../../src/host/native/conversation/history-transfer'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

const paths = { userData: '/tmp/test-profile', sdkAgentDir: '/tmp/test-sdk', nodeExecutable: '/tmp/test-node', runtimeEntry: '/tmp/test-runtime' }
const target = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }
const tick = () => new Promise<void>(resolve => setImmediate(resolve))
const frame = (value: unknown) => encodeFrame(Buffer.from(JSON.stringify(value)), AGENT_FRAME_BYTES)
async function handshake(peer: ProfilePipePeer, chunks = false) {
  await peer.text(AGENT_HELLO)
  expect((await peer.next()).kind).toBe('desktop-hello')
  expect(await peer.next()).toMatchObject({ kind: 'desktop-selected', major: 1, minor: 0 })
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'], ...(chunks ? { eventChunks: true, responseChunks: true } : {}) })
  expect((await peer.next()).kind).toBe('ready')
}
function harness(request: (request: AgentRequest) => Promise<unknown> = async () => null, readOnly = false,
  shutdown: () => Promise<void> = async () => {}) {
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const service = { request: vi.fn(request), retire: vi.fn(), shutdown: vi.fn(shutdown), notifyNativeDocumentClosed: vi.fn() }
  let publish!: (channel: string, value: unknown) => void
  const bytes: number[] = []
  const open: typeof openAgentService = async (_paths, sink) => { publish = sink; return service as never }
  const server = serveAgentPipe(input, output, { ...paths, readOnly }, open, n => bytes.push(n))
  void server.catch(() => {})
  return { input, output, peer, service, server, bytes, publish: (channel: string, value: unknown) => publish(channel, value),
    async stop() { await peer.send({ kind: 'shutdown' }); expect(await peer.next()).toEqual({ kind: 'stopped' }); await server },
    async dispose() { input.destroy(); output.destroy(); await server.catch(() => {}) } }
}

it('admits more than 32 original requests and keeps approval replies independent', async () => {
  let release!: () => void
  const pending = new Promise<void>(resolve => { release = resolve })
  const h = harness(async request => request.method === 'permission.resolve' ? 'denied' : pending, false, () => pending)
  try {
    await handshake(h.peer)
    for (let id = 1; id <= 40; id++) await h.peer.send({ kind: 'request', id, method: 'agent.send', params: { message: 'x' } })
    for (let id = 41; id <= 45; id++) await h.peer.send({ kind: 'request', id, method: 'permission.resolve', params: { requestId: `r-${id}`, resolution: 'deny' } })
    for (let id = 41; id <= 45; id++) expect(await h.peer.next()).toEqual({ kind: 'response', id, ok: true, value: 'denied' })
    expect(h.service.request).toHaveBeenCalledTimes(45)
    await h.peer.send({ kind: 'shutdown' }); await tick()
    expect(h.service.shutdown).toHaveBeenCalledOnce()
    release()
    expect(await h.peer.next()).toEqual({ kind: 'stopped' }); await h.server
  } finally { release(); await h.dispose() }
})

it('queues more than 4 MiB without discarding events, and writes each original FIFO frame', async () => {
  const h = harness()
  try {
    await handshake(h.peer); await tick()
    h.output.cork()
    for (let index = 0; index < 6; index++) h.publish('fixture:display', { index, text: 'x'.repeat(900_000) })
    await tick()
    expect(Math.max(...h.bytes)).toBeGreaterThan(4 * AGENT_FRAME_BYTES)
    expect(h.service.retire).not.toHaveBeenCalled()
    h.output.uncork()
    for (let index = 0; index < 6; index++) expect(await h.peer.next()).toMatchObject({ kind: 'event', sequence: index + 1, value: { index } })
    await h.stop()
    expect(h.bytes.at(-1)).toBe(0)
  } finally { h.output.uncork(); await h.dispose() }
})

it('accepts a coalesced input chunk larger than two frames while preserving each G1 frame limit', async () => {
  const h = harness(async () => 'ok')
  try {
    await handshake(h.peer)
    const frames = [1, 2, 3].map(id => frame({ kind: 'request', id, method: 'agent.send', params: { message: 'x'.repeat(800_000) } }))
    h.input.write(Buffer.concat(frames))
    for (let id = 1; id <= 3; id++) expect(await h.peer.next()).toMatchObject({ kind: 'response', id, ok: true, value: 'ok' })
    await h.stop()
  } finally { await h.dispose() }
})

it.each(['permission.resolve', 'question.settings.set'] as const)('settles malformed %s parameters locally', async method => {
  const h = harness(async () => 'ready')
  try {
    await handshake(h.peer)
    await h.peer.send({ kind: 'request', id: 1, method, params: method === 'permission.resolve'
      ? { requestId: 'r', resolution: 'invalid' } : { timeoutMinutes: 'invalid' } })
    expect(await h.peer.next()).toEqual({ kind: 'response', id: 1, ok: false, error: 'operation-failed' })
    expect(h.service.request).not.toHaveBeenCalled()
    await h.peer.send({ kind: 'request', id: 2, method: 'control.status', params: null })
    expect(await h.peer.next()).toMatchObject({ id: 2, ok: true, value: 'ready' })
    await h.stop()
  } finally { await h.dispose() }
})

it('keeps an oversized projection failure local and does not repeat the original request', async () => {
  const h = harness(async request => request.id === 1 ? { metadata: 'x'.repeat(AGENT_FRAME_BYTES) } : 'ready')
  try {
    await handshake(h.peer)
    await h.peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
    expect(await h.peer.next()).toEqual({ kind: 'response', id: 1, ok: false, error: 'operation-failed' })
    await h.peer.send({ kind: 'request', id: 2, method: 'control.status', params: null })
    expect(await h.peer.next()).toMatchObject({ id: 2, ok: true, value: 'ready' })
    expect(h.service.request).toHaveBeenCalledTimes(2)
    expect(h.service.retire).not.toHaveBeenCalled()
    await h.stop()
  } finally { await h.dispose() }
})

it('keeps an unprojectable unrelated event from retiring the whole connection', async () => {
  const h = harness(async () => 'ready')
  try {
    await handshake(h.peer); await tick()
    const circular: { value?: unknown } = {}; circular.value = circular
    h.publish('fixture:opaque', circular)
    await h.peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
    expect(await h.peer.next()).toMatchObject({ id: 1, ok: true, value: 'ready' })
    expect(h.service.retire).not.toHaveBeenCalled()
    await h.stop()
  } finally { await h.dispose() }
})

it('still rechecks the actual history publication at its queued write slot', async () => {
  let selected = true
  const publication = new HistoryPublication()
  publication.accept(() => { if (!selected) throw new Error('retired selection') })
  const historyTarget = { ...target, sessionPath: '/sdk/s.jsonl', sessionId: 's' }
  const value = { target: historyTarget, sourceRevision: 'source', page: { start: 0, end: 0, total: 0, entries: [] },
    transfer: { done: true, offset: 0, next: 0, total: 0 } }
  historyPublications.set(value, publication)
  const h = harness(async () => value)
  try {
    await handshake(h.peer); await tick(); h.output.cork()
    h.publish('fixture:hold', null)
    await h.peer.send({ kind: 'request', id: 1, method: 'session.history.page', params: { target: historyTarget, limit: 1, before: null, sourceRevision: null } })
    await tick(); selected = false; h.output.uncork()
    expect(await h.peer.next()).toMatchObject({ kind: 'event', sequence: 1 })
    expect(await h.peer.next()).toEqual({ kind: 'response', id: 1, ok: false, error: 'operation-failed' })
    expect(publication.canReuse).toBe(false)
    await h.stop()
  } finally { h.output.uncork(); await h.dispose() }
})

it.each([false, true])('keeps interleaved history callback ownership and shutdown drain (retired=%s)', async retired => {
  let selected = true
  const publication = new HistoryPublication()
  const commit = vi.fn()
  publication.accept(() => { if (!selected) throw new Error('retired selection') })
  publication.whenLastPublished(commit)
  const historyTarget = { ...target, sessionPath: '/sdk/s.jsonl', sessionId: 's' }
  const value = { target: historyTarget, sourceRevision: 'source', page: { start: 0, end: 0, total: 0, entries: [] },
    transfer: { done: true, offset: 0, next: 0, total: 0 } }
  historyPublications.set(value, publication)
  const h = harness(async () => value)
  let releaseFirst: (() => void) | undefined, releaseResponse: (() => void) | undefined
  const original = h.output.write.bind(h.output)
  try {
    await handshake(h.peer, true); await tick()
    vi.spyOn(h.output, 'write').mockImplementation(((bytes: Uint8Array, callback: (error?: Error | null) => void) => {
      const message = JSON.parse(Buffer.from(bytes.subarray(4)).toString())
      return original(bytes, error => {
        if (message.kind === 'event-chunk' && message.sequence === 0) releaseFirst = () => callback(error)
        else if (message.kind === 'response') releaseResponse = () => callback(error)
        else callback(error)
      })
    }) as typeof h.output.write)
    h.publish('fixture:hold', { text: 'x'.repeat(3 * AGENT_FRAME_BYTES) })
    expect(await h.peer.next()).toMatchObject({ kind: 'event-chunk', sequence: 0 })
    await h.peer.send({ kind: 'request', id: 1, method: 'session.history.page', params: { target: historyTarget, limit: 1, before: null, sourceRevision: null } })
    await tick(); selected = !retired
    releaseFirst!(); releaseFirst = undefined
    expect(await h.peer.next()).toMatchObject({ kind: 'response', id: 1, ok: !retired })
    await tick()
    expect(commit).not.toHaveBeenCalled()
    expect(publication.reusable()).toBe(false)
    const held = h.bytes.at(-1)!
    expect(held).toBeGreaterThan(3 * AGENT_FRAME_BYTES)
    await h.peer.send({ kind: 'shutdown' }); await tick()
    expect(h.bytes.at(-1)).toBeGreaterThanOrEqual(held)
    releaseResponse!(); releaseResponse = undefined
    let message
    do { message = await h.peer.next() } while (message.kind === 'event-chunk')
    expect(message).toEqual({ kind: 'stopped' }); await h.server
    expect(commit).toHaveBeenCalledTimes(retired ? 0 : 1)
    expect(publication.reusable()).toBe(!retired)
    expect(h.bytes.at(-1)).toBe(0)
  } finally { releaseFirst?.(); releaseResponse?.(); await h.dispose() }
})

it('drains an admitted large logical response before stopped while its first actual callback is held', async () => {
  const value = { text: 'x'.repeat(4 * AGENT_FRAME_BYTES) }
  const h = harness(async () => value)
  let release: (() => void) | undefined
  const original = h.output.write.bind(h.output)
  try {
    await handshake(h.peer, true); await tick()
    vi.spyOn(h.output, 'write').mockImplementation(((bytes: Uint8Array, callback: (error?: Error | null) => void) => {
      const message = JSON.parse(Buffer.from(bytes.subarray(4)).toString())
      return original(bytes, error => {
        if (message.kind === 'response-chunk' && message.sequence === 0) release = () => callback(error)
        else callback(error)
      })
    }) as typeof h.output.write)
    await h.peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
    const first = await h.peer.next()
    expect(first).toMatchObject({ kind: 'response-chunk', id: 1, sequence: 0, done: false })
    await tick(); expect(h.bytes.at(-1)).toBeGreaterThan(4 * AGENT_FRAME_BYTES)
    await h.peer.send({ kind: 'shutdown' }); await tick()
    release!(); release = undefined
    let data = first.data as string, sequence = 1
    for (;;) {
      const fragment = await h.peer.next()
      expect(fragment).toMatchObject({ kind: 'response-chunk', id: 1, sequence: sequence++ })
      expect(fragment.data).toBeTypeOf('string')
      data += fragment.data as string
      if (fragment.done) break
    }
    expect(JSON.parse(data)).toEqual({ kind: 'response', id: 1, ok: true, value })
    expect(await h.peer.next()).toEqual({ kind: 'stopped' }); await h.server
    expect(h.bytes.at(-1)).toBe(0)
  } finally { release?.(); await h.dispose() }
})

it('keeps explicitly read-only mutation refusal and its original control ordering', async () => {
  const h = harness(async () => 'read', true)
  try {
    await handshake(h.peer)
    await h.peer.send({ kind: 'request', id: 1, method: 'agent.send', params: { message: 'x' } })
    expect(await h.peer.next()).toEqual({ kind: 'response', id: 1, ok: false, error: 'operation-read-only' })
    expect(h.service.request).not.toHaveBeenCalled()
    await h.stop()
  } finally { await h.dispose() }
})

it('waits for the actual final output callback before finishing stop', async () => {
  const h = harness()
  try {
    await handshake(h.peer); await tick()
    const original = h.output.write.bind(h.output)
    let finish!: () => void
    vi.spyOn(h.output, 'write').mockImplementation(((bytes: Uint8Array, callback: (error?: Error | null) => void) => {
      const message = JSON.parse(Buffer.from(bytes.subarray(4)).toString())
      if (message.kind === 'stopped') return original(bytes, error => { finish = () => callback(error) })
      return original(bytes, callback)
    }) as typeof h.output.write)
    let settled = false
    void h.server.finally(() => { settled = true }).catch(() => {})
    await h.peer.send({ kind: 'shutdown' })
    expect(await h.peer.next()).toEqual({ kind: 'stopped' }); await tick()
    expect(settled).toBe(false)
    finish(); await h.server; expect(settled).toBe(true)
  } finally { await h.dispose() }
})

it('keeps identity, real enum validation and unknown-method rejection', () => {
  const base = { kind: 'request', id: 1, method: 'agent.send', params: { message: 'hello', extension: true } }
  expect(parseAgentRequest(JSON.stringify(base))).toEqual({ ...base, params: { message: 'hello' } })
  expect(() => parseAgentRequest(JSON.stringify({ ...base, method: 'unknown' }))).toThrow()
  expect(() => parseAgentRequest('{"kind":"request","id":1,"id":2,"method":"control.status","params":null}')).toThrow()
  expect(() => parseAgentRequest(JSON.stringify({ kind: 'request', id: 1, method: 'permission.resolve', params: { requestId: 'r', resolution: 'allow-everything' } }))).toThrow()
})
