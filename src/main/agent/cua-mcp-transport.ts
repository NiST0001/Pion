import { dirname } from 'node:path'
import { StdioTransport, type JsonRpcMessage, type McpTransport } from '@earendil-works/pi-mcp'
import { CUA_DRIVER_ARGS } from './capability-mcp'

export const CUA_TOOL_NAME = 'list_sessions'
export const CUA_TIMEOUT_SECONDS = 5
const PROTOCOL_VERSION = '2025-06-18'
const DRIVER_VERSION = '0.70.7'
const SESSION_LIMIT = 50
const MAX_FRAME_BYTES = 1024 * 1024 // tools/list includes every platform tool's schema
const FAILURE = 'Cua Driver 受限 MCP 请求被拒绝或未返回受支持的状态。'
const fixedTool = () => ({
  name: CUA_TOOL_NAME,
  description: 'Count content-free lifecycle sessions visible to this local Cua Driver connection.',
  inputSchema: { type: 'object', properties: {}, additionalProperties: false },
  annotations: { readOnlyHint: true, destructiveHint: false, idempotentHint: true, openWorldHint: false }
})

type Method = 'initialize' | 'tools/list' | 'tools/call'
type Request = { id: number; method: Method; signal?: AbortSignal }
const object = (value: unknown): value is Record<string, unknown> => !!value && typeof value === 'object' && !Array.isArray(value)
const only = (value: Record<string, unknown>, keys: readonly string[]) => Object.keys(value).every((key) => keys.includes(key))
const empty = (value: unknown) => value === undefined || (object(value) && Object.keys(value).length === 0)
const unsigned = (value: unknown) => typeof value === 'number' && Number.isSafeInteger(value) && value >= 0

// Upstream cua-driver-rs-v0.70.7 (55bb754): core protocol.rs, mcp_wire.rs,
// tool.rs and session_tools.rs; contract session.rs and outputs.rs. Match the
// legacy wire contract. serverInfo is only a compatibility check, not proof
// of a binary's identity, origin, permissions, or OS confinement.
function projectInitialize(value: unknown) {
  if (!object(value) || value.protocolVersion !== PROTOCOL_VERSION || !object(value.capabilities)
    || !object(value.capabilities.tools) || !object(value.serverInfo)
    || value.serverInfo.name !== 'cua-driver' || value.serverInfo.version !== DRIVER_VERSION) return
  return { protocolVersion: PROTOCOL_VERSION, capabilities: { tools: {} }, serverInfo: { name: 'cua-driver', version: DRIVER_VERSION } }
}

function projectDiscovery(value: unknown) {
  if (!object(value) || value.nextCursor !== undefined || value.schema_version !== '1' || value.capability_version !== '1'
    || !Array.isArray(value.tools) || value.tools.length > 512) return
  const matches = value.tools.filter((tool: unknown) => object(tool) && tool.name === CUA_TOOL_NAME)
  if (matches.length !== 1) return
  const tool = matches[0]
  if (!object(tool.inputSchema) || tool.inputSchema.type !== 'object'
    || !object(tool.outputSchema) || tool.outputSchema.type !== 'object'
    || !Array.isArray(tool.capabilities) || !tool.capabilities.includes('session.lifecycle.list')
    || !object(tool.annotations) || tool.annotations.readOnlyHint !== true || tool.annotations.destructiveHint !== false
    || tool.annotations.idempotentHint !== true || tool.annotations.openWorldHint !== false) return
  return { tools: [fixedTool()] }
}

function validSession(value: unknown): boolean {
  return object(value)
    && only(value, ['session', 'implicit', 'state', 'client_kind', 'transport', 'cursor_visible', 'recording_active', 'idle_seconds', 'expires_in_seconds'])
    && (value.session === null || (typeof value.session === 'string' && value.session.length <= 256))
    && typeof value.implicit === 'boolean' && (value.state === 'active' || value.state === 'ending')
    && value.client_kind === 'mcp' && value.transport === 'mcp_stdio'
    && typeof value.cursor_visible === 'boolean' && typeof value.recording_active === 'boolean'
    && unsigned(value.idle_seconds) && unsigned(value.expires_in_seconds)
}

function projectSessions(value: unknown) {
  if (!object(value) || !only(value, ['content', 'isError', 'structuredContent']) || (value.isError !== undefined && value.isError !== false)
    || !Array.isArray(value.content) || value.content.length !== 1 || !object(value.content[0])
    || !only(value.content[0], ['type', 'text']) || value.content[0].type !== 'text' || !object(value.structuredContent)) return
  const page = value.structuredContent
  // ListSessionsOutput requires the snake_case key even for an exhausted page:
  // serde emits null for None; there is no skip_serializing_if on either field.
  if (!only(page, ['sessions', 'next_cursor']) || page.next_cursor !== null
    || !Array.isArray(page.sessions) || page.sessions.length > SESSION_LIMIT || !page.sessions.every(validSession)) return
  // Recognize the upstream success text, including consistency with the complete
  // page. An image omission note, unknown state, or partial page is an error.
  const count = page.sessions.length
  if (value.content[0].text !== `${count} visible session(s).`) return
  return { content: [{ type: 'text', text: `Visible sessions on this Cua Driver connection: ${count}.` }] }
}

export function createCuaMcpTransport(command: string): McpTransport {
  return restrictCuaMcpTransport(new StdioTransport({
    command, args: CUA_DRIVER_ARGS, cwd: dirname(command), inheritEnv: false,
    // Upstream version_check.rs and telemetry.rs check these explicit opt-outs.
    env: { CUA_DRIVER_RS_UPDATE_CHECK: 'false', DO_NOT_TRACK: '1', CUA_TELEMETRY: 'off' },
    stderr: 'pipe', maxStderrBytes: 1024, maxMessageBytes: MAX_FRAME_BYTES
  }))
}

/** Pi still supplies the real McpClient, framing, timeouts and transport close.
 * Pi 1.10.0 confirms direct-child exit and local stdio handle closure, possibly
 * by destroying pipes; descendant exit, natural EOF and remote stop stay unknown.
 * Only the fixed subset crosses either side of the transport. No raw status,
 * stderr, notification, cancellation reason or SDK roots cross the boundary. */
export function restrictCuaMcpTransport(stdio: McpTransport): McpTransport {
  let phase: 'new' | 'handshake' | 'initializing' | 'initialized' | 'discover' | 'ready' | 'closed' = 'new'
  let pending: Request | undefined
  let startSettled: Promise<void> | undefined
  let closing: Promise<void> | undefined
  const isClosed = () => phase === 'closed'
  const retire = () => { phase = 'closed'; pending = undefined }
  const gone = new Promise<void>((resolve) => stdio.onClose(() => { retire(); resolve() }))
  const close = () => {
    retire()
    // Close the child even if start is pending; Pi's start waits after spawn.
    // On Windows SDK close can return before onClose. Keep both barriers and
    // start settlement; onClose carries Pi's local transport semantics above.
    return closing ??= Promise.resolve().then(async () => {
      try { await stdio.close() }
      catch { throw new Error(FAILURE) }
      await gone
      await startSettled
    })
  }
  const failFrame = () => { void close().catch(() => undefined) }
  stdio.onError(failFrame)
  return {
    async start() {
      if (isClosed() || startSettled) throw new Error(FAILURE)
      const starting = Promise.resolve().then(() => {
        if (isClosed()) throw new Error(FAILURE)
        return stdio.start()
      })
      startSettled = starting.then(() => undefined, () => undefined)
      try { await starting }
      catch { failFrame(); throw new Error(FAILURE) }
      if (isClosed()) throw new Error(FAILURE)
      phase = 'handshake'
    },
    async send(message, options) {
      if (phase === 'closed' || options?.signal?.aborted || !('method' in message)) throw new Error(FAILURE)
      // A local timeout/abort does not end the actual request. Keep the pending
      // slot until its own reply or transport close; never replay a call.
      if (message.method === 'notifications/cancelled' && !('id' in message)) return
      if (pending) throw new Error(FAILURE)
      if (!('id' in message)) {
        if (phase !== 'initialized' || message.method !== 'notifications/initialized' || !empty(message.params)) throw new Error(FAILURE)
        phase = 'discover'
        try { await stdio.send({ jsonrpc: '2.0', method: 'notifications/initialized' }) }
        catch { failFrame(); throw new Error(FAILURE) }
        return
      }
      const { id, method, params } = message
      if (typeof id !== 'number' || !Number.isSafeInteger(id) || id < 1) throw new Error(FAILURE)
      let outbound: JsonRpcMessage
      if (method === 'initialize' && phase === 'handshake') {
        phase = 'initializing'
        outbound = { jsonrpc: '2.0', id, method, params: {
          protocolVersion: PROTOCOL_VERSION, capabilities: {}, clientInfo: { name: 'Pion', version: '1' }
        } }
      } else if (method === 'tools/list' && phase === 'discover' && empty(params)) {
        outbound = { jsonrpc: '2.0', id, method }
      } else if (method === 'tools/call' && phase === 'ready' && object(params)
        && only(params, ['name', 'arguments', '_meta']) && params.name === CUA_TOOL_NAME && empty(params.arguments)
        && (params._meta === undefined || (object(params._meta) && only(params._meta, ['progressToken']) && params._meta.progressToken === id))) {
        // Pi automatically adds a progress token. Rebuild from constants so
        // neither that token nor any caller-controlled data reaches the child.
        outbound = { jsonrpc: '2.0', id, method, params: { name: CUA_TOOL_NAME, arguments: { limit: SESSION_LIMIT } } }
      } else throw new Error(FAILURE)
      pending = { id, method, signal: options?.signal }
      try { await stdio.send(outbound, options) }
      catch { failFrame(); throw new Error(FAILURE) }
    },
    onMessage(listener) {
      return stdio.onMessage((message) => {
        // Drop all reverse RPC and notifications, even request/response hybrids.
        const request = pending
        if (phase === 'closed' || !request || 'method' in message || message.id !== request.id) return
        pending = undefined
        if (request.signal?.aborted) return
        const value = 'result' in message && !('error' in message) ? message.result : undefined
        const result = request.method === 'initialize' ? projectInitialize(value)
          : request.method === 'tools/list' ? projectDiscovery(value) : projectSessions(value)
        if (!result) {
          listener({ jsonrpc: '2.0', id: request.id, error: { code: -32603, message: FAILURE } })
          if (request.method !== 'tools/call') failFrame()
          return
        }
        if (request.method === 'initialize') phase = 'initialized'
        if (request.method === 'tools/list') phase = 'ready'
        listener({ jsonrpc: '2.0', id: request.id, result })
      })
    },
    onError(listener) { return stdio.onError(() => listener(new Error(FAILURE))) },
    onClose(listener) { return stdio.onClose(listener) },
    close
  }
}
