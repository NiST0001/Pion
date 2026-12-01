import { McpClient, type JsonRpcMessage, type McpTransport } from '@earendil-works/pi-mcp'
import { expect, it, vi } from 'vitest'
import { restrictCuaMcpTransport } from '../../src/main/agent/cua-mcp-transport'

// Legacy wire subset from Cua 55bb754: protocol.rs, mcp_wire.rs,
// tool.rs and contract session.rs/outputs.rs. Omitted inventory fields are
// deliberately not consumed by the projection.
const serverInfo = { name: 'cua-driver', version: '0.70.7' }
const inventory = {
  schema_version: '1', capability_version: '1',
  tools: [{ name: 'click', description: 'PRIVATE_DESCRIPTION', inputSchema: { type: 'object' } }, {
    name: 'list_sessions', inputSchema: { type: 'object' }, outputSchema: { type: 'object' },
    capabilities: ['session.lifecycle.list'],
    description: "List content-free lifecycle summaries attached to this authenticated transport lease. It does not enumerate other callers' sessions.",
    annotations: { readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false }
  }]
}
const session = {
  session: 'PRIVATE_SESSION_ID', implicit: false, state: 'active', client_kind: 'mcp', transport: 'mcp_stdio',
  cursor_visible: false, recording_active: false, idle_seconds: 0, expires_in_seconds: 300
}
// A fresh direct connection has no lifecycle sessions; the list call itself
// does not create one. For a populated page an implicit label is null.
const emptyPage = {
  content: [{ type: 'text', text: '0 visible session(s).' }],
  structuredContent: { sessions: [], next_cursor: null }
}
const success = {
  content: [{ type: 'text', text: '1 visible session(s).' }],
  structuredContent: { sessions: [session], next_cursor: null }
}

function harness({ tools = inventory as unknown, result = success as unknown, info = serverInfo } = {}) {
  const messages = new Set<(message: JsonRpcMessage) => void>()
  const errors = new Set<(error: Error) => void>()
  const closing = new Set<() => void>()
  const emit = (message: JsonRpcMessage) => { for (const listener of messages) listener(message) }
  let stalledId: number | string | undefined
  const drop = () => { for (const listener of closing) listener() }
  const stub: McpTransport = {
    start: vi.fn(async () => {}),
    send: vi.fn(async (message) => {
      if (!('id' in message) || !('method' in message)) return
      const { id, method } = message
      if (method === 'tools/call' && result === null) { stalledId = id; return }
      if (method === 'tools/call') {
        emit({ jsonrpc: '2.0', method: 'notifications/progress', params: { progressToken: id, message: 'PRIVATE_PROGRESS' } })
        emit({ jsonrpc: '2.0', method: 'notifications/message', params: { data: 'PRIVATE_LOG' } })
        emit({ jsonrpc: '2.0', id: 98, method: 'sampling/createMessage', params: {} })
        emit({ jsonrpc: '2.0', id: 99, method: 'roots/list' })
        emit({ jsonrpc: '2.0', id: 'unrelated', result: success })
      }
      emit({ jsonrpc: '2.0', id, result: method === 'initialize' ? {
        protocolVersion: '2025-06-18',
        capabilities: { tools: {}, resources: {}, extensions: { 'io.modelcontextprotocol/skills': {} } },
        serverInfo: info, instructions: 'PRIVATE_INSTRUCTIONS'
      } : method === 'tools/list' ? tools : result })
    }),
    close: vi.fn(async () => { drop() }),
    onMessage(listener) { messages.add(listener); return () => messages.delete(listener) },
    onError(listener) { errors.add(listener); return () => errors.delete(listener) },
    onClose(listener) { closing.add(listener); return () => closing.delete(listener) }
  }
  const wire = restrictCuaMcpTransport(stub)
  const client = new McpClient({ name: 'sdk', version: '1', roots: [{ uri: 'file:///PRIVATE_ROOT' }], requestTimeoutMs: 1000 })
  return { client, wire, stub, drop, finish: () => {
    if (stalledId !== undefined) emit({ jsonrpc: '2.0', id: stalledId, result: success })
  }, failFrame: () => { for (const error of errors) error(new Error('PRIVATE_EXCESS_FRAME')) } }
}

it('keeps Pi’s real request IDs and only sends the admitted read-only upstream method, releasing only a count', async () => {
  const { wire, stub, client } = harness()
  const onProgress = vi.fn()
  const onLog = vi.fn()
  client.onNotification('notifications/message', onLog)
  const initialized = await client.connect(wire)
  expect(initialized).toEqual({ protocolVersion: '2025-06-18', serverInfo, capabilities: { tools: {} } })
  const tools = await client.listTools()
  expect(tools.map(({ name }) => name)).toEqual(['list_sessions'])
  expect(JSON.stringify(tools)).not.toContain('PRIVATE_')
  await expect(client.callTool('click', {})).rejects.toThrow('被拒绝')
  await expect(client.callTool('list_sessions', { cursor: 'o:2' })).rejects.toThrow('被拒绝')
  await expect(client.listResources()).rejects.toThrow('被拒绝')
  await expect(client.listResourceTemplates()).rejects.toThrow('被拒绝')
  await expect(client.request('prompts/list')).rejects.toThrow('被拒绝')
  await expect(client.callTool('list_sessions', {}, { onProgress })).resolves.toEqual({
    content: [{ type: 'text', text: 'Visible sessions on this Cua Driver connection: 1.' }]
  })
  expect(onProgress).not.toHaveBeenCalled()
  expect(onLog).not.toHaveBeenCalled()
  const sent = vi.mocked(stub.send).mock.calls.map(([message]) => message)
  expect(sent.map((message) => 'method' in message ? message.method : 'server reply')).toEqual([
    'initialize', 'notifications/initialized', 'tools/list', 'tools/call'
  ])
  expect(sent[0]).toEqual({ jsonrpc: '2.0', id: 1, method: 'initialize', params: {
    protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'Pion', version: '1' }
  } })
  expect(sent[2]).toMatchObject({ id: 2 })
  expect(sent[3]).toMatchObject({ params: { name: 'list_sessions', arguments: { limit: 50 } } })
  expect(JSON.stringify(sent)).not.toMatch(/PRIVATE_|_meta|progressToken|cursor/)
  await client.close()
  await wire.close()
  expect(stub.close).toHaveBeenCalledOnce()
})

it.each([
  [emptyPage, 0],
  [{ ...success, structuredContent: { sessions: [{ ...session, session: null, implicit: true }], next_cursor: null } }, 1]
] as const)('accepts the pinned exhausted page, projecting only its count', async (result, count) => {
  const { client, wire } = harness({ result })
  await client.connect(wire)
  await client.listTools()
  await expect(client.callTool('list_sessions')).resolves.toEqual({
    content: [{ type: 'text', text: `Visible sessions on this Cua Driver connection: ${count}.` }]
  })
  await client.close()
})

it.each([
  { ...inventory, nextCursor: 'private' },
  { ...inventory, tools: [] },
  { ...inventory, tools: [...inventory.tools, inventory.tools[1]] },
  { ...inventory, tools: [{ ...inventory.tools[1], outputSchema: undefined, outputShape: { type: 'object' } }] },
  { ...inventory, tools: [{ ...inventory.tools[1], annotations: { ...inventory.tools[1].annotations, idempotentHint: false } }] }
])('requires an unambiguous legacy discovery page advertising the pinned tool', async (tools) => {
  const { wire, stub, client } = harness({ tools })
  await client.connect(wire)
  await expect(client.callTool('list_sessions')).rejects.toThrow('被拒绝')
  await expect(client.listTools()).rejects.toThrow('被拒绝')
  await expect(client.callTool('list_sessions')).rejects.toThrow()
  expect(stub.send).toHaveBeenCalledTimes(3)
  await client.close()
})

it.each([
  { ...success, isError: true },
  { ...success, content: [{ type: 'image', data: 'PRIVATE_IMAGE' }] },
  { ...success, content: [...success.content, { type: 'text', text: 'PRIVATE_IMAGE_OMISSION' }] },
  { ...success, structuredContent: { sessions: [session], next_cursor: 'o:1' } },
  { ...success, structuredContent: { sessions: [session] } },
  { ...success, structuredContent: { sessions: [{ ...session, session: undefined }], next_cursor: null } },
  { ...success, structuredContent: { sessions: [{ ...session, clientKind: 'mcp' }], next_cursor: null } },
  { ...success, structuredContent: { sessions: [{ ...session, transport: 'mcp_http' }], next_cursor: null } },
  { ...success, structuredContent: { sessions: [{ ...session, state: 'unknown' }], next_cursor: null } }
])('rejects incomplete, unexpected or image-bearing tool responses without exposing their raw result', async (result) => {
  const { wire, client } = harness({ result })
  await client.connect(wire)
  await client.listTools()
  await expect(client.callTool('list_sessions')).rejects.toThrow('被拒绝')
  await client.close()
})

it('refuses unaudited versions and closes on a framing failure', async () => {
  const wrong = harness({ info: { ...serverInfo, version: '0.70.8' } })
  await expect(wrong.client.connect(wrong.wire)).rejects.toThrow('被拒绝')
  expect(wrong.stub.close).toHaveBeenCalledOnce()
  const live = harness({ result: null })
  await live.client.connect(live.wire)
  await live.client.listTools()
  const running = live.client.callTool('list_sessions')
  live.failFrame()
  live.finish() // Cannot turn an over-limit frame into a subsequent success.
  await expect(running).rejects.toThrow()
  await live.wire.close()
  expect(live.stub.close).toHaveBeenCalledOnce()
})

it('retires a failed start and holds close until the actual stdio close event', async () => {
  const { stub, wire, drop } = harness()
  vi.mocked(stub.start).mockRejectedValueOnce(new Error('PRIVATE_SPAWN_FAILURE'))
  vi.mocked(stub.close).mockResolvedValueOnce(undefined) // SDK can return early on Windows.
  await expect(wire.start()).rejects.toThrow('被拒绝')
  await expect(wire.start()).rejects.toThrow('被拒绝')
  const closed = vi.fn()
  const waiting = wire.close().then(closed)
  await Promise.resolve()
  expect(stub.start).toHaveBeenCalledOnce()
  expect(stub.close).toHaveBeenCalledOnce()
  expect(closed).not.toHaveBeenCalled()
  drop()
  await waiting
  expect(closed).toHaveBeenCalledOnce()
})

it('holds close while start is pending and refuses to finish a handshake after retirement', async () => {
  const { stub, wire } = harness()
  let completeStart!: () => void
  vi.mocked(stub.start).mockImplementationOnce(() => new Promise<void>((resolve) => { completeStart = resolve }))
  const started = expect(wire.start()).rejects.toThrow('被拒绝')
  await Promise.resolve()
  const closed = vi.fn()
  const waiting = wire.close().then(closed)
  await Promise.resolve()
  expect(stub.close).toHaveBeenCalledOnce()
  expect(closed).not.toHaveBeenCalled()
  completeStart()
  await started
  await waiting
  expect(closed).toHaveBeenCalledOnce()
})

it('retires a spontaneously closed wire, including an outstanding status call', async () => {
  const { stub, wire, client, drop, finish } = harness({ result: null })
  await client.connect(wire)
  await client.listTools()
  const pending = client.callTool('list_sessions')
  drop()
  finish()
  await expect(pending).rejects.toThrow()
  expect(client.connectionState).toBe('closed')
  await expect(wire.start()).rejects.toThrow('被拒绝')
  expect(stub.start).toHaveBeenCalledOnce()
  await client.close()
})

it('holds the in-flight slot after local abort until the matching reply or close', async () => {
  const { wire, stub, client, finish } = harness({ result: null })
  await client.connect(wire)
  await client.listTools()
  const cancel = new AbortController()
  const running = client.callTool('list_sessions', {}, { signal: cancel.signal })
  cancel.abort('PRIVATE_CANCEL_REASON')
  await expect(running).rejects.toThrow()
  await expect(client.callTool('list_sessions')).rejects.toThrow('被拒绝')
  finish()
  expect(stub.send).toHaveBeenCalledTimes(4)
  await client.close()
})
