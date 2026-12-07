import { COMPUTER_USE_AGENT_SOURCE_FIELD } from '../../../shared/computer-use-agent'
import { PLAN_READ_ONLY_BUILTIN_TOOL_NAMES } from '../../../shared/capabilities'
import { isAbsolute, relative, resolve, sep } from 'node:path'
import { NATIVE_TOOL_OUTPUT_BYTES, NATIVE_TOOL_OUTPUT_LINES, type NativeToolOutput, type NativeToolSummary } from '../../../shared/desktop-protocol/native-tool-summary'
import { historyRedacted } from './history-branch'

const ordinary = new Set<string>([...PLAN_READ_ONLY_BUILTIN_TOOL_NAMES, 'edit', 'write', 'bash', 'powershell'])
export const ordinaryToolName = (v: unknown): v is string => typeof v === 'string' && ordinary.has(v)
const record = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v)
const identity = (v: unknown): v is string => typeof v === 'string' && v.length > 0 && v.length <= 512 && !v.includes('\0')
export const privateToolDisplay = (v: unknown): boolean => record(v) && (v.parentToolCallId != null
  || ['widgetKey', 'widgetLines', 'source', 'private', 'tainted', 'screenshot', COMPUTER_USE_AGENT_SOURCE_FIELD]
    .some(key => Object.hasOwn(v, key)))

const GREP_NO_MATCH = 'No matches found'
const incompleteDisplay = (v: Record<string, unknown>) => Object.hasOwn(v, '_pionLiveTruncatedFields') || Object.hasOwn(v, '_pionDisplayTruncation')

function grepInput(args: unknown): boolean {
  if (!record(args) || !Object.hasOwn(args, 'pattern') || typeof args.pattern !== 'string') return false
  return Object.keys(args).every(key => {
    const value = args[key]
    switch (key) {
      // An exact echo of a caller value remains ambiguous on a replaceable tool.
      case 'pattern': case 'path': case 'glob': return typeof value === 'string' && value !== GREP_NO_MATCH
      case 'ignoreCase': case 'literal': return typeof value === 'boolean'
      case 'context': case 'limit': return typeof value === 'number' && Number.isFinite(value)
      default: return false
    }
  })
}

/** Display metadata only. The pinned SDK's grep zero-match branch emits one
 * fixed text part with absent details; actual match text always has a location
 * prefix. Attribute this to the tool report: correlation does not authenticate
 * a replaceable tool's implementation. Find/ls filenames and shell stdout can
 * collide with their apparent empty-result strings, so keep them generic. */
function summarizeToolOutput(result: Record<string, unknown>, grep: boolean, isError: boolean,
  incompleteEnvelope = false): NativeToolSummary | undefined {
  if (historyRedacted(result) || privateToolDisplay(result) || privateToolDisplay(result.details) || result.binary === true
    || (record(result.details) && result.details.binary === true)) return
  const { content } = result
  const incomplete = incompleteEnvelope || incompleteDisplay(result)
  if (typeof content === 'string') {
    return incomplete ? '输出已省略' : content.length ? '输出已省略（1 段文本）' : '无输出'
  }
  if (!Array.isArray(content) || content.length > 128) return
  let count = 0, incompleteParts = false
  for (const part of content) {
    if (!record(part) || privateToolDisplay(part) || part.binary === true || part.type !== 'text') return
    if (historyRedacted(part)) { incompleteParts = true; continue }
    if (typeof part.text !== 'string') return
    if (part.text.length) count++
    if (incompleteDisplay(part)) incompleteParts = true
  }
  if (incomplete || incompleteParts) return '输出已省略'
  if (!count) return '无输出'
  if (grep && !isError && result.details === undefined && content.length === 1) {
    const [part] = content
    if (part.text === GREP_NO_MATCH && Object.hasOwn(part, 'type') && Object.hasOwn(part, 'text')
      && Object.keys(part).length === 2) return '搜索报告：未找到匹配'
  }
  return `输出已省略（${count} 段文本）`
}

// Screen the complete received text before taking any prefix. These are
// conservative display exclusions, not authentication or a secret scanner.
const secretPath = /(?:^|[\s/\\'"=:])(?:\.env(?:[.\w-]*)|\.git|\.ssh|\.gnupg|\.aws|\.azure|\.kube|\.pi|\.codex|\.config|\.npmrc|\.netrc|\.pypirc|\.docker|\.git-credentials|auth\.json|id_(?:rsa|dsa|ecdsa|ed25519)|shadow|[^\s/\\'"=:]*(?:passwd|password|secret|credential|token)[^\s/\\'"=:]*)(?=$|[\s/\\'":;,=])|\.(?:pem|key|p12|pfx|jks|kdbx)(?=$|[\s/\\'":;,=])/iu
const credential = /-----BEGIN[ -]|\b(?:sk[-_][\w-]{8,}|gh[pousr]_[\w-]{8,}|github_pat_[\w-]{8,}|(?:AKIA|ASIA)[A-Z0-9]{16}|xox[baprs]-[\w-]+|Bearer\s+\S+)|(?:api[_ -]?key|access[_ -]?key|authorization|cookie|password|passwd|secret|(?:access|refresh|auth)[_ -]?token|client[_ -]?secret|private[_ -]?key|token)["']?\s*[:=]\s*\S|:\/\/[^\s/@]+:[^\s/@]+@|\beyJ[\w-]+\.[\w-]+\.[\w-]+/iu
const binaryText = /[\x00-\x08\x0b\x0c\x0e-\x1a\x1c-\x1f\x7f-\x9f\uD800-\uDFFF\uFFFD]|data:[^\s,]{0,128},|<svg\b|[A-Za-z0-9+/_-]{96,}={0,2}/iu
const nonTextSuffix = /\.(?:png|jpe?g|gif|webp|bmp|ico|svg|avif|heic|heif|tiff?|raw|mp4|webm|mov|mkv|avi|mp3|wav|ogg|flac|aac|pdf|docx?|xlsx?|pptx?|zip|gz|tgz|bz2|xz|7z|rar|tar|zst|exe|dll|so|dylib|bin|wasm|woff2?|ttf|otf|db|sqlite3?)(?:$|[\\/])/i
const scanLimit = 64 * 1024
const safeValue = (value: unknown): value is string => typeof value === 'string' && value.length <= 4096
  && !/[\p{Cc}\p{Cf}\uD800-\uDFFF]/u.test(value) && !secretPath.test(value) && !credential.test(value)

function previewInput(name: string, args: unknown, cwd: string): boolean {
  if (!record(args) || !isAbsolute(cwd) || !safeValue(cwd) || privateToolDisplay(args) || args.binary === true) return false
  if (name === 'bash' || name === 'powershell') {
    // Reject obvious credential/environment sources and indirections. Shell
    // output can still contain unrecognizable secrets, so expose only a preview.
    return Object.keys(args).every(key => key === 'command' || key === 'timeout')
      && (args.timeout === undefined || typeof args.timeout === 'number' && Number.isFinite(args.timeout))
      && safeValue(args.command) && !!args.command.trim()
      && !/[$`%~\\]|(?:^|[\s=<>])\/(?!dev\/null(?:\s|$))|(?:^|\/)\.\.(?:\/|\s|$)|\b(?:env|printenv|setenv|Get-ChildItem\s+Env:|Get-Item\s+Env:|gpg|keyring|security|credential|base64|xxd|hexdump)\b|(?:^|[;&|]\s*)(?:set|export)(?:\s|$)/i.test(args.command)
  }
  const keys: Record<string, string[]> = { read: ['path', 'offset', 'limit'], grep: ['path', 'pattern', 'glob', 'ignoreCase', 'literal', 'context', 'limit'],
    ls: ['path', 'limit'], find: ['path', 'pattern', 'limit'] }
  if (!Object.hasOwn(keys, name) || !Object.keys(args).every(key => keys[name].includes(key))) return false
  if (name === 'grep' && !grepInput(args) || name === 'find' && typeof args.pattern !== 'string') return false
  for (const [key, value] of Object.entries(args)) {
    if (key === 'path' || key === 'pattern' || key === 'glob') { if (!safeValue(value)) return false }
    else if (key !== 'ignoreCase' && key !== 'literal' && (typeof value !== 'number' || !Number.isSafeInteger(value))) return false
  }
  const path = args.path ?? (name === 'read' ? undefined : '.')
  if (!safeValue(path) || !path.trim() || /[\\%:]|^[@~]|(?:^|\/)\.\.(?:\/|$)/.test(path) || nonTextSuffix.test(path)) return false
  const within = relative(cwd, resolve(cwd, path))
  return within !== '..' && !within.startsWith(`..${sep}`) && !isAbsolute(within)
}

function previewOutput(name: string, result: Record<string, unknown>, isError: boolean): NativeToolOutput | undefined {
  const { content, details } = result
  // Canonical text part only. Do not carry unknown details, MIME, raw data,
  // SDK spill paths, or generic runtime error strings (which may quote args).
  if (!Array.isArray(content) || content.length !== 1 || !record(content[0])) return
  const part = content[0]
  if (historyRedacted(part) || Object.keys(part).length !== 2 || part.type !== 'text'
    || typeof part.text !== 'string' || part.text.length > scanLimit) return
  if (['mimeType', 'data', 'media', 'image', 'stdout', 'stderr', 'attachments', 'bytes'].some(key => Object.hasOwn(result, key))) return
  if (details !== undefined && (!record(details) || Object.keys(details).some(key =>
    !['truncation', 'fullOutputPath', 'entryLimitReached', 'resultLimitReached', 'matchLimitReached', 'linesTruncated'].includes(key)))) return
  const shell = name === 'bash' || name === 'powershell'
  // The pinned shell tool reports nonzero exit in its terminal text. Preserve
  // that report separately from clipping; do not infer an exit code from status.
  const exit = isError && shell ? /(?:^|\n\n)(Command exited with code -?\d{1,10})$/.exec(part.text) : null
  if (isError && !exit) return
  const truncated = record(details) && Object.keys(details).length > 0
  // A SDK-clipped result may omit evidence of credentials or name a private
  // spill path. Only harmless result-count limits can carry a preview.
  if (record(details) && (Object.hasOwn(details, 'truncation') || Object.hasOwn(details, 'fullOutputPath')
    || Object.hasOwn(details, 'linesTruncated') || shell && truncated)) return
  const normalized = part.text.replace(/\x1b\[[0-9;:]{0,64}m/g, '').replace(/\r\n?/g, '\n')
  if (binaryText.test(normalized) || normalized.includes('\x1b')) return
  const text = normalized.replace(/[\p{Cf}\u2028\u2029]/gu, '').replace(/\t/g, '    ')
  if (!text.trim() || secretPath.test(text) || credential.test(text)) return
  if (name === 'grep' && text.split('\n').some(line => line && !/^.+(?::\d+:|-\d+-) /.test(line))) return
  const status = exit?.[1]
  let bytes = status ? Buffer.byteLength(status) + 1 : 0, usedLines = status ? 2 : 1
  const body = status ? text.slice(0, -status.length).replace(/\n\n$/, '') : text
  let end = 0
  for (const point of body) {
    const cost = Buffer.byteLength(point)
    if (bytes + cost > NATIVE_TOOL_OUTPUT_BYTES || point === '\n' && usedLines === NATIVE_TOOL_OUTPUT_LINES) break
    bytes += cost; end += point.length
    if (point === '\n') usedLines++
  }
  const clipped = body.slice(0, end)
  return { version: 1, text: clipped && status ? `${clipped}\n${status}` : clipped || status || '',
    omitted: truncated || end !== body.length }
}

interface ToolDisplay { text: NativeToolSummary; output?: NativeToolOutput }
interface HistorySummary extends ToolDisplay { toolName: string }
const historySummaries = new WeakMap<object, ReadonlyMap<object, HistorySummary>>()
export const historyToolSummaries = (page: object) => historySummaries.get(page)
export function attachHistoryToolSummaries(page: object, rows: ReadonlyMap<object, HistorySummary>): void {
  if (rows.size) historySummaries.set(page, rows)
}
export function historyToolSummary(link: { name: string; call: Record<string, unknown>; result: Record<string, unknown>; assistant?: Record<string, unknown> }, cwd: string): HistorySummary | undefined {
  if (!ordinaryToolName(link.name) || historyRedacted(link.assistant) || historyRedacted(link.call)
    || privateToolDisplay(link.call) || privateToolDisplay(link.call.arguments)
    || link.result.role !== 'toolResult' || typeof link.result.isError !== 'boolean') return
  const text = summarizeToolOutput(link.result,
    link.name === 'grep' && !incompleteDisplay(link.call) && grepInput(link.call.arguments), link.result.isError)
  if (text !== undefined) {
    const output = text.startsWith('输出已省略（') && !privateToolDisplay(link.assistant) && !incompleteDisplay(link.call)
      && previewInput(link.name, link.call.arguments, cwd) ? previewOutput(link.name, link.result, link.result.isError) : undefined
    return { toolName: link.name, text, output }
  }
}

const liveSummaries = new WeakMap<object, ToolDisplay>()
export const liveToolSummary = (event: object) => liveSummaries.get(event)

interface Selection {
  target: { cwd: string; sessionPath: string | null }
  assertCurrent(): void
}

/** Only the bridge's source-scoped AgentEvent sink invokes this tracker. A
 * STATE replay or an end arriving after selection with no seen start has no
 * proof. Tombstones prevent duplicate/conflicting starts from regaining proof. */
export function createLiveToolSummaries() {
  let scope: { selection: Selection; backendId: string; revision: number; overflow: boolean } | undefined
  const calls = new Map<string, { name: string; grep: boolean; preview: boolean } | null>()
  const clear = () => { scope = undefined; calls.clear() }
  return {
    clear,
    observe(event: unknown, selection: Selection | null) {
      if (scope && scope.selection !== selection) clear()
      if (!selection || !record(event) || !record(event._pionLive)) return
      const { cwd, sessionPath, backendId, revision } = event._pionLive
      // No guess for old/unbound allocations or a foreign cwd/path.
      if (!selection.target.sessionPath || cwd !== selection.target.cwd || sessionPath !== selection.target.sessionPath
        || !identity(backendId) || typeof revision !== 'number' || !Number.isSafeInteger(revision) || revision < 1) return
      try { selection.assertCurrent() } catch { clear(); return }
      if (!scope || scope.backendId !== backendId) {
        calls.clear()
        scope = { selection, backendId, revision: 0, overflow: false }
      }
      if (revision <= scope.revision) return
      scope.revision = revision
      if (event.type === 'agent_settled') { calls.clear(); scope.overflow = false; return }
      if (scope.overflow || !identity(event.toolCallId) || event.parentToolCallId != null) return
      const { toolCallId, toolName } = event
      if (event.type === 'tool_execution_start') {
        if (calls.size >= 512) { calls.clear(); scope.overflow = true; return }
        calls.set(toolCallId, calls.has(toolCallId) || !ordinaryToolName(toolName) || privateToolDisplay(event)
          || privateToolDisplay(event.args) || Object.hasOwn(event, 'role') ? null
          : { name: toolName, grep: toolName === 'grep' && !incompleteDisplay(event) && grepInput(event.args),
            preview: !incompleteDisplay(event) && previewInput(toolName, event.args, selection.target.cwd) })
      } else if (event.type === 'tool_execution_update' || event.type === 'tool_execution_end') {
        const call = calls.get(toolCallId)
        const name = call?.name
        const final = event.type === 'tool_execution_end'
        const payload = final ? event.result : event.partialResult
        const consistent = name !== undefined && name === toolName && !privateToolDisplay(event) && !Object.hasOwn(event, 'role')
          && record(payload) && (!Object.hasOwn(payload, 'role') || payload.role === 'toolResult')
          && (!Object.hasOwn(payload, 'toolName') || payload.toolName === name)
          && (!Object.hasOwn(payload, 'toolCallId') || payload.toolCallId === toolCallId)
          && !privateToolDisplay(payload) && !privateToolDisplay(payload.details)
        if ((final || !consistent) && calls.has(toolCallId)) calls.set(toolCallId, null)
        if (!final || !consistent || name === undefined || !record(payload) || typeof event.isError !== 'boolean'
          || (Object.hasOwn(payload, 'isError') && payload.isError !== event.isError)) return
        const summary = summarizeToolOutput(payload, call?.grep === true, event.isError, incompleteDisplay(event))
        if (summary !== undefined) {
          const output = summary.startsWith('输出已省略（') && call?.preview
            ? previewOutput(name, payload, event.isError) : undefined
          liveSummaries.set(event, { text: summary, output })
        }
      }
    }
  }
}
