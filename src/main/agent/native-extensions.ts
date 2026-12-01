import { createRequire } from 'node:module'
import { pathToFileURL } from 'node:url'
import {
  createCodemodeExtension, createMcpExtension, createToolSearchExtension, getAgentDir,
  type ExtensionAPI, type ExtensionContext, type ExtensionFactory, type ExtensionToolContext, type McpServerEntry, type ToolDefinition,
  type ToolResultEvent, type ToolResultEventResult,
  type InlineExtension, type McpExtensionOptions
} from '@earendil-works/pi-coding-agent'
import { collectToolImages } from '../../shared/tool-images'
import { auditedMcpModulePath, cuaDriverCommand, isRawCuaDriverMcp, nativeMcpNamespaceKey, readCanonicalMcpConfiguration } from './capability-mcp'
import { createCuaMcpTransport, CUA_TIMEOUT_SECONDS, CUA_TOOL_NAME } from './cua-mcp-transport'
import type { createMcpStatusObserver } from './mcp-status-observer'

export const NATIVE_SCRIPT_MAX_MODEL_CALLS = 8
export const NATIVE_SCRIPT_DEADLINE_MS = 5 * 60 * 1000
const MAX_RESULT_TEXT = 64 * 1024
const MODEL_CALL_METHODS = new Set(['classify', 'generateImages', 'complete', 'stream', 'streamSimple'])
const MCP_RESOURCE_TOOLS = new Set(['list_mcp_resources', 'list_mcp_resource_templates', 'read_mcp_resource'])

/** Bound model/display content, leaving the SDK's programmatic result intact.
 * Arbitrary base64 embedded in text/store/arguments is not detected. */
function safeNativeResult(event: Pick<ToolResultEvent, 'content' | 'details' | 'structuredContent'>): ToolResultEventResult {
  let preview: ToolResultEventResult
  try {
    preview = projectNativeResult(event)
  } catch {
    // An invalid extension payload must not throw from tool_result: the SDK would fail open.
    preview = { content: [{ type: 'text', text: '原生工具输出无法安全预览，已省略。' }], details: {} }
  }
  // SDK 1.4 drops structuredContent when a hook replaces content alone. MCP
  // scripts receive the original CallToolResult, independent of preview limits.
  return { ...preview, ...(event.structuredContent === undefined ? {} : { structuredContent: event.structuredContent }) }
}

function projectNativeResult(event: Pick<ToolResultEvent, 'content' | 'details'>): ToolResultEventResult {
  const { images, notice } = collectToolImages(event.content)
  const accepted = new Map(images.map((image) => [image.partIndex, image]))
  const content: NonNullable<ToolResultEventResult['content']> = []
  let remaining = MAX_RESULT_TEXT
  let shortened = event.content.length > 128
  for (let index = 0; index < Math.min(event.content.length, 128); index++) {
    const part = event.content[index]
    if (part.type === 'text') {
      const text = part.text.slice(0, remaining)
      shortened ||= text.length !== part.text.length
      remaining -= text.length
      if (text) content.push({ type: 'text', text })
    } else if (part.type === 'image') {
      const image = accepted.get(index)
      if (image) content.push({ type: 'image', data: image.data, mimeType: image.mimeType })
    }
  }
  if (notice || shortened) content.push({ type: 'text', text: '部分输出因安全预览或长度限制已省略；原生脚本图片的 OS 临时原图路径可能在输出文字中。' })
  const details: { summary?: string; calls?: Record<string, string | number>[] } = {}
  if (event.details && typeof event.details === 'object') {
    const source = event.details as Record<string, unknown>
    if (typeof source.summary === 'string') details.summary = source.summary.slice(0, 4096)
    if (Array.isArray(source.calls)) details.calls = source.calls.slice(0, 128).map((call: unknown) => {
      const projected: Record<string, string | number> = {}
      if (!call || typeof call !== 'object') return projected
      const row = call as Record<string, unknown>
      for (const key of ['id', 'name', 'status', 'error']) {
        if (typeof row[key] === 'string') projected[key] = row[key].slice(0, key === 'error' ? 2048 : 256)
      }
      for (const key of ['durationMs', 'cost']) {
        if (typeof row[key] === 'number' && Number.isFinite(row[key])) projected[key] = row[key]
      }
      return projected
    })
  }
  // isError and usage remain authoritative SDK fields, not recomputed or reported a second time.
  return { content, details }
}

/** Copy descriptors without reading getters. Only the separate facade's slots are
 * configurable, so wrapped methods can differ from frozen source data properties. */
function nativeFacadeTarget<T extends object>(source: T): T {
  const target = Object.create(Object.getPrototypeOf(source)) as T
  for (const property of Reflect.ownKeys(source)) {
    const descriptor = Object.getOwnPropertyDescriptor(source, property)
    if (descriptor) Object.defineProperty(target, property, { ...descriptor, configurable: true })
  }
  return target
}

/** A fresh registry facade per invocation: preserve private-field method receivers. */
function scopedModelRegistry(registry: ExtensionToolContext['modelRegistry'], signal: AbortSignal) {
  let calls = 0
  return new Proxy(nativeFacadeTarget(registry), {
    get(_target, property) {
      const value: unknown = Reflect.get(registry, property, registry)
      if (typeof value !== 'function') return value
      if (!MODEL_CALL_METHODS.has(String(property))) return value.bind(registry)
      return (model: unknown, context: unknown, options?: Record<string, unknown>) => {
        if (signal.aborted) throw new Error('Native script cancelled; no new model request started')
        if (calls >= NATIVE_SCRIPT_MAX_MODEL_CALLS) throw new Error('Native script model-call budget exhausted (8 calls)')
        const optionSignal = options?.signal
        const combined = optionSignal instanceof AbortSignal ? AbortSignal.any([signal, optionSignal]) : signal
        if (combined.aborted) throw new Error('Native script model request cancelled before dispatch')
        calls++
        // No retry/fallback, no runtime mutation, and no separate usage reporting.
        return value.call(registry, model, context, { ...options, signal: combined })
      }
    }
  })
}

function boundedCodemode(definition: ToolDefinition): ToolDefinition {
  return {
    ...definition,
    async execute(id, params, parentSignal, onUpdate, ctx) {
      const controller = new AbortController()
      const abort = () => controller.abort(parentSignal?.reason ?? new Error('Native script cancelled'))
      parentSignal?.addEventListener('abort', abort, { once: true })
      if (parentSignal?.aborted) abort()
      const timer = setTimeout(() => controller.abort(new Error('Native script reached the five-minute host deadline')), NATIVE_SCRIPT_DEADLINE_MS)
      const signal = controller.signal
      try {
        if (signal.aborted) throw signal.reason
        let registry: ExtensionToolContext['modelRegistry'] | undefined
        const scopedContext = new Proxy(nativeFacadeTarget(ctx), {
          get(_target, property) {
            // Keep SDK getters lazy and re-run their active-runtime checks on every read.
            const value: unknown = Reflect.get(ctx, property, ctx)
            if (property === 'modelRegistry') return registry ??= scopedModelRegistry(value as ExtensionToolContext['modelRegistry'], signal)
            return typeof value === 'function' ? value.bind(ctx) : value
          }
        })
        // Keep the SDK tool/RPC pending until its original execute settles. Throwing on
        // abort would discard the SDK result's usage in runToolCall's error conversion.
        // SDK sandbox abort can return while registry/auth work is still pending;
        // only usage already collected by that SDK result is available here.
        const result = await definition.execute(id, params, signal, onUpdate ? (update) => {
          if (!signal.aborted) onUpdate({ ...update, ...safeNativeResult(update) })
        } : undefined, scopedContext)
        if (signal.aborted) return {
          content: [{ type: 'text', text: '原生脚本已请求取消，SDK 执行已返回；尚未回报的用量未知，底层请求与收费停止状态仍待服务确认。' }],
          details: undefined, isError: true,
          // Sole usage carrier: preserve only usage actually included by the SDK.
          // Never publish late script output, structured data or partial-call rows.
          ...(result.usage ? { usage: result.usage } : {})
        }
        return { ...result, ...safeNativeResult(result) }
      } finally {
        clearTimeout(timer)
        parentSignal?.removeEventListener('abort', abort)
        controller.abort(new Error('Native script invocation finished'))
      }
    }
  }
}

function guardedNativeFactory(factory: ExtensionFactory, toolName: 'codemode' | 'mcp'): ExtensionFactory {
  return (pi) => {
    // Codemode's execute wrapper already projects progress and its final result.
    // Only MCP needs a result hook for dynamically registered/resource tools.
    if (toolName === 'mcp') pi.on('tool_result', (event) => {
      if (!event.toolName.startsWith('mcp__') && !MCP_RESOURCE_TOOLS.has(event.toolName)) return
      return safeNativeResult(event)
    })
    const intercepted = new Proxy(pi, {
      get(target, property) {
        if (property === 'registerTool' && toolName === 'codemode') {
          return ((tool: ToolDefinition) => target.registerTool(tool.name === 'codemode' ? boundedCodemode(tool) : tool)) as ExtensionAPI['registerTool']
        }
        const value: unknown = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      }
    })
    return factory(intercepted)
  }
}

/** SDK 1.4's internal createToolNameMatcher: only * is special; all other
 * characters are literal. Shared by selection expansion and execution ceilings. */
export function createPionToolNameMatcher(entries: readonly string[]): (name: string) => boolean {
  const names = new Set(entries.filter((entry) => !entry.includes('*')))
  const patterns = entries.filter((entry) => entry.includes('*')).map((entry) => new RegExp(`^${entry
    .split('*').map((part) => part.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*')}$`))
  return (name) => names.has(name) || patterns.some((pattern) => pattern.test(name))
}

/** Initialize before MCP's session_start, and filter declarations after it.
 * This is an execution ceiling, not a sandbox or replacement for permission/plan guards.
 * Pass the raw effective settings without altering Pi's native activation defaults.
 * SDK getDefaultTools() resolves modifiers away, including negative wildcard entries.
 */
export function createPionNativeLoadoutBoundary(entries: readonly string[] | undefined): {
  capture: ExtensionFactory; declarations: ExtensionFactory; initialize: (tools: readonly string[]) => void
  allowed: (name: string) => boolean
} {
  const explicit = entries !== undefined
  const empty = entries?.length === 0
  // SDK resolves all plain entries first, then applies modifiers in list order.
  const ordered = entries ? [
    ...entries.filter((entry) => !entry.startsWith('+') && !entry.startsWith('-')),
    ...entries.filter((entry) => entry.startsWith('+') || entry.startsWith('-'))
  ] : []
  const expressions = ordered.map((entry) => {
    const remove = entry.startsWith('-')
    const pattern = entry.startsWith('+') || remove ? entry.slice(1) : entry
    return { remove, pattern, match: createPionToolNameMatcher([pattern]) }
  })
  let initial: Set<string> | undefined
  const allowed = (name: string): boolean => {
    if (!explicit) return true
    if (!initial || empty) return false
    // +only is NOT a whitelist: retain the SDK's resolved initial coding/default set.
    // Only explicit mcp__ patterns may grant late MCP tools; SDK's special MCP
    // retention rule must not turn a user's subset into unlimited MCP execution.
    let permit = initial.has(name)
    for (const expression of expressions) {
      if (!expression.match(name)) continue
      if (expression.remove) permit = false
      else if (initial.has(name) || (name.startsWith('mcp__') && expression.pattern.startsWith('mcp__'))) permit = true
    }
    return permit
  }
  const filter = (pi: ExtensionAPI) => {
    if (!explicit) return
    const active = pi.getActiveTools()
    const retained = active.filter(allowed)
    if (retained.length !== active.length) pi.setActiveTools(retained)
    // Never add tools: tree navigation, temporary hides and plan mode retain their
    // own active selection. Dynamic registration may add only tools within ceiling.
  }
  return {
    // runtime-host invokes this before RPC binds extensions. Inline extensions
    // are loaded after builtins by SDK regardless of extensionFactories order.
    initialize: (tools) => { initial ??= new Set(tools) },
    allowed,
    capture: (pi) => {
      // Never capture here: SDK runs builtin MCP handlers before inline ones.
      // An explicit boundary not initialized by the host must remain fail-closed.
      pi.on('tool_call', (event) => {
        if (allowed(event.toolName)) return
        return { block: true, reason: `Tool ${event.toolName} is outside the initial Pion defaultTools loadout.` }
      })
    },
    declarations: (pi) => {
      pi.on('session_start', () => filter(pi))
      pi.on('session_tree', () => filter(pi))
      pi.on('before_agent_start', (event) => {
        filter(pi)
        if (explicit) {
          const active = new Set(pi.getActiveTools())
          event.systemPromptOptions.selectedTools = event.systemPromptOptions.selectedTools.filter((name) => allowed(name) && active.has(name))
        }
      })
    }
  }
}

/** SDK reports and swallows shutdown-handler errors. Retain the original close
 * outcome outside that dispatch, so a replacement cannot start new connections
 * after a failed/unknown native close. This is not a remote physical-stop receipt. */
export function createPionNativeMcpCloseBarrier() {
  let started = false
  let closing = false
  let failed = false
  const operations: Promise<void>[] = []
  const assertClosed = async (): Promise<void> => {
    if (!started) return // A disabled/replaced factory never owned a session.
    if (!closing) throw new Error('原生 MCP 尚无收尾回执；未启动替代运行时。')
    await Promise.all(operations)
    if (failed) throw new Error('原生 MCP 收尾失败；未启动替代运行时。')
  }
  return {
    async start(): Promise<void> {
      // ResourceLoader may also reload through a trusted extension. The same
      // native factory must not bypass the close fence on that path either.
      if (started) await assertClosed()
      operations.length = 0
      closing = false
      started = true
    },
    close(operation: () => unknown): Promise<void> {
      closing = true
      let result: unknown
      try { result = operation() }
      catch { failed = true; result = Promise.reject(new Error('原生 MCP 收尾失败；未启动替代运行时。')) }
      const pending = Promise.resolve(result).then(() => undefined, () => {
        failed = true
        throw new Error('原生 MCP 收尾失败；未启动替代运行时。')
      })
      operations.push(pending)
      void pending.catch(() => undefined)
      return pending
    },
    assertClosed
  }
}

type NativeMcpCloseBarrier = ReturnType<typeof createPionNativeMcpCloseBarrier>
export interface PionNativeMcpPolicy {
  loadConfig: NonNullable<McpExtensionOptions['loadConfig']>
  registrations: (entries: ReturnType<ExtensionAPI['getMcpServers']>) => ReturnType<ExtensionAPI['getMcpServers']>
  closeBarrier: NativeMcpCloseBarrier
}

function nativeMcpFactory(policy?: PionNativeMcpPolicy): ExtensionFactory {
  // A new SDK extension instance on /reload still has the same Pion policy
  // snapshot. It must not reuse the admission spent by the old instance.
  let cuaAttempted = false
  return (pi) => {
    type TransportFactory = NonNullable<McpExtensionOptions['createTransport']>
    type UpdateConfig = NonNullable<McpExtensionOptions['updateConfig']>
    let blockedNamespaces = new Set<string>()
    let config: ReturnType<PionNativeMcpPolicy['loadConfig']> | undefined
    let admitted: McpServerEntry | undefined
    let transport: ReturnType<TransportFactory> | undefined
    let defaultTransport: TransportFactory | undefined
    let retiring = false
    let closePromise: Promise<void> | undefined
    const prepare = async (ctx: ExtensionContext) => {
      // Match Pi's canonical config when the runtime has no capabilities file.
      const loaded = policy ? policy.loadConfig(ctx) : readCanonicalMcpConfiguration({
        cwd: ctx.cwd, agentDir: getAgentDir(), projectTrusted: ctx.isProjectTrusted()
      })
      // Keep reservations even for disabled/rejected rows and literal aliases.
      blockedNamespaces = new Set(loaded.servers.filter(isRawCuaDriverMcp).map(({ name }) => nativeMcpNamespaceKey(name)))
      const servers = loaded.servers.filter((entry) => !blockedNamespaces.has(nativeMcpNamespaceKey(entry.name)))
      const candidates = loaded.servers.filter((entry) => entry.config.enabled === true && cuaDriverCommand(entry))
      // Restricted stdio requires the host's cross-runtime close barrier.
      const filtered = { ...loaded, servers }
      if (!policy || candidates.length !== 1) { config = filtered; return }
      if (cuaAttempted) {
        config = { ...filtered, errors: [...filtered.errors, '受限 Cua Driver MCP 需要新的准入。'] }
        return
      }
      try {
        // SDK's public createTransport option has no default-factory argument.
        // Use the same pinned module as its lazy runtime for non-Cua entries.
        const runtime = await import(/* @vite-ignore */ pathToFileURL(auditedMcpModulePath('runtime.js')).href) as {
          createDefaultTransport?: TransportFactory
        }
        if (typeof runtime.createDefaultTransport !== 'function') throw new Error()
        defaultTransport = runtime.createDefaultTransport
        const entry = candidates[0]
        admitted = { ...entry, config: { ...entry.config, timeout: CUA_TIMEOUT_SECONDS,
          exposure: 'hidden', toolExposure: { [CUA_TOOL_NAME]: 'direct' } } }
        servers.push(admitted)
      } catch {
        config = { ...filtered, errors: [...filtered.errors, '受限 Cua Driver MCP 运行时不可用；已跳过该连接。'] }
        return
      }
      config = filtered
    }
    const retired = () => new Error('原生 MCP 已进入收尾；未重新启动旧运行时。')
    const requireConfig = () => {
      if (retiring) throw retired()
      if (!config) throw new Error('原生 MCP 配置尚未准入。')
      return config
    }
    const createTransport: TransportFactory = (entry, cwd, authProvider) => {
      requireConfig()
      if (entry !== admitted) {
        if (isRawCuaDriverMcp(entry) || blockedNamespaces.has(nativeMcpNamespaceKey(entry.name))) throw new Error('Cua Driver MCP 配置未获准。')
        return defaultTransport!(entry, cwd, authProvider)
      }
      if (cuaAttempted || authProvider || !('command' in entry.config)) throw new Error('受限 Cua Driver MCP 连接未获准，需要新的准入。')
      // Pi getClient() lazily reconnects failed/dropped connections with this
      // same factory. Spend the admission even if construction or start fails.
      cuaAttempted = true
      return transport = createCuaMcpTransport(entry.config.command)
    }
    const factory = createMcpExtension({
      loadConfig: requireConfig,
      // Pi reads this in createConnection, after its session_start loaded the
      // filtered config. No opt-in keeps the SDK's default factory untouched.
      get createTransport() { requireConfig(); return admitted ? createTransport : undefined },
      updateConfig: (entry, patch) => {
        if (isRawCuaDriverMcp(entry) || blockedNamespaces.has(nativeMcpNamespaceKey(entry.name))) throw new Error('请在 Pion 工具与能力设置中管理受限 Cua Driver。')
        const module = createRequire(import.meta.url)(auditedMcpModulePath('config.js')) as {
          updateMcpServerConfig: (path: string, name: string, patch: Parameters<UpdateConfig>[1], options: { override: boolean }) => void
        }
        module.updateMcpServerConfig(entry.override ?? entry.source, entry.name, patch, { override: entry.override !== undefined })
      }
    })
    // SDK replacement and its RPC caller both bind the same new runtime.
    // Memoize only this factory instance; a reload still needs the close fence.
    let startPromise: Promise<unknown> | undefined
    return factory(new Proxy(pi, {
      get(target, property) {
        if (property === 'getMcpServers') return () => {
          requireConfig()
          const entries = target.getMcpServers()
          // Recheck on mcp_servers_change as well as on session_start. Leaving
          // a disabled registration would let the SDK manager re-enable it.
          return (policy ? policy.registrations(entries) : entries).filter((entry) =>
            !isRawCuaDriverMcp(entry) && !blockedNamespaces.has(nativeMcpNamespaceKey(entry.name)))
        }
        if (property === 'on') return (event: string, handler: (...args: unknown[]) => unknown) => {
          const wrapped = event === 'session_start' ? (...args: unknown[]) => {
            if (retiring) return Promise.reject(retired())
            return startPromise ??= (async () => {
              await policy?.closeBarrier.start()
              if (retiring) throw retired()
              await prepare(args[1] as ExtensionContext)
              // Shutdown can arrive during previous close or runtime import.
              if (retiring) throw retired()
              return handler(...args)
            })()
          } : event === 'session_shutdown' ? (...args: unknown[]) => {
            retiring = true
            const shutdown = async () => {
              // SDK intentionally catches client-close errors internally. Keep
              // the restricted transport's own close Promise in the barrier.
              const current = transport
              try { await handler(...args) }
              finally { await current?.close() }
            }
            return closePromise ??= policy ? policy.closeBarrier.close(shutdown) : shutdown()
          } : handler
          return Reflect.apply(target.on, target, [event, wrapped])
        }
        const value: unknown = Reflect.get(target, property, target)
        return typeof value === 'function' ? value.bind(target) : value
      }
    }))
  }
}

/** Match CLI builtin identity/replacement rules; never share session-scoped MCP state. */
export function createPionNativeExtensions(
  observer?: Pick<ReturnType<typeof createMcpStatusObserver>, 'wrapNative'>,
  policy?: PionNativeMcpPolicy
): InlineExtension[] {
  const mcp = nativeMcpFactory(policy)
  return [
    { name: 'codemode', builtin: true, replaceable: true, factory: guardedNativeFactory(createCodemodeExtension({ models: true }), 'codemode') },
    { name: 'tool-search', builtin: true, replaceable: true, factory: createToolSearchExtension() },
    { name: 'mcp', builtin: true, replaceable: true, factory: guardedNativeFactory(observer ? observer.wrapNative(mcp) : mcp, 'mcp') }
  ]
}
