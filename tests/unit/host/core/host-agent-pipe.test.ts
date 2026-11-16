import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import type { openAgentService } from '../../../../src/host/agent-service'
import { AGENT_HELLO, parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

const paths = { userData: '/tmp/test-profile', sdkAgentDir: '/tmp/test-sdk', nodeExecutable: '/tmp/test-node', runtimeEntry: '/tmp/test-runtime' }
async function handshake(peer: ProfilePipePeer) {
  await peer.text(AGENT_HELLO)
  expect((await peer.next()).kind).toBe('desktop-hello')
  expect(await peer.next()).toMatchObject({ kind: 'desktop-selected', major: 1, minor: 0, families: ['agent', 'control'] })
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'] })
  expect((await peer.next()).kind).toBe('ready')
}

function maximumPreviewValue() {
  const chunk = (kind: string, data: Buffer) => {
    const out = Buffer.alloc(data.length + 12)
    out.writeUInt32BE(data.length); out.write(kind, 4); data.copy(out, 8)
    let crc = 0xffffffff
    for (const byte of out.subarray(4, -4)) {
      crc ^= byte
      for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0)
    }
    out.writeUInt32BE((crc ^ 0xffffffff) >>> 0, out.length - 4)
    return out
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(511); header.writeUInt32BE(43, 4); header[8] = 8; header[9] = 6
  const rawLength = 43 * (1 + 511 * 4), compressed = Buffer.alloc(rawLength + 16)
  compressed[0] = 0x78; compressed[1] = 0x01
  let cursor = 2
  for (const [index, length] of [65535, rawLength - 65535].entries()) {
    compressed[cursor] = index; compressed.writeUInt16LE(length, cursor + 1)
    compressed.writeUInt16LE(length ^ 0xffff, cursor + 3); cursor += 5 + length
  }
  compressed.writeUInt32BE(((rawLength % 65521) * 65536 + 1) >>> 0, cursor)
  const count = 1 + (96 * 1024 - 57 - compressed.length) / 12
  const chunks = Array.from({ length: count }, (_, i) => chunk('IDAT', compressed.subarray(
    Math.floor(i * compressed.length / count), Math.floor((i + 1) * compressed.length / count))))
  const png = Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', header), ...chunks, chunk('IEND', Buffer.alloc(0))])
  expect(png.length).toBe(96 * 1024)
  return {
    target: { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 },
    id: 'attachment-00000000-0000-4000-8000-000000000001',
    thumbnail: { mimeType: 'image/png', width: 511, height: 43, data: png.toString('base64') }
  }
}

it('carries a maximum 96 KiB derived preview through G1 and shuts down normally', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const value = maximumPreviewValue(), before = JSON.stringify(value)
  expect(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value }, 'attachments.preview')).toEqual({ kind: 'response', id: 1, ok: true, value })
  const service = { request: vi.fn(async () => value), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const open = vi.fn<typeof openAgentService>().mockResolvedValue(service as never)
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  await handshake(peer)
  await peer.send({ kind: 'request', id: 1, method: 'attachments.preview', params: { target: value.target, id: value.id } })
  expect(await peer.next()).toEqual({ kind: 'response', id: 1, ok: true, value })
  expect(JSON.stringify(value)).toBe(before)
  expect(service.retire).not.toHaveBeenCalled()
  await peer.send({ kind: 'shutdown' })
  expect(await peer.next()).toEqual({ kind: 'stopped' })
  await server
})

it.each(['event', 'other-response', 'malformed-preview'])(
  'retires on %s without granting a payload-controlled preview budget', async mode => {
    const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
    const value = maximumPreviewValue()
    let publish!: (channel: string, value: unknown) => void
    let release!: () => void, entered!: () => void
    const gate = new Promise<void>(resolve => { release = resolve })
    const shutdownEntered = new Promise<void>(resolve => { entered = resolve })
    const service = { request: vi.fn(async () => mode === 'malformed-preview'
      ? { ...value, thumbnail: { ...value.thumbnail, width: 513 } } : value), retire: vi.fn(),
    shutdown: vi.fn(async () => { entered(); await gate }) }
    const open = vi.fn<typeof openAgentService>().mockImplementation(async (_paths, sink) => { publish = sink; return service as never })
    const server = serveAgentPipe(input, output, paths, open)
    let settled = false
    void server.finally(() => { settled = true }).catch(() => {})
    await handshake(peer)
    // Ensure ready publication has settled before exercising event dispatch.
    await peer.send({ kind: 'request', id: 1, method: 'attachments.preview', params: { target: value.target, id: value.id } })
    if (mode !== 'malformed-preview') {
      expect(await peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true })
      if (mode === 'event') publish('attachments.preview', value)
      else await peer.send({ kind: 'request', id: 2, method: 'session.state', params: null })
    }
    await shutdownEntered
    expect(service.retire).toHaveBeenCalled()
    expect(settled).toBe(false)
    release()
    await expect(server).rejects.toThrow()
    expect(output.destroyed).toBe(true)
  })

it('keeps original attachment bytes off G1 without mutating the SDK payload', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const image = { type: 'image', mimeType: 'image/png', data: 'A'.repeat(2 * 1024 * 1024) }
  const payload = { events: [{ type: 'message_end', message: { role: 'user', content: [{ type: 'text', text: '' }, image], _pionLiveEntryId: 'real-fixture-entry' } }] }
  const service = { request: vi.fn(async () => payload), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const open = vi.fn<typeof openAgentService>().mockResolvedValue(service as never)
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  await handshake(peer)
  await peer.send({ kind: 'request', id: 1, method: 'session.state', params: null })
  expect(await peer.next()).toEqual({ kind: 'response', id: 1, ok: true, value: {
    events: [{ type: 'message_end', message: { role: 'user', content: [{ type: 'text', text: '' }, { type: 'image', mimeType: 'image/png' }], _pionLiveEntryId: 'real-fixture-entry' } }]
  } })
  expect(image.data.length).toBe(2 * 1024 * 1024)
  await peer.send({ kind: 'shutdown' })
  expect(await peer.next()).toEqual({ kind: 'stopped' })
  await server
})

it('keeps signed fractional reading offsets on the live pipe through normal shutdown', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const service = { request: vi.fn(async (req: { params: unknown }) => req.params), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const open = vi.fn<typeof openAgentService>().mockResolvedValue(service as never)
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  await handshake(peer)
  let id = 0
  for (const offset of [17.25, -9.125, 1e-7, 0]) {
    const params = { target: { cwd: '/project', sessionPath: '/sdk/a.jsonl', selectionRevision: 1 },
      position: { entryId: 'real-user-fixture', offset, follow: false } }
    await peer.send({ kind: 'request', id: ++id, method: 'reading.set', params })
    expect(await peer.next()).toEqual({ kind: 'response', id, ok: true, value: params })
  }
  await peer.send({ kind: 'shutdown' })
  expect(await peer.next()).toEqual({ kind: 'stopped' })
  await server
  expect(service.request).toHaveBeenCalledTimes(4)
})

it.each(['1.0', '1e0', '-1', '9007199254740993'])(
  'keeps request identity canonical with a fractional offset (%s)', (id) => {
    expect(() => parseAgentRequest(`{"kind":"request","id":${id},"method":"reading.set","params":{"target":{"cwd":"/p","sessionPath":"/s","selectionRevision":1},"position":{"entryId":"u","offset":1.25,"follow":false}}}`)).toThrow()
  })

it.each(['-0', '-0.0', '1e309', '10000001'])(
  'rejects invalid reading offset literals (%s)', (offset) => {
    expect(() => parseAgentRequest(`{"kind":"request","id":1,"method":"reading.set","params":{"target":{"cwd":"/p","sessionPath":"/s","selectionRevision":1},"position":{"entryId":"u","offset":${offset},"follow":false}}}`)).toThrow()
  })

it('accepts a reply while a send is pending and drains actual operations on shutdown', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  let resolveSend!: (value: unknown) => void
  const send = new Promise<unknown>(resolve => { resolveSend = resolve })
  const request = vi.fn((req: { method: string }) => req.method === 'agent.send' ? send : Promise.resolve('answered'))
  const service = { request, retire: vi.fn(), shutdown: vi.fn(async () => { await send }) }
  const open = vi.fn<typeof openAgentService>().mockResolvedValue(service as never)
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  await handshake(peer)
  await peer.send({ kind: 'request', id: 1, method: 'agent.send', params: { message: 'hello' } })
  await peer.send({ kind: 'request', id: 2, method: 'permission.resolve', params: { requestId: 'req', resolution: 'deny' } })
  expect(await peer.next()).toMatchObject({ kind: 'response', id: 2, ok: true, value: 'answered' })
  await peer.send({ kind: 'shutdown' })
  await new Promise(resolve => setImmediate(resolve))
  expect(service.retire).toHaveBeenCalled()
  expect(service.shutdown).toHaveBeenCalled()
  resolveSend('late')
  expect(await peer.next()).toEqual({ kind: 'stopped' })
  await server
})

it('reserves request capacity for permission replies without queueing behind ordinary calls', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  let finish!: () => void, markRetired!: () => void
  const pending = new Promise<void>(resolve => { finish = resolve })
  const retired = new Promise<void>(resolve => { markRetired = resolve })
  const service = { request: vi.fn((req: { method: string }) => req.method === 'permission.resolve' ? Promise.resolve('denied') : pending),
    retire: vi.fn(() => markRetired()), shutdown: vi.fn(async () => { await pending }) }
  const open = vi.fn<typeof openAgentService>().mockResolvedValue(service as never)
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  await handshake(peer)
  for (let id = 1; id <= 29; id++) await peer.send({ kind: 'request', id, method: 'agent.send', params: { message: 'x' } })
  await peer.send({ kind: 'request', id: 30, method: 'permission.resolve', params: { requestId: 'req', resolution: 'deny' } })
  expect(await peer.next()).toMatchObject({ kind: 'response', id: 29, ok: false, error: 'operation-busy' })
  expect(await peer.next()).toMatchObject({ kind: 'response', id: 30, ok: true, value: 'denied' })
  await peer.send({ kind: 'shutdown' })
  await retired
  finish()
  expect(await peer.next()).toEqual({ kind: 'stopped' })
  await server
})

it('rejects a wrong acknowledgement before opening a service', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const open = vi.fn<typeof openAgentService>()
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  await peer.text(AGENT_HELLO); await peer.next(); await peer.next()
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 1, families: ['agent', 'control'] })
  await expect(server).rejects.toThrow('acknowledgement')
  expect(open).not.toHaveBeenCalled()
})

it.each([
  '{"kind":"request","id":1,"id":2,"method":"control.status","params":null}',
  '{"kind":"request","id":1,"method":"agent.send","params":{"message":"x","owner":1}}',
  '{"kind":"request","id":1,"method":"permission.resolve","params":{"requestId":"x","resolution":"yes"}}',
  '{"kind":"request","id":1,"method":"permission.policy.set","params":{"cwd":"/x","updates":{"shell":"yes"}}}',
  '{"kind":"request","id":1,"method":"project.trust.get","params":{"cwd":"/x","trusted":true}}',
  '{"kind":"request","id":1,"method":"project.trust.set","params":{"cwd":"/x","trusted":"true"}}',
  '{"kind":"request","id":1,"method":"project.trust.set","params":{"cwd":"/x","trusted":true,"extra":1}}',
  '{"kind":"request","id":1,"method":"question.resolve","params":{"requestId":"x","response":{"value":"a","cancelled":true}}}',
  '{"kind":"request","id":1,"method":"question.settings.get","params":{}}',
  '{"kind":"request","id":1,"method":"question.settings.set","params":{}}',
  '{"kind":"request","id":1,"method":"question.settings.set","params":{"timeoutMinutes":301}}',
  '{"kind":"request","id":1,"method":"question.settings.set","params":{"timeoutMinutes":10,"extra":true}}',
  '{"kind":"request","id":1,"method":"unknown","params":null}'
])('rejects non-whitelisted input', input => expect(() => parseAgentRequest(input)).toThrow())

it('accepts explicit project trust decisions including reset', () => {
  for (const trusted of [true, false, null]) {
    expect(parseAgentRequest(JSON.stringify({ kind: 'request', id: 1, method: 'project.trust.set', params: { cwd: '/x', trusted } })).params)
      .toEqual({ cwd: '/x', trusted })
  }
  expect(parseAgentRequest(JSON.stringify({ kind: 'request', id: 2, method: 'project.trust.get', params: { cwd: '/x' } })).params)
    .toEqual({ cwd: '/x' })
})

it('accepts only the complete shared question settings schema', () => {
  for (const timeoutMinutes of [null, 1, 300]) {
    expect(parseAgentRequest(JSON.stringify({ kind: 'request', id: 1, method: 'question.settings.set', params: { timeoutMinutes } })).params)
      .toEqual({ timeoutMinutes })
  }
})

it('retires rather than buffering unlimited event output', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  let publish!: (channel: string, value: unknown) => void
  const service = { request: vi.fn(async () => null), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const open = vi.fn<typeof openAgentService>().mockImplementation(async (_paths, sink) => { publish = sink; return service as never })
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  await handshake(peer)
  // The peer observes ready before the server's write callback may settle.
  await peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
  expect(await peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true })
  for (let n = 0; n < 6; n++) publish('event', 'x'.repeat(900_000))
  await expect(server).rejects.toThrow()
  expect(service.retire).toHaveBeenCalled()
  expect(service.shutdown).toHaveBeenCalled()
})

it('retires on overflow with a real write pending and drains the service before returning', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  let publish!: (channel: string, value: unknown) => void
  let release!: () => void, shutdownEntered!: () => void
  const gate = new Promise<void>(resolve => { release = resolve })
  const entered = new Promise<void>(resolve => { shutdownEntered = resolve })
  const service = { request: vi.fn(async () => null), retire: vi.fn(),
    shutdown: vi.fn(async () => { shutdownEntered(); await gate }) }
  const open = vi.fn<typeof openAgentService>().mockImplementation(async (_paths, sink) => { publish = sink; return service as never })
  const server = serveAgentPipe(input, output, paths, open)
  let settled = false
  void server.finally(() => { settled = true }).catch(() => {})
  await handshake(peer)
  await peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
  expect(await peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true })
  output.cork()
  publish('event', 'pending')
  await new Promise(resolve => setImmediate(resolve))
  expect(output.writableLength).toBeGreaterThan(0)
  for (let n = 0; n < 6; n++) publish('event', 'x'.repeat(900_000))
  await entered
  expect(service.retire).toHaveBeenCalled()
  expect(settled).toBe(false)
  output.uncork()
  expect(await peer.next()).toMatchObject({ kind: 'event', value: 'pending' })
  await new Promise(resolve => setImmediate(resolve))
  expect(settled).toBe(false)
  release()
  await expect(server).rejects.toThrow()
})

it('waits for the actual output callback and service shutdown before acknowledging stop', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  let publish!: (channel: string, value: unknown) => void
  let release!: () => void, shutdownEntered!: () => void
  const gate = new Promise<void>(resolve => { release = resolve })
  const entered = new Promise<void>(resolve => { shutdownEntered = resolve })
  const service = { request: vi.fn(async () => null), retire: vi.fn(),
    shutdown: vi.fn(async () => { shutdownEntered(); await gate }) }
  const open = vi.fn<typeof openAgentService>().mockImplementation(async (_paths, sink) => { publish = sink; return service as never })
  const server = serveAgentPipe(input, output, paths, open)
  let settled = false
  void server.finally(() => { settled = true }).catch(() => {})
  await handshake(peer)
  await peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
  expect(await peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true })
  output.cork()
  publish('event', 'pending')
  await new Promise(resolve => setImmediate(resolve))
  await peer.send({ kind: 'shutdown' })
  await entered
  expect(service.retire).toHaveBeenCalled()
  expect(settled).toBe(false)
  release()
  await new Promise(resolve => setImmediate(resolve))
  expect(settled).toBe(false)
  output.uncork()
  expect(await peer.next()).toMatchObject({ kind: 'event', value: 'pending' })
  expect(await peer.next()).toEqual({ kind: 'stopped' })
  await server
})

it('rejects a malformed negotiated frame without opening a service', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const open = vi.fn<typeof openAgentService>()
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  await peer.send({ kind: 'desktop-hello', bootstrap: 1, versions: [{ major: 99, minor: 0, supported: ['agent', 'control'], required: ['agent', 'control'] }] })
  await expect(server).rejects.toThrow('Negotiation failed')
  expect(open).not.toHaveBeenCalled()
})
