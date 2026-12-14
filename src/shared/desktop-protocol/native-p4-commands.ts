import { PI_RUNTIME_COMMANDS, DESKTOP_SLASH_COMMANDS, isRetiredSlashCommand, parseDesktopSlashCommand, PENDING_PI_SLASH_COMMAND_NAMES } from '../slash-commands'
import type { PiChangelog } from '../slash-command-protocol'

export const NATIVE_P4_COMMAND_OPERATIONS = ['list', 'prepare', 'execute'] as const
export interface NativeP4CommandScope {
  cwd: string; sessionPath?: string; sessionId: string; backendId: string
  selectionRevision: number; revision: number; leafId: string | null
}
export interface NativeP4CommandArgs { rawSlash?: string; scope?: NativeP4CommandScope; confirmed?: true }
export interface NativeP4CommandEntry { name: string; description: string; availability: 'available' | 'unsupported' }
export const NATIVE_COMMAND_NAVIGATION_KINDS = ['settings', 'models', 'thinking', 'auth', 'sessions', 'new-session', 'clone-session', 'fork-session', 'trust', 'quit', 'debug', 'hotkeys', 'plan', 'yolo', 'verify', 'usage'] as const
export type NativeCommandNavigationKind = typeof NATIVE_COMMAND_NAVIGATION_KINDS[number]
export const NATIVE_P4_COMMAND_NAVIGATION: Readonly<Partial<Record<string, NativeCommandNavigationKind>>> = {
  settings: 'settings', model: 'models', thinking: 'thinking', login: 'auth', logout: 'auth',
  new: 'new-session', resume: 'sessions', clone: 'clone-session', fork: 'fork-session', trust: 'trust', quit: 'quit', debug: 'debug', hotkeys: 'hotkeys',
  plan: 'plan', yolo: 'yolo', verify: 'verify', stats: 'usage'
}
/** Metadata only. The receiving UI binds its own original request/UI epoch before routing. */
export interface NativeCommandNavigation {
  kind: NativeCommandNavigationKind
  target: import('./native-conversation').NativeConversationTarget | null
  ownerId: number
  intentRevision: number
  argument?: string
  authIntent?: 'login' | 'logout'
}
export interface NativeCommandChangelog extends PiChangelog {
  truncated: boolean
}
export interface NativeP4CommandResult {
  status: 'display' | 'unsupported' | 'unavailable'
  text: string
  changelog?: NativeCommandChangelog
  navigation?: NativeCommandNavigation
  commands?: NativeP4CommandEntry[]
  scope?: NativeP4CommandScope
}
const LOCAL = [
  { name: 'help', description: '显示原生命令目录' },
  { name: 'status', description: '显示已有后端缓存状态' },
  { name: 'credits', description: '显示应用许可说明' }
]
export const NATIVE_P4_COMMAND_NAMES = [...DESKTOP_SLASH_COMMANDS.map(c => c.name), ...LOCAL.map(c => c.name)]
const IMPLEMENTED = new Set(['help', 'status', 'credits', 'keyword', 'session', 'name', 'compact', 'copy', 'export', 'changelog',
  'import', ...PI_RUNTIME_COMMANDS, ...Object.keys(NATIVE_P4_COMMAND_NAVIGATION)])
export function nativeP4CommandCatalog(options: { clipboardAvailable?: boolean } = {}): NativeP4CommandEntry[] {
  return [...DESKTOP_SLASH_COMMANDS, ...LOCAL].map(c => ({ name: c.name,
    description: NATIVE_P4_COMMAND_NAVIGATION[c.name] && !['quit', 'debug', 'new'].includes(c.name)
      ? `${c.description ?? c.name}（打开既有入口；变更沿页内明确操作）` : c.description ?? c.name,
    availability: IMPLEMENTED.has(c.name) && !PENDING_PI_SLASH_COMMAND_NAMES.includes(c.name)
      && !(c.name === 'copy' && options.clipboardAvailable === false) ? 'available' : 'unsupported' }))
}
/** Exact core names, including malformed/multiline arguments, are always consumed.
 * Unknown resource names retain SDK ownership. */
export function parseNativeP4Slash(text: string): { name: string; argument: string } | null {
  const core = parseDesktopSlashCommand(text)
  if (core) return core
  const match = text.trim().match(/^\/(help|status|credits)(?:\s+([\s\S]*))?$/i)
  return match ? { name: match[1].toLowerCase(), argument: (match[2] ?? '').trim() } : null
}
function object(v: unknown): Record<string, unknown> {
  if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('Invalid command arguments')
  return v as Record<string, unknown>
}
export function parseNativeP4CommandArgs(operation: string, value: unknown): NativeP4CommandArgs & { command?: ReturnType<typeof parseNativeP4Slash> } {
  const v = object(value)
  if (['list', 'prepare'].includes(operation) && Object.keys(v).length === 0) return {}
  if (operation !== 'execute' || Object.keys(v).some(k => !['rawSlash', 'scope', 'confirmed'].includes(k))
    || (v.confirmed !== undefined && v.confirmed !== true)
    || typeof v.rawSlash !== 'string') throw new Error('Invalid native command')
  const command = parseNativeP4Slash(v.rawSlash)
  if (!command && !isRetiredSlashCommand(v.rawSlash)) throw new Error('Invalid native command')
  let scope: NativeP4CommandScope | undefined
  if (v.scope !== undefined) {
    const s = object(v.scope)
    if (Object.keys(s).some(k => !['cwd', 'sessionPath', 'sessionId', 'backendId', 'selectionRevision', 'revision', 'leafId'].includes(k))
      || !['cwd', 'sessionId', 'backendId'].every(k => typeof s[k] === 'string' && (s[k] as string).length > 0 && !/[\x00-\x1f\x7f]/.test(s[k] as string))
      || (s.sessionPath !== undefined && (typeof s.sessionPath !== 'string' || !s.sessionPath.length || /[\x00-\x1f\x7f]/.test(s.sessionPath)))
      || !['selectionRevision', 'revision'].every(k => Number.isSafeInteger(s[k]) && (s[k] as number) >= 0)
      || !(s.leafId === null || (typeof s.leafId === 'string' && s.leafId.length > 0 && !/[\x00-\x1f\x7f]/.test(s.leafId)))) throw new Error('Invalid command scope')
    scope = { cwd: s.cwd as string, sessionId: s.sessionId as string, backendId: s.backendId as string,
      ...(s.sessionPath === undefined ? {} : { sessionPath: s.sessionPath as string }),
      selectionRevision: s.selectionRevision as number, revision: s.revision as number, leafId: s.leafId as string | null }
  }
  return { rawSlash: v.rawSlash, command, ...(v.confirmed ? { confirmed: true } : {}), ...(scope ? { scope } : {}) }
}
export function sameNativeP4CommandScope(a: NativeP4CommandScope, b: NativeP4CommandScope): boolean {
  return a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId && a.backendId === b.backendId
    && a.selectionRevision === b.selectionRevision && a.revision === b.revision && a.leafId === b.leafId
}
