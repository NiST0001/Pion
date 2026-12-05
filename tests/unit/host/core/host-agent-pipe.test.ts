import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { NativeHistoryReader, type NativeHistoryPageParams, type NativeHistoryPageResponse, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'
import { NATIVE_USER_IMAGES } from '../../../../src/shared/desktop-protocol/native-user-images'
import { openAgentService } from '../../../../src/host/agent-service'
import { sessionDiscoveryDirectory } from '../../../../src/main/agent/session-discovery'
import { IPC_EVENTS } from '../../../../src/shared/ipc'
import { AGENT_HELLO, parseAgentRequest, type AgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { defaultDockLayout } from '../../../../src/shared/native-layout-migration'
import { NativeDisplaySettingsStore } from '../../../../src/host/native/system/display-settings'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

const paths = { userData: '/tmp/test-profile', sdkAgentDir: '/tmp/test-sdk', nodeExecutable: '/tmp/test-node', runtimeEntry: '/tmp/test-runtime' }
async function handshake(peer: ProfilePipePeer) {
  await peer.text(AGENT_HELLO)
  expect((await peer.next()).kind).toBe('desktop-hello')
  expect(await peer.next()).toMatchObject({ kind: 'desktop-selected', major: 1, minor: 0, families: ['agent', 'control'] })
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'] })
  expect((await peer.next()).kind).toBe('ready')
}

const startTarget = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }

it('parses conversation.start only for a draft and an explicit mode', () => {
  const request = (params: unknown) => ({ kind: 'request', id: 1, method: 'conversation.start', params })
  for (const mode of ['build', 'plan']) {
    const value = request({ target: startTarget, mode })
    expect(parseAgentRequest(JSON.stringify(value))).toEqual(value)
  }
  for (const params of [
    { target: startTarget },
    { target: startTarget, mode: 'auto' },
    { target: startTarget, mode: 'build', message: '' },
    { target: { ...startTarget, sessionPath: '/sdk/s.jsonl', sessionId: 's' }, mode: 'plan' },
    { target: { ...startTarget, sessionId: 's' }, mode: 'plan' },
    { target: { ...startTarget, draftId: 'draft' }, mode: 'plan' }
  ]) expect(() => parseAgentRequest(JSON.stringify(request(params)))).toThrow()
})

it.each([false, true])('routes conversation.start only on an interactive pipe (readOnly=%s)', async readOnly => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const request = { kind: 'request', id: 1, method: 'conversation.start', params: { target: startTarget, mode: 'plan' } }
  const value = { phase: 'accepted', target: startTarget, info: { sessionId: 'new', isStreaming: false, messageCount: 0 } }
  const service = { request: vi.fn(async () => value), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const server = serveAgentPipe(input, output, { ...paths, readOnly }, async () => service as never)
  void server.catch(() => {})
  try {
    await handshake(peer)
    await peer.send(request)
    if (readOnly) {
      expect(await peer.next()).toEqual({ kind: 'response', id: 1, ok: false, error: 'operation-read-only' })
      expect(service.request).not.toHaveBeenCalled()
    } else {
      expect(await peer.next()).toEqual({ kind: 'response', id: 1, ok: true, value })
      expect(service.request).toHaveBeenCalledExactlyOnceWith(request)
    }
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
  } finally {
    input.destroy(); output.destroy(); await server.catch(() => {})
  }
})

it('carries Chinese historical titles and scalar-safe previews from SDK JSONL through session.list', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-utf8-list-'))
  const sdkAgentDir = join(root, 'sdk'), cwd = join(root, 'project')
  const directory = sessionDiscoveryDirectory(cwd, sdkAgentDir)
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const timestamp = '2025-01-01T00:00:00.000Z'
  const chinese = '请检查这个场景🙂'
  const boundary = '中'.repeat(119) + '🙂'
  const text = (value: string) => ({ type: 'text', text: value })
  const fixture = (id: string, content: unknown, ...extra: object[]) => writeFile(join(directory, `${id}.jsonl`), [
    { type: 'session', id, version: 3, cwd, timestamp, extra: 'PRIVATE HEADER' },
    { type: 'message', id: 'u', parentId: null, timestamp, message: { role: 'user', content, timestamp: Date.parse(timestamp) } },
    { type: 'message', id: 'a', parentId: 'u', timestamp, message: { role: 'assistant', content: [{ type: 'thinking', thinking: 'PRIVATE REASONING' }] } },
    ...extra
  ].map(row => JSON.stringify(row)).join('\n') + '\n')
  let server: Promise<void> | undefined
  let raw: unknown
  try {
    await mkdir(directory, { recursive: true })
    const name = (id: string, parentId: string, name: string) => ({ type: 'session_info', id, parentId, timestamp, name })
    await fixture('named', chinese, name('old', 'a', '旧标题'), name('n', 'old', '  BlenderMCP 中文🙂  '))
    await fixture('unnamed', [{ type: 'thinking', thinking: 'PRIVATE USER BLOCK' }, text(chinese)])
    await fixture('boundary', [text(boundary + '尾')], name('old', 'a', '旧标题'), name('n', 'old', '  '))
    const { SessionManager } = await import('@earendil-works/pi-coding-agent')
    const sdk = await SessionManager.list(cwd, directory)
    expect(sdk.find(row => row.id === 'unnamed')?.firstMessage).toBe(chinese)
    expect(sdk.find(row => row.id === 'boundary')?.firstMessage.slice(0, 120)).toMatch(/[\uD800-\uDBFF]$/u)
    server = serveAgentPipe(input, output, { userData: join(root, 'profile'), sdkAgentDir,
      runtimeEntry: join(root, 'unused-runtime'), nodeExecutable: join(root, 'unused-node'), readOnly: true }, async (paths, publish) => {
      const service = await openAgentService(paths, publish)
      return { ...service, request: async request => {
        const value = await service.request(request)
        if (request.method === 'session.list') raw = value
        return value
      } }
    })
    void server.catch(() => {})
    await handshake(peer)
    for (const id of [1, 2]) {
      await peer.send({ kind: 'request', id, method: 'session.list', params: { cwd } })
      let frame = await peer.next()
      while (frame.kind === 'event') frame = await peer.next()
      expect(frame).toMatchObject({ kind: 'response', id, ok: true })
      expect(frame.value).toEqual(JSON.parse(JSON.stringify(raw)))
      expect(frame.value).toEqual(expect.arrayContaining([
        expect.objectContaining({ id: 'named', name: 'BlenderMCP 中文🙂', preview: chinese }),
        expect.objectContaining({ id: 'unnamed', preview: chinese, sidebarRevision: 1 }),
        expect.objectContaining({ id: 'boundary', preview: boundary })
      ]))
      for (const row of frame.value as { id: string }[]) {
        if (row.id !== 'named') expect(row).not.toHaveProperty('name')
      }
      expect(JSON.stringify(frame)).not.toMatch(/PRIVATE|firstMessage|allMessagesText/)
    }
    await peer.send({ kind: 'shutdown' })
    let stopped = await peer.next()
    while (stopped.kind === 'event') stopped = await peer.next()
    expect(stopped.kind).toBe('stopped')
    await server
  } finally {
    input.destroy(); output.destroy(); await server?.catch(() => {})
    await rm(root, { recursive: true, force: true })
  }
})

it('projects explicit row fields on native session-list responses and updates', () => {
  const clean = { path: '/sdk/session.jsonl', id: 'id', projectCwd: '/work', preview: '中文🙂', sidebarRevision: 2, totalTokens: 100 }
  const raw = { ...clean, firstMessage: 'arbitrary', allMessagesText: 'arbitrary', reasoning: 'private', extras: { text: 'private' } }
  const reply = { kind: 'response', id: 1, ok: true, value: [raw] }
  const push = { kind: 'event', sequence: 1, channel: IPC_EVENTS.AgentSessions, value: [raw] }
  expect(nativeDisplayPayload(reply, 'session.list')).toEqual({ ...reply, value: [clean] })
  expect(nativeDisplayPayload(push)).toEqual({ ...push, value: [clean] })
})

it('applies the handshake deadline only before acceptance, not to profile loading', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input)
  const service = { request: vi.fn(), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  let entered!: () => void, initialized!: () => void
  const opening = new Promise<void>(resolve => { entered = resolve })
  const pending = new Promise<void>(resolve => { initialized = resolve })
  const open = vi.fn<typeof openAgentService>().mockImplementation(async () => {
    entered(); await pending
    return service as never
  })
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  try {
    const ready = handshake(peer)
    void ready.catch(() => {})
    await opening
    await vi.advanceTimersByTimeAsync(5001)
    expect(input.destroyed).toBe(false)
    initialized()
    await ready
    await peer.send({ kind: 'shutdown' })
    expect((await peer.next()).kind).toBe('stopped')
    await server
  } finally {
    initialized(); input.destroy(); output.destroy()
    await server.catch(() => {})
    vi.useRealTimers()
  }
})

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

it('round-trips a retained fractional dock edit and its CAS witness through G1', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'pion-dock-wire-'))
  const store = new NativeDisplaySettingsStore(join(dir, 'display.json'))
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const owned = async () => {}, live = () => {}
  const service = { request: async (request: AgentRequest) => request.method === 'display.read'
    ? store.read(JSON.stringify(request.params), owned) : store.setLayout(request.params, owned, live),
  retire: vi.fn(), shutdown: () => store.shutdown() }
  const server = serveAgentPipe(input, output, paths, vi.fn<typeof openAgentService>().mockResolvedValue(service as never))
  void server.catch(() => {})
  try {
    await handshake(peer)
    const read = async (id: number) => {
      await peer.send({ kind: 'request', id, method: 'display.read', params: {} })
      const reply = await peer.next()
      expect(reply).toMatchObject({ kind: 'response', id, ok: true })
      const { layout, visibility } = reply.value as Awaited<ReturnType<typeof store.read>>
      return { layout, visibility }
    }
    const set = async (id: number, expected: Awaited<ReturnType<typeof read>>, next: typeof expected) => {
      await peer.send({ kind: 'request', id, method: 'display.layout.set', params: { expected, next } })
      expect(await peer.next()).toEqual({ kind: 'response', id, ok: true, value: { version: 1, ...next } })
    }
    const layout = defaultDockLayout()
    const next = { layout, visibility: { projects: true, chat: true, review: true, terminal: false, gitCommitTree: false } }
    await set(2, await read(1), next)
    const expected = await read(3)
    expect(expected).toEqual(next)
    if (layout.root.type !== 'split') throw new Error('Missing split')
    // Exact f64 representation of a possible Rust f32 divider position.
    const resized = { ...next, layout: { ...layout, root: { ...layout.root, ratio: 0.09007222205400467 } } }
    await set(4, expected, resized)
    expect(await read(5)).toEqual(resized)
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
  } catch (error) {
    if (output.destroyed) await server
    throw error
  } finally {
    input.destroy()
    await server.catch(() => {})
    await rm(dir, { recursive: true, force: true })
  }
})

const dockRequest = JSON.stringify({ kind: 'request', id: 1, method: 'display.layout.set', params: {
  expected: { layout: null, visibility: {} }, next: { layout: defaultDockLayout(),
    visibility: { projects: true, chat: true, review: true, terminal: false, gitCommitTree: false } }
} })
it.each([
  dockRequest.replace(/"ratio":[\d.]+/, '"ratio":"0.5"'),
  dockRequest.replace(/"ratio":[\d.]+/, '"ratio":0.95'),
  dockRequest.replace(/"ratio":[\d.]+/, '"ratio":0.5,"ratio":0.6'),
  dockRequest.replace('"version":3', '"version":3e0'),
  dockRequest.replace('"chat":true', '"chat":false'),
  dockRequest.replace('"id":1', '"id":1.5'),
  '{"kind":"request","id":1,"method":"verification.start","params":{"cwd":"/fixture","options":{"repairAttempt":1.5}}}',
  '{"kind":"request","id":1,"method":"verification.start","params":{"cwd":"/fixture","options":{"repairAttempt":1.0}}}'
])('retires G1 before dispatch on malformed layout or unrelated numeric token %#', async text => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const service = { request: vi.fn(), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const server = serveAgentPipe(input, output, paths, vi.fn<typeof openAgentService>().mockResolvedValue(service as never))
  void server.catch(() => {})
  await handshake(peer)
  await peer.text(text)
  await expect(server).rejects.toThrow(/Invalid agent (request|parameters)/)
  expect(service.request).not.toHaveBeenCalled()
  expect(service.retire).toHaveBeenCalled()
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

it('separates fixed-history output pressure from selection loss at the actual queued write', async () => {
  const target = { cwd: '/project', sessionPath: '/sdk/s.jsonl', sessionId: 's', selectionRevision: 1 }
  const timestamp = '2026-01-01T00:00:00.000Z'
  const png = await encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.of(1, 2, 3, 255) }, 0)
  const branch = ['u1', 'u2'].map((id, i) => ({ type: 'message', id, parentId: i ? 'u1' : null, timestamp,
    message: { role: 'user', timestamp: Date.parse(timestamp), content: [{ type: 'text', text: id },
      { type: 'image', mimeType: 'image/png', data: Buffer.from(png).toString('base64') }] } })) as NativeHistorySourceSnapshot['branch']
  const header = { type: 'session' as const, id: 's', cwd: target.cwd, timestamp, version: 3 }
  const reader = new NativeHistoryReader('/unused', async () => ({ sessionId: 's', entries: [header, ...branch],
    branch, leafId: 'u2', sourceRevision: 'same' }))
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  let publish!: (channel: string, value: unknown) => void
  let selection = { live: true }
  let beforeReply: ((value: NativeHistoryPageResponse) => void) | undefined
  const service = { request: async (request: AgentRequest) => {
    const original = selection
    const value = await reader.page(request.params as NativeHistoryPageParams, () => {}, {
      assertSelected: () => { if (!original.live) throw new Error('closed') }
    }) as NativeHistoryPageResponse
    beforeReply?.(value)
    return value
  }, retire: () => reader.retire(), shutdown: () => reader.shutdown() }
  const server = serveAgentPipe(input, output, paths, async (_paths, sink) => { publish = sink; return service as never })
  void server.catch(() => {})
  let id = 0
  const params = { target, limit: 2, before: null, sourceRevision: null }
  const root = (baseRevision: string | null) => ({ ...params, transfer: { snapshotId: null, offset: 0, baseRevision } })
  const send = (params: NativeHistoryPageParams) => peer.send({ kind: 'request', id: ++id, method: 'session.history.page', params })
  const queued = async (params: NativeHistoryPageParams, fill: (page: NativeHistoryPageResponse) => void, waiting?: () => void) => {
    output.cork()
    const enqueued = new Promise<void>((resolve, reject) => { beforeReply = page => {
      try { fill(page); setImmediate(resolve) } catch (error) { reject(error) }
    } })
    await send(params); await enqueued // reply/enqueue microtasks ran behind the corked first write
    beforeReply = undefined
    waiting?.(); output.uncork()
    let frame = await peer.next()
    while (frame.kind === 'event') frame = await peer.next()
    expect(frame.id).toBe(id)
    return frame
  }
  try {
    await handshake(peer)
    const stripped = await queued({ ...root(null), limit: 1 }, page => {
      // Leave exactly the stripped frame's reservation. Eight bounded events
      // fill the rest, using six encoded bytes per NUL in ordinary text slots.
      const reply = { kind: 'response', id, ok: true, value: page }
      let remaining = 4 * AGENT_FRAME_BYTES - 4 - Buffer.byteLength(JSON.stringify(nativeDisplayPayload(reply, 'session.history.page', false)))
      for (let sequence = 1; sequence <= 8; sequence++) {
        const size = Math.floor(remaining / (9 - sequence))
        const value = { text: '', body: '' }
        const n = size - 4 - Buffer.byteLength(JSON.stringify({ kind: 'event', sequence, channel: 'fill', value }))
        value.text = '\0'.repeat(60 * 1024)
        value.body = '\0'.repeat(Math.floor(n / 6) - value.text.length) + 'x'.repeat(n % 6)
        publish('fill', value); remaining -= size
      }
    })
    expect(stripped).toMatchObject({ ok: true, value: { page: { entries: [{ message: { content: [{ type: 'text', text: 'u1' }] } }] } } })
    expect(JSON.stringify(stripped)).not.toContain(NATIVE_USER_IMAGES)
    const first = stripped.value as NativeHistoryPageResponse
    await send({ ...params, sourceRevision: 'same', transfer: { snapshotId: first.transfer!.snapshotId, offset: 1, baseRevision: null } })
    expect(await peer.next()).toMatchObject({ ok: true, value: { transfer: { done: true } } })
    await send(root('same'))
    const full = await peer.next()
    expect(full).toMatchObject({ ok: true, value: { transfer: { prefix: 0, next: 2, done: true } } })
    expect(full).toMatchObject({ value: { page: { entries: ['u1', 'u2'].map(id => ({ id, message: {
      [NATIVE_USER_IMAGES]: { items: [{ thumbnail: { mimeType: 'image/png', width: 1, height: 1 } }] }
    } })) } } })

    const old = selection
    selection = { live: true }
    const revoked = await queued(root('same'), page => {
      expect(page.page.entries).toEqual([])
      expect(page.transfer!.prefix).toBe(2)
      publish('hold', null)
    }, () => { old.live = false })
    expect(revoked).toEqual({ kind: 'response', id, ok: false, error: 'operation-failed' })
    await send(root('same'))
    expect(await peer.next()).toMatchObject({ ok: true, value: { transfer: { prefix: 0, baseRevision: null } } })
    // The same retirement on a legacy selected page still publishes its text.
    const legacy = await queued(params, () => publish('hold', null), () => { selection.live = false })
    expect(legacy).toMatchObject({ ok: true, value: { page: { start: 0, end: 2 } } })
    expect(JSON.stringify(legacy)).not.toContain(NATIVE_USER_IMAGES)
    await peer.send({ kind: 'shutdown' }); expect(await peer.next()).toEqual({ kind: 'stopped' }); await server
  } finally {
    output.uncork(); input.destroy(); output.destroy(); await server.catch(() => {})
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
