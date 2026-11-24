import type { NativeBusinessContext, NativeBusinessDomain } from './types'
import type { SessionCommandInfo, SessionCommandTarget, PiChangelog } from '../../../shared/slash-command-protocol'
import { isRetiredSlashCommand, RETIRED_SLASH_COMMAND_NOTICE } from '../../../shared/slash-commands'
import { NATIVE_CHANGELOG_MAX_BYTES, NATIVE_P4_COMMAND_NAVIGATION as NAVIGATION, NATIVE_P4_COMMAND_OPERATIONS, nativeP4CommandCatalog, parseNativeP4CommandArgs, parseNativeP4Slash,
  sameNativeP4CommandScope, type NativeCommandChangelog, type NativeP4CommandScope, type NativeP4CommandResult } from '../../../shared/desktop-protocol/native-p4-commands'

/** Captured synchronously from an ALREADY ACTIVE backend/client. The private
 * composition retains original backend/client/owner/selection/run/leaf identities.
 * assertCurrent rejects A→B→A; numeric peer revisions alone grant no authority. */
export interface NativeP4CommandLease {
  scope: NativeP4CommandScope
  statusText: string
  assertCurrent(): void
  /** Must check real prompt/steer/abort/completion/checkpoint and queue pending. */
  assertIdle(ownControl?: boolean): void
  /** Bind the captured backend/client through Bridge capabilityControl with its
   * beforeInvoke guard (assertCurrent + idle), retaining the original Promise. */
  compact(instructions: string | undefined, assertOperationCurrent?: () => void): Promise<void>
}
export interface NativeP4CommandsPorts {
  captureExisting(context: NativeBusinessContext): NativeP4CommandLease | null
  /** Explicit existing-client metadata RPCs only; constructors/list stay cache-only. */
  prepareExisting?(context: NativeBusinessContext): Promise<NativeP4CommandLease | null>
  clipboardAvailable?: boolean
  readChangelog?(context: NativeBusinessContext): Promise<PiChangelog>
  executeDesktopCommand(rawSlash: string, lease: NativeP4CommandLease, context: NativeBusinessContext): Promise<string>
}
/** Existing public Bridge APIs, deliberately excluding connect, prompt, auth and
 * raw exportHtml. exportSessionForCommand owns writer retention/no-replace/unknown
 * quarantine and preserves SDK event processing; no second file state is added. */
export interface NativeP4CommandBridge {
  withSessionOperation<T>(operation: () => T | Promise<T>): Promise<T>
  getSessionCommandInfo(target: SessionCommandTarget, ownerId: number, nativeGuard?: () => void): Promise<SessionCommandInfo>
  copyLastAssistantText(target: SessionCommandTarget, ownerId: number, nativeGuard?: () => void): Promise<boolean>
  exportSessionForCommand(target: SessionCommandTarget, path: string | undefined, ownerId: number, nativeGuard?: () => void): Promise<string>
  renameSession(name: string, path?: string, intent?: { assertCurrent(): void; beforeMutation(): void; committed(): void }): Promise<void>
}
const display = (text: string, scope?: NativeP4CommandScope): NativeP4CommandResult => ({ status: 'display',
  text: text.slice(0, 16000).replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g, ''), ...(scope ? { scope } : {}) })
function projectChangelog({ version, markdown }: PiChangelog): NativeCommandChangelog {
  if (!version || version.length > 128 || /[^\w.+-]/.test(version)) throw new Error('Invalid Pi version')
  // Keep a UTF-8-safe prefix within the native reading surface's byte budget.
  const bytes = Buffer.from(markdown.replace(/\r\n?/g, '\n').replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/g, ''), 'utf8')
  let end = Math.min(bytes.length, NATIVE_CHANGELOG_MAX_BYTES)
  while (end < bytes.length && (bytes[end] & 0xc0) === 0x80) end--
  const text = bytes.toString('utf8', 0, end)
  if (!text.trim()) throw new Error('Empty Pi changelog')
  return { version, markdown: text, truncated: end < bytes.length }
}
const retiredCommand = (): NativeP4CommandResult => ({ status: 'unsupported', text: RETIRED_SLASH_COMMAND_NOTICE })
const unavailable = (): NativeP4CommandResult => ({ status: 'unavailable', text: '当前已有后端或原选择未确认；未启动新后端。' })
/** Publication is a settled positive fact even when its display intent retires.
 * Reject stale UI delivery while retaining that fact in the original operation error. */
function assertCommandDisplayCurrent(name: string, result: string, check: () => void): void {
  try { check() } catch (error) {
    if (name === 'export') throw new Error(`已导出到 ${result}；显示所属意图已退休：${error instanceof Error ? error.message : 'owner retired'}`)
    throw error
  }
}

/** Composition adapter: there is currently no generic AgentBridge.executeDesktopCommand
 * API. Bind these actual public methods plus a private captured lease at the root. */
export function createNativeP4DesktopCommandExecutor(bridge: NativeP4CommandBridge): NativeP4CommandsPorts['executeDesktopCommand'] {
  return async (raw, lease, context) => {
    const parsed = parseNativeP4Slash(raw)
    if (!parsed) throw new Error('Resource commands remain SDK-owned')
    const { name, argument } = parsed
    const check = () => { context.assertCurrent(); lease.assertCurrent() }
    check()
    const target: SessionCommandTarget = { cwd: lease.scope.cwd, sessionPath: lease.scope.sessionPath,
      sessionId: lease.scope.sessionId, backendId: lease.scope.backendId }
    // Existing Bridge reservation survives the actual Promise, including retirement.
    return bridge.withSessionOperation(async () => {
      check()
      let result: string
      switch (name) {
        case 'session': {
          // Bind every stats RPC to the originally selected, idle existing client.
          const idle = () => { check(); lease.assertIdle() }
          idle()
          const info = await bridge.getSessionCommandInfo(target, context.ownerId, idle)
          idle()
          result = JSON.stringify(info)
          break
        }
        case 'copy': result = await bridge.copyLastAssistantText(target, context.ownerId, check) ? '已复制最后一条助手正文。' : '当前分支暂无助手正文。'; break
        case 'export':
          lease.assertIdle()
          result = await bridge.exportSessionForCommand(target, argument || undefined, context.ownerId, check); break
        case 'name':
          if (!argument) { result = (await bridge.getSessionCommandInfo(target, context.ownerId, check)).sessionName ?? '会话名称未知'; break }
          lease.assertIdle()
          if (!target.sessionPath) throw new Error('Saved session target required')
          await bridge.renameSession(argument, target.sessionPath, { assertCurrent: check,
            beforeMutation() { check(); lease.assertIdle(true) }, committed() {} })
          result = '已提交会话名称。'; break
        case 'compact': lease.assertIdle(); await lease.compact(argument || undefined, context.assertCurrent); result = '压缩操作已收口。'; break
        default: throw new Error('Unsupported desktop command')
      }
      // Successful mutations may intentionally change leaf/revision. The original
      // Bridge enforces publication; outer context still rejects stale selection.
      assertCommandDisplayCurrent(name, result, () => {
        context.assertCurrent()
        if (!['compact', 'name'].includes(name)) lease.assertCurrent()
      })
      return result
    })
  }
}

/** Call ONLY for a real Composer Send, before attachment/reference preparation.
 * null means SDK-owned resource/prose. All known cores are consumed, including
 * invalid arguments, unavailable scopes and unsupported commands. The caller
 * leaves the original draft and attachment/reference IDs untouched. */
export async function executeNativeP4ComposerCommand(ports: NativeP4CommandsPorts,
  domain: Pick<NativeBusinessDomain, 'execute'>, rawSlash: string, context: NativeBusinessContext): Promise<NativeP4CommandResult | null> {
  if (isRetiredSlashCommand(rawSlash)) { context.assertCurrent(); return retiredCommand() }
  const parsed = parseNativeP4Slash(rawSlash)
  if (!parsed) return null
  context.assertCurrent()
  let lease = parsed.name === 'changelog' || NAVIGATION[parsed.name] ? null : ports.captureExisting(context)
  // A real Send is the explicit preparation intent. Pure local/status commands
  // remain cache-only; unknown resources never prepare or connect a backend.
  if (!lease && ['session', 'name', 'compact', 'export'].includes(parsed.name) && ports.prepareExisting) {
    lease = await ports.prepareExisting(context)
    context.assertCurrent()
  }
  lease?.assertCurrent()
  const value = await domain.execute('execute', { rawSlash, ...(lease ? { scope: { ...lease.scope } } : {}) }, context)
  if (!value || typeof value !== 'object' || !('text' in value) || typeof value.text !== 'string'
    || value.text.length > 16000 || !('status' in value) || !['display', 'unsupported', 'unavailable'].includes(String(value.status))) throw new Error('Invalid native command projection')
  return value as NativeP4CommandResult
}

export function createNativeP4CommandsDomain(ports: NativeP4CommandsPorts): Omit<NativeBusinessDomain, 'domain'> & { readonly domain: 'commands' } {
  let retired = false
  let pending: Promise<unknown> | undefined
  const catalog = () => nativeP4CommandCatalog({ clipboardAvailable: ports.clipboardAvailable })
  return {
    domain: 'commands', operations: NATIVE_P4_COMMAND_OPERATIONS, parse: parseNativeP4CommandArgs,
    retire() { retired = true },
    async shutdown() { if (pending) await Promise.allSettled([pending]) },
    async execute(operation, raw, context): Promise<NativeP4CommandResult> {
      const args = parseNativeP4CommandArgs(operation, raw)
      const check = () => { context.assertCurrent(); if (retired) throw new Error('Command owner retired') }
      check()
      if (operation === 'prepare') {
        if (pending) throw new Error('Command still pending')
        if (!ports.prepareExisting) return unavailable()
        const work = ports.prepareExisting({ ...context, assertCurrent: check })
        pending = work
        try {
          const lease = await work; check(); lease?.assertCurrent()
          return lease ? { ...display(lease.statusText, { ...lease.scope }), commands: catalog() } : unavailable()
        } finally { if (pending === work) pending = undefined }
      }
      if (operation === 'list') {
        const lease = ports.captureExisting(context)
        const target = context.target
        lease?.assertCurrent()
        const scope = lease && target && target.cwd === lease.scope.cwd && target.sessionPath === lease.scope.sessionPath
          && target.sessionId === lease.scope.sessionId && target.selectionRevision === lease.scope.selectionRevision ? { ...lease.scope } : undefined
        return { ...display('核心命令由原生消费；资源命令继续交 SDK。', scope), commands: catalog() }
      }
      if (isRetiredSlashCommand(args.rawSlash!)) return retiredCommand()
      const parsed = parseNativeP4Slash(args.rawSlash!)!
      if (pending) throw new Error('Command still pending')
      if (/[\r\n\u2028\u2029\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/.test(parsed.argument)) return display('命令参数含非法控制字符；原草稿与附件保留。')
      const entry = catalog().find(c => c.name === parsed.name)!
      if (parsed.name === 'copy' && ports.clipboardAvailable === false) return { status: 'unsupported', text: '当前宿主未提供系统剪贴板端口。' }
      if (entry.availability === 'unsupported') return { status: 'unsupported', text: `/${entry.name} 原生入口待接入；原草稿与附件保留。` }
      if (!['name', 'compact', 'export', 'model', 'thinking', 'login', 'logout', 'plan', 'yolo'].includes(parsed.name) && parsed.argument) return display('此命令无需参数；原草稿与附件保留。')
      const navigation = NAVIGATION[parsed.name]
      if (navigation) {
        if (parsed.argument.length > 4096) return display('导航参数过长；原草稿与附件保留。')
        if (parsed.name === 'plan' && !['', 'on', 'start', 'exit', 'off'].includes(parsed.argument.toLowerCase())) return display('用法：/plan start 或 /plan exit')
        if (parsed.name === 'yolo' && !['', 'on', 'start', 'off', 'exit'].includes(parsed.argument.toLowerCase())) return display('用法：/yolo on 或 /yolo off')
        check()
        return { ...display(parsed.name === 'quit' ? '请求沿草稿、输入法及所属连接关闭屏障退出。'
          : '已请求原生入口；参数动作等待所属页真实快照，认证与信任仍须明确点击。'),
          navigation: { kind: navigation, target: context.target ? { ...context.target } : null,
            ownerId: context.ownerId, intentRevision: context.intentRevision,
            ...(parsed.argument ? { argument: parsed.argument } : {}),
            ...(['login', 'logout'].includes(parsed.name) ? { authIntent: parsed.name as 'login' | 'logout' } : {}) } }
      }
      if (parsed.name === 'help') return { ...display('选择目录项、输入参数，再点击执行。'), commands: catalog() }
      if (parsed.name === 'credits') return display('Pion · MIT License。第三方依赖、字体和素材遵循各自许可；完整发行许可门继续保留。')
      if (parsed.name === 'changelog') {
        if (/[\r\n\u2028\u2029\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/.test(args.rawSlash!)) {
          return display('命令参数含非法控制字符；原草稿与附件保留。')
        }
        if (!ports.readChangelog || !context.target || args.scope) return unavailable()
        const work = ports.readChangelog({ ...context, assertCurrent: check })
        pending = work
        try {
          const value = await work
          check()
          return { ...display(`Pi SDK ${value.version}`), changelog: projectChangelog(value) }
        } finally { if (pending === work) pending = undefined }
      }
      const lease = ports.captureExisting(context)
      if (!lease) return unavailable()
      lease.assertCurrent()
      const target = context.target
      if (!target || target.cwd !== lease.scope.cwd || target.sessionPath !== lease.scope.sessionPath
        || target.sessionId !== lease.scope.sessionId || target.selectionRevision !== lease.scope.selectionRevision) return unavailable()
      if (parsed.name === 'status') return display(lease.statusText, lease.scope)
      // Every existing-runtime command, including reads, requires the exact scope
      // from a prior status reply. Composer routing obtains the same private scope.
      if (!args.scope || !sameNativeP4CommandScope(args.scope, lease.scope)) return unavailable()
      const work = ports.executeDesktopCommand(args.rawSlash!, lease, { ...context, assertCurrent: check })
      pending = work
      try {
        const result = await work
        assertCommandDisplayCurrent(parsed.name, result, check)
        // Keep the complete typed SDK projection or reject it; never slice its JSON.
        if (parsed.name === 'session') return result.length <= 16000 ? { status: 'display', text: result } : unavailable()
        return display(result)
      }
      finally { if (pending === work) pending = undefined }
    }
  }
}
