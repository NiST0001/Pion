import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, AGENT_OUTPUT_DATA_BYTES, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { NativeHistoryReader, type NativeHistoryIndexParams, type NativeHistoryPageParams, type NativeHistoryPageResponse, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { HistoryPublication, historyPublications } from '../../../../src/host/native/conversation/history-transfer'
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
      else await peer.send({ kind: 'request', id: 2, method: 'control.status', params: null })
    }
    await shutdownEntered
    expect(service.retire).toHaveBeenCalled()
    expect(settled).toBe(false)
    release()
    await expect(server).rejects.toThrow()
    expect(output.destroyed).toBe(true)
  })

it('marks omitted State replay without retrying the read or retiring the pipe', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const snapshot = { backendId: 'owned', revision: 80, cwd: '/project', sessionPath: '/sdk/a.jsonl', truncated: false }
  const events = Array.from({ length: 80 }, (_, i) => ({ type: 'tool_execution_start', toolCallId: `${i}-${'x'.repeat(500)}`, toolName: 'shell' }))
  const info = { sessionId: 'a', sessionFile: snapshot.sessionPath, modelId: 'model', thinkingLevel: 'high', isStreaming: true,
    nativeControls: { active: true, selected: { provider: 'test', id: 'model', transport: 'api' }, thinking: 'high' } }
  const largeReplay = { ...info, liveState: { ...snapshot, events } }
  const full = { ...info, liveState: { ...snapshot, events: events.slice(0, 1) } }
  const service = { request: vi.fn()
    .mockResolvedValueOnce(largeReplay)
    .mockResolvedValueOnce({ ...largeReplay, nativeControls: { ...info.nativeControls, oversized: 'x'.repeat(40 * 1024) } })
    .mockResolvedValueOnce(full), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const server = serveAgentPipe(input, output, { ...paths, readOnly: false }, async () => service as never)
  void server.catch(() => {})
  try {
    await handshake(peer)
    const requests = [1, 2, 3].map(id => ({ kind: 'request', id, method: 'session.state', params: null }))
    await peer.send(requests[0])
    expect(await peer.next()).toEqual({ kind: 'response', id: 1, ok: true, value: {
      ...info, liveState: { ...snapshot, events: [], truncated: true, _pionReplayOmitted: true }
    } })
    await peer.send(requests[1])
    expect(await peer.next()).toEqual({ kind: 'response', id: 2, ok: false, error: 'operation-failed' })
    await peer.send(requests[2])
    expect(await peer.next()).toEqual({ kind: 'response', id: 3, ok: true, value: full })
    expect(service.request.mock.calls).toEqual(requests.map(request => [request]))
    expect(largeReplay.liveState).toEqual({ ...snapshot, events })
    expect(service.retire).not.toHaveBeenCalled()
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
  } finally {
    input.destroy(); output.destroy(); await server.catch(() => {})
  }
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

it('reports an undispatched Select at 28 ordinary slots and reserves four more for approvals', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  let finish!: () => void, approve!: (value: string) => void, markRetired!: () => void
  const pending = new Promise<void>(resolve => { finish = resolve })
  const approvals = new Promise<string>(resolve => { approve = resolve })
  const retired = new Promise<void>(resolve => { markRetired = resolve })
  const service = { request: vi.fn((req: AgentRequest) => req.method === 'permission.resolve' ? approvals : pending),
    retire: vi.fn(() => markRetired()), shutdown: vi.fn(async () => { await pending }) }
  const server = serveAgentPipe(input, output, paths, async () => service as never)
  void server.catch(() => {})
  try {
    await handshake(peer)
    for (let id = 1; id <= 28; id++) await peer.send({ kind: 'request', id, method: 'agent.send', params: { message: 'x' } })
    await peer.send({ kind: 'request', id: 29, method: 'conversation.select', params: { target: startTarget } })
    for (let id = 30; id <= 34; id++) {
      await peer.send({ kind: 'request', id, method: 'permission.resolve', params: { requestId: `req-${id}`, resolution: 'deny' } })
    }
    for (const id of [29, 34]) expect(await peer.next()).toEqual({ kind: 'response', id, ok: false, error: 'operation-busy' })
    expect(service.request.mock.calls.map(([request]) => request.id)).toEqual([...Array.from({ length: 28 }, (_, i) => i + 1), 30, 31, 32, 33])
    approve('denied')
    for (const id of [30, 31, 32, 33]) expect(await peer.next()).toEqual({ kind: 'response', id, ok: true, value: 'denied' })
    await peer.send({ kind: 'shutdown' })
    await retired
    finish()
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
  } finally {
    finish(); approve('denied'); input.destroy(); output.destroy(); await server.catch(() => {})
  }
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

const framedBytes = (frame: unknown) => Buffer.byteLength(JSON.stringify(frame)) + 4
const lastBytes = (samples: number[]) => samples[samples.length - 1]

// Eight projected events with exact total framed bytes, including their four-byte headers.
function fillOutput(publish: (channel: string, value: unknown) => void, bytes: number, firstSequence = 1) {
  for (let index = 0; index < 8; index++) {
    const sequence = firstSequence + index
    const size = Math.floor(bytes / (8 - index))
    const value = { text: '', body: '' }
    const n = size - framedBytes({ kind: 'event', sequence, channel: IPC_EVENTS.AgentEvent, value })
    value.text = '\0'.repeat(Math.floor(n / 12))
    value.body = '\0'.repeat(Math.floor(n / 6) - value.text.length) + 'x'.repeat(n % 6)
    publish(IPC_EVENTS.AgentEvent, value); bytes -= size
  }
}

it('fits 28 ordinary failures, four approval failures, one refusal and stopped within 4 MiB', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const service = { request: vi.fn(async (_request: AgentRequest) => {
    throw Object.assign(new Error('Fixture clipboard close unknown'), { closeUnknown: true })
  }), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  let publish!: (channel: string, value: unknown) => void
  const held: number[] = []
  const server = serveAgentPipe(input, output, paths, async (_paths, sink) => { publish = sink; return service as never }, bytes => held.push(bytes))
  void server.catch(() => {})
  try {
    await handshake(peer)
    await new Promise(resolve => setImmediate(resolve))
    output.cork()
    fillOutput(publish, AGENT_OUTPUT_DATA_BYTES)
    const replies = []
    for (let index = 0; index < 33; index++) {
      const id = Number.MAX_SAFE_INTEGER - 32 + index
      const request = index < 28 ? { method: 'attachments.importClipboard', params: { target: startTarget,
        transfer: { nonce: 'a'.repeat(32), sequence: 1, mimeType: 'image/png', byteLength: 1, identity: '1:1' } } }
        : index === 28 ? { method: 'conversation.select', params: { target: startTarget } }
          : { method: 'permission.resolve', params: { requestId: 'req', resolution: 'deny' } }
      await peer.send({ kind: 'request', id, ...request })
      replies.push({ kind: 'response', id, ok: false,
        error: index < 28 ? 'operation-close-unknown' : index === 28 ? 'operation-busy' : 'operation-failed' })
    }
    await new Promise(resolve => setImmediate(resolve))
    expect(service.request).toHaveBeenCalledTimes(32)
    expect(service.retire).not.toHaveBeenCalled()
    expect(lastBytes(held)).toBe(AGENT_OUTPUT_DATA_BYTES + replies.reduce((bytes, reply) => bytes + framedBytes(reply), 0))
    await peer.send({ kind: 'shutdown' })
    await new Promise(resolve => setImmediate(resolve))
    const stopped = { kind: 'stopped' }
    expect(lastBytes(held)).toBe(AGENT_OUTPUT_DATA_BYTES + [...replies, stopped].reduce((bytes, reply) => bytes + framedBytes(reply), 0))
    expect(Math.max(...held)).toBeLessThanOrEqual(4 * AGENT_FRAME_BYTES)
    output.uncork()
    for (let sequence = 1; sequence <= 8; sequence++) expect(await peer.next()).toMatchObject({ kind: 'event', sequence })
    for (const reply of [...replies, stopped]) expect(await peer.next()).toEqual(reply)
    await server
    expect(lastBytes(held)).toBe(0)
  } finally {
    output.uncork(); input.destroy(); output.destroy(); await server.catch(() => {})
  }
})

it.each(['stop', 'eof'] as const)('seals shutdown around a parsed refusal still waiting for its slot (%s)', async mode => {
  const input = new PassThrough()
  let holdWrites = false
  let writeDone: (() => void) | undefined
  const output = new PassThrough({ transform(chunk, _encoding, callback) {
    this.push(chunk) // The peer sees the bytes while the Writable callback is still pending.
    if (holdWrites) writeDone = callback
    else callback()
  } })
  const finishWrite = () => {
    const done = writeDone
    if (!done) throw new Error('Expected a pending write')
    writeDone = undefined; done()
  }
  const peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const tick = () => new Promise(resolve => setImmediate(resolve))
  let finishService!: () => void
  const pending = new Promise<void>(resolve => { finishService = resolve })
  const service = { request: vi.fn(() => pending), retire: vi.fn(), notifyNativeDocumentClosed: vi.fn(), shutdown: vi.fn(() => pending) }
  let publish!: (channel: string, value: unknown) => void
  const held: number[] = []
  const server = serveAgentPipe(input, output, { ...paths, readOnly: false }, async (_paths, sink) => { publish = sink; return service as never }, bytes => held.push(bytes))
  void server.catch(() => {})
  const send = (id: number) => peer.send({ kind: 'request', id, method: 'agent.send', params: { message: 'x' } })
  try {
    await handshake(peer); await tick()
    holdWrites = true
    const value = { text: '\0'.repeat(50 * 1024), body: '\0'.repeat(50 * 1024) }
    publish(IPC_EVENTS.AgentEvent, value)
    expect(await peer.next()).toMatchObject({ kind: 'event', sequence: 1 })
    const largeFrameBytes = output.writableLength
    expect(largeFrameBytes).toBeGreaterThan(AGENT_FRAME_BYTES / 2)
    for (let id = 1; id <= 29; id++) await send(id)
    await tick()
    const busy = { kind: 'response', id: 29, ok: false, error: 'operation-busy' }
    expect(lastBytes(held)).toBe(largeFrameBytes + framedBytes(busy))
    await peer.send({ kind: 'shutdown' })
    await send(30); await tick()
    expect(service.shutdown).toHaveBeenCalledTimes(1)
    expect(input.readableLength).toBe(0) // 30 reached the parser but has no receipt slot yet.
    expect(lastBytes(held)).toBe(largeFrameBytes + framedBytes(busy))
    await send(31)
    expect(input.readableLength).toBeGreaterThan(0) // 31 is behind the suspended parser.
    if (mode === 'eof') input.end()
    finishService(); await tick()
    expect(service.request).toHaveBeenCalledTimes(28)

    if (mode === 'eof') {
      // Buffered bytes must not hide a real EOF while the write is blocked.
      expect(input.readableEnded).toBe(true)
      expect(service.notifyNativeDocumentClosed).toHaveBeenCalled()
      finishWrite()
      await expect(server).rejects.toThrow()
    } else {
      await send(32)
      finishWrite()
      expect(await peer.next()).toEqual(busy)
      finishWrite()
      expect(await peer.next()).toEqual({ kind: 'response', id: 30, ok: false, error: 'operation-stopping' })
      expect(output.writableEnded).toBe(false)
      finishWrite()
      expect(await peer.next()).toEqual({ kind: 'stopped' })
      // Even terminal bytes do not end the writer before their callback.
      await send(33)
      expect(output.writableEnded).toBe(false)
      finishWrite()
      await server
      await expect(peer.next()).rejects.toThrow('Fixture peer closed')
    }
    expect(Math.max(...held)).toBeLessThanOrEqual(4 * AGENT_FRAME_BYTES)
    expect(lastBytes(held)).toBe(0)
  } finally {
    finishService(); input.destroy(); writeDone?.(); output.destroy(); await server.catch(() => {})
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
  let beforeReply: { projected: (page: NativeHistoryPageResponse) => void; failed: (error: unknown) => void } | undefined
  const publications = new Map<number, HistoryPublication>()
  const service = { request: async (request: AgentRequest) => {
    const original = selection, hook = beforeReply
    try {
      const value = await reader.page(request.params as NativeHistoryPageParams, () => {}, {
        assertSelected: () => { if (!original.live) throw new Error('closed') }
      }) as NativeHistoryPageResponse
      const publication = historyPublications.get(value)
      if (publication) publications.set(request.id, publication)
      hook?.projected(value)
      return value
    } catch (error) { hook?.failed(error); throw error }
  }, retire: () => reader.retire(), shutdown: () => reader.shutdown() }
  const held: number[] = []
  const server = serveAgentPipe(input, output, paths, async (_paths, sink) => { publish = sink; return service as never }, bytes => held.push(bytes))
  void server.catch(() => {})
  // The readable side can see bytes before the writer's callback runs. Observe
  // the original Writable callback for the exact ready/response frame, after
  // the pipe itself has processed it.
  type WriteCallback = (error?: Error | null) => void
  const callbacks = new Map<'ready' | number, WriteCallback>()
  const written = (key: 'ready' | number) => new Promise<Error | null | undefined>(resolve => { callbacks.set(key, resolve) })
  const write = output.write.bind(output)
  vi.spyOn(output, 'write').mockImplementation((bytes: Uint8Array, callback: BufferEncoding | WriteCallback) => {
    if (typeof callback !== 'function') throw new Error('Expected a framed write callback')
    const { kind, id } = JSON.parse(Buffer.from(bytes.subarray(4)).toString('utf8')) as { kind: string; id: number }
    const key = kind === 'ready' ? 'ready' : id
    const done = callbacks.get(key)
    return write(bytes, error => { callback(error); callbacks.delete(key); done?.(error) })
  })
  const publishedLast = vi.spyOn(HistoryPublication.prototype, 'publishedLast')
  let id = 0, sequence = 1
  const params = { target, limit: 2, before: null, sourceRevision: null }
  const root = (baseRevision: string | null) => ({ ...params, transfer: { snapshotId: null, offset: 0, baseRevision } })
  const send = (params: NativeHistoryPageParams) => {
    const callback = written(++id)
    return { id, callback, sent: peer.send({ kind: 'request', id, method: 'session.history.page', params }) }
  }
  const receive = async (request: ReturnType<typeof send>, events = 0, channel: string = IPC_EVENTS.AgentEvent) => {
    await request.sent
    for (let n = 0; n < events; n++) expect(await peer.next()).toMatchObject({ kind: 'event', sequence: sequence++, channel })
    const frame = await peer.next()
    expect(frame).toMatchObject({ kind: 'response', id: request.id })
    expect(await request.callback).toBeFalsy()
    return frame
  }
  const queued = async (params: NativeHistoryPageParams, fill: (page: NativeHistoryPageResponse) => void,
    waiting: () => void, events = 1, channel = 'hold') => {
    output.cork()
    const enqueued = new Promise<void>((resolve, reject) => { beforeReply = {
      projected: page => { fill(page); setImmediate(resolve) },
      failed: reject
    } })
    const request = send(params)
    await Promise.all([request.sent, enqueued]) // reply/enqueue microtasks ran behind the corked first write
    beforeReply = undefined
    expect(output.writableLength).toBeGreaterThan(0)
    waiting(); output.uncork()
    return receive(request, events, channel)
  }
  try {
    const ready = written('ready')
    await handshake(peer); expect(await ready).toBeFalsy()
    const stripped = await queued({ ...root(null), limit: 1 }, page => {
      // Leave exactly the stripped frame's reservation. Eight bounded events
      // fill the rest, using six encoded bytes per NUL in ordinary text slots.
      const reply = { kind: 'response', id, ok: true, value: page }
      fillOutput(publish, AGENT_OUTPUT_DATA_BYTES - framedBytes(nativeDisplayPayload(reply, 'session.history.page', false)), sequence)
    }, () => expect(lastBytes(held)).toBe(AGENT_OUTPUT_DATA_BYTES), 8, IPC_EVENTS.AgentEvent)
    expect(stripped).toMatchObject({ ok: true, value: { page: { entries: [{ message: { content: [{ type: 'text', text: 'u1' }] } }] },
      transfer: { done: false, next: 1 } } })
    expect(JSON.stringify(stripped)).not.toContain(NATIVE_USER_IMAGES)
    const degraded = publications.get(id)!
    expect(degraded.canReuse).toBe(false)
    expect(publishedLast).not.toHaveBeenCalled()
    const first = stripped.value as NativeHistoryPageResponse
    const last = await receive(send({ ...params, sourceRevision: first.sourceRevision,
      transfer: { snapshotId: first.transfer!.snapshotId, offset: 1, baseRevision: null } }))
    expect(last).toMatchObject({ ok: true, value: { transfer: { done: true, offset: 1, next: 2 } } })
    expect(publications.get(id)).toBe(degraded)
    expect(publishedLast).toHaveBeenCalledTimes(1)
    expect(publishedLast.mock.contexts[0]).toBe(degraded)
    expect(degraded.reusable()).toBe(false)

    const full = await queued(root(first.sourceRevision), () => publish('hold', null), () => {
      expect(publications.get(id)!.reusable()).toBe(false)
      expect(publishedLast).toHaveBeenCalledTimes(1)
    })
    expect(full).toMatchObject({ ok: true, value: { transfer: { prefix: 0, next: 2, done: true } } })
    expect(full).toMatchObject({ value: { page: { entries: ['u1', 'u2'].map(id => ({ id, message: {
      [NATIVE_USER_IMAGES]: { items: [{ thumbnail: { mimeType: 'image/png', width: 1, height: 1 } }] }
    } })) } } })

    const base = publications.get(id)!
    expect(publishedLast).toHaveBeenCalledTimes(2)
    expect(publishedLast.mock.contexts[1]).toBe(base)
    expect(base.reusable()).toBe(true)
    const revision = (full.value as NativeHistoryPageResponse).sourceRevision

    const old = selection
    selection = { live: true }
    const revoked = await queued(root(revision), page => {
      expect(page.page.entries).toEqual([])
      expect(page.transfer).toMatchObject({ prefix: 2, baseRevision: revision, done: true })
      publish('hold', null)
    }, () => {
      expect(publications.get(id)!.canReuse).toBe(true)
      expect(publishedLast).toHaveBeenCalledTimes(2)
      old.live = false
    })
    expect(revoked).toEqual({ kind: 'response', id, ok: false, error: 'operation-failed' })
    expect(publications.get(id)!.canReuse).toBe(false)
    expect(publishedLast).toHaveBeenCalledTimes(2)
    expect(await receive(send(root(revision)))).toMatchObject({ ok: true, value: { transfer: { prefix: 0, baseRevision: null } } })
    // A legacy page keeps two charged projections while queued. If the guard
    // fails at write time, send the already encoded text without reading the page again.
    let strippedBytes = 0, legacyBytes = 0, sealed = false
    const legacy = await queued(params, page => {
      const reply = { kind: 'response', id, ok: true, value: page }
      strippedBytes = framedBytes(nativeDisplayPayload(reply, 'session.history.page', false))
      const imageBytes = framedBytes(nativeDisplayPayload(reply, 'session.history.page', true))
      expect(imageBytes).toBeGreaterThan(strippedBytes)
      const window = page.page
      Object.defineProperty(page, 'page', { get() {
        if (sealed) throw new Error('Projection owner released the original page')
        return window
      } })
      publish('hold', null)
      legacyBytes = lastBytes(held) + imageBytes + strippedBytes
    }, () => {
      expect(lastBytes(held)).toBe(legacyBytes)
      sealed = true
      selection.live = false
    })
    expect(legacy).toMatchObject({ ok: true, value: { page: { start: 0, end: 2 } } })
    expect(JSON.stringify(legacy)).not.toContain(NATIVE_USER_IMAGES)
    expect(held).toContain(strippedBytes)

    selection = { live: true }
    let singleBytes = 0
    const single = await queued(params, page => {
      const reply = { kind: 'response', id, ok: true, value: page }
      const text = framedBytes(nativeDisplayPayload(reply, 'session.history.page', false))
      const images = framedBytes(nativeDisplayPayload(reply, 'session.history.page', true))
      // The image frame alone fits, but its mandatory fallback would not.
      fillOutput(publish, AGENT_OUTPUT_DATA_BYTES - images, sequence)
      singleBytes = AGENT_OUTPUT_DATA_BYTES - images + text
    }, () => { expect(lastBytes(held)).toBe(singleBytes) }, 8, IPC_EVENTS.AgentEvent)
    expect(single).toMatchObject({ ok: true, value: { page: { start: 0, end: 2 } } })
    expect(JSON.stringify(single)).not.toContain(NATIVE_USER_IMAGES)
    await peer.send({ kind: 'shutdown' }); expect(await peer.next()).toEqual({ kind: 'stopped' }); await server
    expect(Math.max(...held)).toBe(AGENT_OUTPUT_DATA_BYTES)
    expect(lastBytes(held)).toBe(0)
  } finally {
    output.uncork(); input.destroy(); output.destroy(); await server.catch(() => {})
    publishedLast.mockRestore()
  }
})

it.each(['before-queue', 'at-write'] as const)('retires a frozen index under pipe pressure (%s) without touching the body baseline', async stage => {
  const a = { cwd: '/project', sessionPath: '/sdk/a.jsonl', sessionId: 'a', selectionRevision: 1 }
  const b = { ...a, sessionPath: '/sdk/b.jsonl', sessionId: 'b', selectionRevision: 2 }
  const source = vi.fn(async (path: string): Promise<NativeHistorySourceSnapshot> => {
    const { sessionId, cwd } = path === a.sessionPath ? a : b
    const timestamp = '2026-01-01T00:00:00.000Z'
    const branch = ['first', 'tail'].map((part, i) => ({ type: 'message' as const, id: `${sessionId}-${part}`,
      parentId: i ? `${sessionId}-first` : null, timestamp,
      message: { role: 'user' as const, timestamp: Date.parse(timestamp), content: `${sessionId} ${part} 🙂` } }))
    return { sessionId, entries: [{ type: 'session', id: sessionId, cwd, timestamp, version: 3 }, ...branch],
      branch, contextEntries: branch.slice(-1), leafId: branch[1]!.id, sourceRevision: `source-${sessionId}`, immutableEntries: true }
  })
  const reader = new NativeHistoryReader('/unused', source)
  reader.selectSdkSource(a)
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const held: number[] = []
  const publications = new Map<number, HistoryPublication>()
  const indexBytes = new Map<number, number>()
  let releaseA!: () => void
  const pendingA = new Promise<void>(resolve => { releaseA = resolve })
  let publish!: (channel: string, value: unknown) => void
  const service = { request: vi.fn(async (request: AgentRequest) => {
    if (request.method === 'conversation.select') { reader.selectSdkSource(b); return { phase: 'selected', target: b } }
    const value = request.method === 'session.history.index'
      ? await reader.index(request.params as NativeHistoryIndexParams, () => {})
      : await reader.page(request.params as NativeHistoryPageParams, () => {})
    const publication = historyPublications.get(value)
    if (publication) publications.set(request.id, publication)
    if ('index' in value) {
      indexBytes.set(request.id, framedBytes({ kind: 'response', id: request.id, ok: true, value }))
      // The real pipe must use the admitted JSON, even with the raw projection inaccessible.
      Object.defineProperty(value, 'index', { get() { throw new Error('Index was already encoded') } })
      if (request.id === 41 && stage === 'before-queue') await pendingA
    }
    return value
  }), retire: () => reader.retire(), shutdown: () => reader.shutdown() }
  const server = serveAgentPipe(input, output, paths, async (_paths, sink) => { publish = sink; return service as never }, bytes => held.push(bytes))
  void server.catch(() => {})
  const tick = () => new Promise<void>(resolve => setImmediate(resolve))
  const root = (target: typeof a, baseRevision: string | null = null) => ({ target, before: null, limit: null, sourceRevision: null,
    transfer: { snapshotId: null, baseRevision, offset: 0 }, ...(baseRevision === null ? { context: true } : {}) })
  const index = (page: NativeHistoryPageResponse) => ({ target: page.target, sourceRevision: page.sourceRevision, snapshotId: page.transfer!.snapshotId })
  const send = (id: number, method: string, params: object) => peer.send({ kind: 'request', id, method, params })
  const page = (id: number, params: object) => send(id, 'session.history.page', params)
  const failure = (id: number) => ({ kind: 'response', id, ok: false, error: 'operation-failed' })
  const drainEvents = async (from: number) => {
    for (let sequence = from; sequence < from + 8; sequence++) {
      expect(await peer.next()).toMatchObject({ kind: 'event', sequence, channel: IPC_EVENTS.AgentEvent })
    }
  }
  const publishedLast = vi.spyOn(HistoryPublication.prototype, 'publishedLast')
  try {
    await handshake(peer)
    await page(40, root(a))
    const contextA = (await peer.next()).value as NativeHistoryPageResponse
    await tick()
    output.cork()
    const backlog = AGENT_OUTPUT_DATA_BYTES - 4096
    fillOutput(publish, backlog)
    await send(41, 'session.history.index', index(contextA)); await tick()
    expect(publications.get(41)).not.toBe(publications.get(40))
    expect(lastBytes(held)).toBe(backlog + (stage === 'at-write' ? indexBytes.get(41)! : 0))
    await send(42, 'conversation.select', { target: b }); await tick()
    releaseA(); await tick()
    expect(output.writableLength).toBeGreaterThan(0)
    output.uncork(); await drainEvents(1)
    if (stage === 'at-write') expect(await peer.next()).toEqual(failure(41))
    expect(await peer.next()).toMatchObject({ id: 42, ok: true })
    if (stage === 'before-queue') expect(await peer.next()).toEqual(failure(41))
    expect(publications.get(40)!.canReuse).toBe(true)

    await page(43, root(b))
    const contextB = (await peer.next()).value as NativeHistoryPageResponse
    await tick()
    output.cork()
    fillOutput(publish, AGENT_OUTPUT_DATA_BYTES, 9)
    await send(44, 'session.history.index', index(contextB)); await tick()
    expect(lastBytes(held)).toBe(AGENT_OUTPUT_DATA_BYTES + framedBytes(failure(44)))
    output.uncork(); await drainEvents(9)
    expect(await peer.next()).toEqual(failure(44))
    const body = publications.get(43)!
    expect(body.canReuse).toBe(true)
    expect(publishedLast).not.toHaveBeenCalled()

    output.cork(); publish('hold', null)
    await send(45, 'session.history.index', index(contextB)); await tick()
    await page(46, { target: b, before: null, limit: null, sourceRevision: contextB.sourceRevision,
      transfer: { snapshotId: contextB.transfer!.snapshotId, baseRevision: null, offset: 0 } }); await tick()
    expect(publications.get(46)).toBe(body)
    expect(body.reusable()).toBe(false)
    output.uncork(); expect(await peer.next()).toMatchObject({ kind: 'event', channel: 'hold' })
    expect(await peer.next()).toMatchObject({ id: 45, ok: true, value: { target: b,
      index: { landmarks: [{ snippet: 'b first 🙂' }, { snippet: 'b tail 🙂' }] }, indexPage: { start: 0, end: 2, total: 2 } } })
    expect(await peer.next()).toMatchObject({ id: 46, ok: true, value: { transfer: { offset: 0, next: 2, done: true } } })
    await tick()
    expect(publishedLast.mock.contexts).toEqual([body])
    expect(body.reusable()).toBe(true)
    await page(47, root(b, contextB.sourceRevision))
    expect(await peer.next()).toMatchObject({ id: 47, ok: true, value: { transfer: { baseRevision: contextB.sourceRevision, prefix: 2 } } })
    // Legacy text-only reads of A still work while B is selected.
    await send(48, 'session.history.index', { target: a, sourceRevision: null })
    expect(await peer.next()).toMatchObject({ id: 48, ok: true, value: { target: a,
      index: { landmarks: [{ snippet: 'a first 🙂' }, { snippet: 'a tail 🙂' }] } } })
    expect(source).toHaveBeenCalledTimes(4)
    expect(service.request.mock.calls.map(([request]) => request.id)).toEqual([40, 41, 42, 43, 44, 45, 46, 47, 48])
    await peer.send({ kind: 'shutdown' }); expect(await peer.next()).toEqual({ kind: 'stopped' }); await server
    expect(Math.max(...held)).toBeLessThanOrEqual(4 * AGENT_FRAME_BYTES)
    expect(lastBytes(held)).toBe(0)
  } finally {
    releaseA(); output.uncork(); input.destroy(); output.destroy(); await server.catch(() => {})
    publishedLast.mockRestore()
  }
})

it.each(['first-callback', 'stale', 'queued-stale', 'following-select', 'broken-output'] as const)('settles a late large history under output pressure (%s)', async mode => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const a = { cwd: '/project', sessionPath: '/sdk/a.jsonl', sessionId: 'a', selectionRevision: 1 }
  const b = { ...a, sessionPath: '/sdk/b.jsonl', sessionId: 'b', selectionRevision: 2 }
  let selected = a
  const publication = new HistoryPublication()
  publication.accept(() => { if (selected !== a) throw new Error('Old selection') })
  const publishedLast = vi.spyOn(publication, 'publishedLast')
  const entries = ['a1', 'a2'].map((id, i) => ({ type: 'message', id, parentId: i ? 'a1' : null, timestamp: '2026-01-01T00:00:00.000Z',
    message: { role: 'user', timestamp: 1767225600000, content: [{ type: 'text', text: '\0'.repeat(45 * 1024) }] } }))
  const projected = vi.fn(() => ({ start: 0, end: 2, total: 2, entries }))
  const value = { target: a, sourceRevision: 'a', get page() { return projected() },
    transfer: { snapshotId: 'history-00000000-0000-4000-8000-000000000001', baseRevision: null, prefix: 0, offset: 0, next: 2, total: 2, done: true } }
  historyPublications.set(value, publication)
  const aBytes = framedBytes(nativeDisplayPayload({ kind: 'response', id: 1, ok: true, value }, 'session.history.page'))
  expect(aBytes).toBeGreaterThan(AGENT_FRAME_BYTES / 2)
  expect(aBytes).toBeLessThan(AGENT_FRAME_BYTES)
  projected.mockClear()
  const selectB = { kind: 'request', id: 2, method: 'conversation.select', params: { target: b } }
  const selection = { kind: 'response', id: 2, ok: true, value: { phase: 'selected', target: b } }
  const approve = { kind: 'request', id: 3, method: 'permission.resolve', params: { requestId: 'req', resolution: 'deny' } }
  const approval = { kind: 'response', id: 3, ok: true, value: 'denied' }
  const event = { kind: 'event', sequence: 9, channel: IPC_EVENTS.ToolPermissionRequests, value: [] }
  const readB = { kind: 'request', id: 4, method: 'reading.get', params: { target: { cwd: b.cwd, sessionPath: b.sessionPath, selectionRevision: b.selectionRevision } } }
  let release!: (result: typeof value) => void, finishSelect!: () => void
  const pending = new Promise<typeof value>(resolve => { release = resolve })
  const selecting = new Promise<void>(resolve => { finishSelect = resolve })
  const service = { request: vi.fn(async (request: AgentRequest) => {
    if (request.method === 'session.history.page') return pending
    if (request.method === 'conversation.select') {
      selected = b
      if (mode === 'first-callback') await selecting
      return selection.value
    }
    if (request.method === 'permission.resolve') return approval.value
    return { target: readB.params.target, position: { entryId: 'b1', offset: 12, follow: false } }
  }), retire: vi.fn(), notifyNativeDocumentClosed: vi.fn(), shutdown: vi.fn(async () => {}) }
  const held: number[] = []
  let publish!: (channel: string, value: unknown) => void
  const server = serveAgentPipe(input, output, paths, async (_paths, sink) => { publish = sink; return service as never }, bytes => held.push(bytes))
  void server.catch(() => {})
  try {
    await handshake(peer)
    await new Promise(resolve => setImmediate(resolve))
    const writes = vi.spyOn(output, 'write')
    output.cork()
    await peer.send({ kind: 'request', id: 1, method: 'session.history.page', params: { target: a, before: null, limit: 2, sourceRevision: null,
      transfer: { snapshotId: null, offset: 0, baseRevision: null } } })
    const failure = { kind: 'response', id: 1, ok: false, error: 'operation-failed' }
    const controlBytes = framedBytes(selection) + framedBytes(event) + framedBytes(approval)
    const spare = mode === 'queued-stale' ? aBytes : mode === 'stale' || mode === 'following-select' ? controlBytes : 0
    const backlog = AGENT_OUTPUT_DATA_BYTES - spare
    fillOutput(publish, backlog)
    if (mode === 'stale') {
      await peer.send(selectB)
      await new Promise(resolve => setImmediate(resolve))
      expect(selected).toBe(b)
    }
    release(value)
    await new Promise(resolve => setImmediate(resolve))
    expect(service.retire).not.toHaveBeenCalled()
    expect(writes).toHaveBeenCalledTimes(1)
    const firstBytes = output.writableLength
    expect(firstBytes).toBeGreaterThan(0)
    expect(publication.canReuse).toBe(mode === 'queued-stale')
    if (mode === 'stale') expect(projected).not.toHaveBeenCalled()
    else expect(projected).toHaveBeenCalled()
    expect(lastBytes(held)).toBe(backlog + (mode === 'stale' ? framedBytes(selection) : 0)
      + (mode === 'queued-stale' ? aBytes : framedBytes(failure)))

    if (mode === 'broken-output') {
      output.destroy(new Error('synthetic write failure'))
      await expect(server).rejects.toThrow()
      expect(service.retire).toHaveBeenCalled()
      expect(service.notifyNativeDocumentClosed).toHaveBeenCalled()
      expect(writes).toHaveBeenCalledTimes(1)
    } else {
      if (mode === 'first-callback') {
        await peer.send(selectB)
        await new Promise(resolve => setImmediate(resolve))
        expect(selected).toBe(b) // Dispatch doesn't await the old tail.
        // Let exactly the first frame settle, then hold the next write. Its
        // remaining tail still contains the failure and seven large events.
        output.once('data', () => output.cork())
        output.uncork()
        expect(await peer.next()).toMatchObject({ kind: 'event', sequence: 1 })
        await new Promise(resolve => setImmediate(resolve))
        expect(lastBytes(held)).toBe(backlog + framedBytes(failure) - firstBytes)
        finishSelect()
      } else if (mode !== 'stale') await peer.send(selectB)
      await new Promise(resolve => setImmediate(resolve))
      expect(selected).toBe(b)
      expect(publication.canReuse).toBe(false)
      if (mode === 'queued-stale') expect(writes).toHaveBeenCalledTimes(1)
      publish(event.channel, event.value)
      await peer.send(approve)
      await new Promise(resolve => setImmediate(resolve))
      expect(service.request.mock.calls.map(([request]) => request.id)).toEqual([1, 2, 3])
      expect(service.retire).not.toHaveBeenCalled()
      expect(lastBytes(held)).toBe(backlog + controlBytes + framedBytes(failure) - (mode === 'first-callback' ? firstBytes : 0))
      expect(writes).toHaveBeenCalledTimes(mode === 'first-callback' ? 2 : 1)

      output.uncork()
      for (let sequence = mode === 'first-callback' ? 2 : 1; sequence <= 8; sequence++) {
        expect(await peer.next()).toMatchObject({ kind: 'event', channel: IPC_EVENTS.AgentEvent, sequence })
      }
      if (mode === 'stale') expect(await peer.next()).toEqual(selection)
      expect(await peer.next()).toEqual(failure)
      if (mode !== 'stale') expect(await peer.next()).toEqual(selection)
      expect(await peer.next()).toEqual(event)
      expect(await peer.next()).toEqual(approval)
      await peer.send(readB)
      expect(await peer.next()).toMatchObject({ kind: 'response', id: 4, ok: true, value: { target: readB.params.target, position: { entryId: 'b1' } } })
      expect(service.retire).not.toHaveBeenCalled()
      await peer.send({ kind: 'shutdown' })
      expect(await peer.next()).toEqual({ kind: 'stopped' })
      await server
    }
    expect(publishedLast).not.toHaveBeenCalled()
    expect(Math.max(...held)).toBeLessThanOrEqual(4 * AGENT_FRAME_BYTES)
    expect(lastBytes(held)).toBe(0)
  } finally {
    release(value); finishSelect(); output.uncork(); input.destroy(); output.destroy(); await server.catch(() => {})
  }
})

it.each(['session.history.page', 'session.history.index', 'reading.get'] as const)('reports a local projection failure for %s', async method => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const target = { cwd: '/project', sessionPath: '/sdk/a.jsonl', sessionId: 'a', selectionRevision: 1 }
  const params = method === 'session.history.page' ? { target, before: null, limit: 1, sourceRevision: null }
    : method === 'session.history.index' ? { target, sourceRevision: null }
      : { target: { cwd: target.cwd, sessionPath: target.sessionPath, selectionRevision: target.selectionRevision } }
  let deep: unknown = null
  for (let i = 0; i < 65; i++) deep = [deep]
  const value = { transfer: { done: true }, data: method === 'session.history.page' ? Array(16_001).fill(null) : deep }
  const publication = new HistoryPublication()
  historyPublications.set(value, publication)
  const service = { request: vi.fn(async (request: AgentRequest) => request.id === 1 ? value : 'still-ready'), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const server = serveAgentPipe(input, output, { ...paths, readOnly: method === 'session.history.index' }, async () => service as never)
  void server.catch(() => {})
  try {
    await handshake(peer)
    await peer.send({ kind: 'request', id: 1, method, params })
    expect(await peer.next()).toEqual({ kind: 'response', id: 1, ok: false, error: 'operation-failed' })
    if (method === 'session.history.page') expect(publication.canReuse).toBe(false)
    await peer.send({ kind: 'request', id: 2, method: 'control.status', params: null })
    expect(await peer.next()).toEqual({ kind: 'response', id: 2, ok: true, value: 'still-ready' })
    expect(service.request).toHaveBeenCalledTimes(2)
    expect(service.retire).not.toHaveBeenCalled()
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
  } finally {
    input.destroy(); output.destroy(); await server.catch(() => {})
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
