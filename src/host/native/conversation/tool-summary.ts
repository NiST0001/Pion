import { objectRecord as record } from './object-record'
import { ONEIRON_TOOLS, PLAN_READ_ONLY_BUILTIN_TOOL_NAMES, RENAMED_TOOLS } from '../../../shared/capabilities'
import type { NativeToolInput, NativeToolOutput, NativeToolSummary } from '../../../shared/desktop-protocol/native-tool-summary'
import { historyRedacted } from './history-branch'
import { sensitivePath, unsafeText } from './history-file-changes'

const ordinary = new Set<string>([...PLAN_READ_ONLY_BUILTIN_TOOL_NAMES, 'edit', 'write', 'bash', 'powershell'])
export const ordinaryToolName = (v: unknown): v is string => typeof v === 'string' && ordinary.has(v)
const questionTool = (name: string) => name === ONEIRON_TOOLS.askUser || RENAMED_TOOLS.get(name) === ONEIRON_TOOLS.askUser
const displayToolName = (name: unknown): name is string => typeof name === 'string' && (ordinary.has(name) || questionTool(name))
const identity = (v: unknown): v is string => typeof v === 'string' && v.length > 0 && !v.includes('\0')
export const privateToolDisplay = (v: unknown): boolean => record(v) && (v.parentToolCallId != null
  || ['widgetKey', 'widgetLines', 'source', 'private']
    .some(key => Object.hasOwn(v, key)))

const GREP_NO_MATCH = 'No matches found'
const incompleteDisplay = (v: Record<string, unknown>) => Object.hasOwn(v, '_pionLiveTruncatedFields') || Object.hasOwn(v, '_pionDisplayTruncation')

// Read known scalars once at the source. In particular, never serialize a
// write body, replacement text, shell environment or a whole argument object.
function toolInput(name: string, args: unknown): NativeToolInput | undefined {
  if (!previewInput(args)) return
  if (questionTool(name)) {
    const question = typeof args.question === 'string' && args.question.trim()
    return question ? { version: 1, parameters: question } : undefined
  }
  const shell = name === 'bash' || name === 'powershell'
  const path = !shell && identity(args.path) && !sensitivePath.test(args.path) && !unsafeText.test(args.path)
    ? args.path : undefined
  const fields: string[] = []
  const number = (label: string, value: unknown) => {
    if (typeof value === 'number' && Number.isFinite(value)) fields.push(`${label} ${value}`)
  }
  const text = (label: string, value: unknown) => {
    if (identity(value) && !unsafeText.test(value)) fields.push(`${label} · ${value}`)
  }
  if (shell) {
    text('命令', args.command)
    number('超时（秒）', args.timeout)
  } else if (name === 'edit') {
    if (Array.isArray(args.edits)) number('替换项', args.edits.length)
  } else if (name === 'write') {
    if (typeof args.content === 'string') number('写入字节', Buffer.byteLength(args.content))
  } else {
    if (name === 'read') number('起始行', args.offset)
    if (name === 'find' || name === 'grep') text('匹配', args.pattern)
    if (name === 'grep') {
      text('文件', args.glob)
      number('上下文行数', args.context)
      if (args.ignoreCase === true) fields.push('忽略大小写')
      if (args.literal === true) fields.push('字面匹配')
    }
    number('上限', args.limit)
  }
  if (path || fields.length) return { version: 1, path, parameters: fields.join(' · ') || undefined }
}

export function historyToolInput(assistant: object, part: Record<string, unknown>): NativeToolInput | undefined {
  if (privateToolDisplay(assistant) || privateToolDisplay(part) || incompleteDisplay(part) || !displayToolName(part.name)) return
  return toolInput(part.name, part.arguments)
}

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
  if (!Array.isArray(content)) return
  let count = 0, incompleteParts = false
  for (const part of content) {
    if (!record(part) || privateToolDisplay(part) || part.binary === true) return
    if (historyRedacted(part)) { incompleteParts = true; continue }
    if (part.type === 'image') continue
    if (part.type !== 'text') return
    if (typeof part.text !== 'string') return
    if (part.text.length) count++
    if (incompleteDisplay(part)) incompleteParts = true
  }
  if (incomplete || incompleteParts) return '输出已省略'
  if (!count) return content.some(part => part.type === 'image') ? undefined : '无输出'
  if (grep && !isError && result.details === undefined && content.length === 1) {
    const [part] = content
    if (part.text === GREP_NO_MATCH && Object.hasOwn(part, 'type') && Object.hasOwn(part, 'text')
      && Object.keys(part).length === 2) return '搜索报告：未找到匹配'
  }
  return `输出已省略（${count} 段文本）`
}

function previewInput(args: unknown): args is Record<string, unknown> {
  return record(args) && !privateToolDisplay(args) && !historyRedacted(args) && !incompleteDisplay(args) && args.binary !== true
}

// Called only after summarizeToolOutput has checked every part. A normal
// details object (diff, timings, etc.) says nothing about text truncation.
function previewOutput(result: Record<string, unknown>): NativeToolOutput | undefined {
  const { content, details } = result
  const body = typeof content === 'string' ? content : Array.isArray(content)
    ? content.filter(part => part.type === 'text').map(part => part.text).join('\n') : ''
  const truncated = record(details) && (details.truncated === true
    || record(details.truncation) && details.truncation.truncated === true
    || details.linesTruncated === true || !!(details.matchLimitReached || details.entryLimitReached || details.resultLimitReached))
  const normalized = body.replace(/\x1b\[[0-9;:]{0,64}m/g, '').replace(/\r\n?/g, '\n')
  const text = normalized.replace(/[\p{Cf}\u2028\u2029]/gu, '').replace(/\t/g, '    ')
  if (!text.trim()) return
  return { version: 1, text, omitted: truncated }
}

interface DisplayCall { name: string; grep: boolean; preview: boolean }
interface ToolDisplay { text: NativeToolSummary; output?: NativeToolOutput }
interface HistorySummary extends ToolDisplay { toolName: string }

// The built-in stores the selected option or custom text in details. Older
// entries can retain only the public JSON text. Never present the whole result.
function questionAnswer(result: Record<string, unknown>): NativeToolOutput | undefined {
  let reply = result.details
  if (reply == null) {
    const body = typeof result.content === 'string' ? result.content
      : Array.isArray(result.content) && result.content[0]?.text
    if (typeof body !== 'string') return
    try { reply = JSON.parse(body) } catch { return }
  }
  if (!previewInput(reply) || (reply.status !== undefined && reply.status !== 'answered')) return
  const answer = typeof reply.answer === 'string' && reply.answer.trim()
  if (answer) return { version: 1, text: answer, omitted: reply.truncated === true }
}

function toolDisplay({ name, grep, preview }: DisplayCall, result: Record<string, unknown>, isError: boolean,
  { includeOutput = true, incomplete = false } = {}): ToolDisplay | undefined {
  const text = summarizeToolOutput(result, grep, isError, incomplete)
  if (text === undefined) return
  const publicText = preview && text.startsWith('输出已省略（')
  if (questionTool(name)) {
    // Answers belong to the transcript even on a windowed history page.
    const output = publicText && !isError && questionAnswer(result)
    return output ? { text: '已回答', output } : undefined
  }
  return { text, output: publicText && includeOutput ? previewOutput(result) : undefined }
}

export function historyToolSummary(link: { name: string; call: Record<string, unknown>; result: Record<string, unknown>; assistant?: Record<string, unknown> }, _cwd: string, includeOutput = true): HistorySummary | undefined {
  if (!displayToolName(link.name) || historyRedacted(link.assistant) || historyRedacted(link.call)
    || privateToolDisplay(link.call) || privateToolDisplay(link.call.arguments)
    || link.result.role !== 'toolResult' || typeof link.result.isError !== 'boolean') return
  const display = toolDisplay({
    name: link.name, grep: link.name === 'grep' && !incompleteDisplay(link.call) && grepInput(link.call.arguments),
    preview: !privateToolDisplay(link.assistant) && !incompleteDisplay(link.call) && previewInput(link.call.arguments)
  }, link.result, link.result.isError, { includeOutput })
  if (display) return { toolName: link.name, ...display }
}

const liveSummaries = new WeakMap<object, Partial<ToolDisplay> & { input?: NativeToolInput }>()
export const liveToolSummary = (event: object) => liveSummaries.get(event)

interface Selection {
  target: { cwd: string; sessionPath: string | null }
  assertCurrent(): void
}

/** Only the bridge's source-scoped AgentEvent sink invokes this tracker. A
 * STATE replay or an end arriving after selection with no seen start has no
 * proof. Tombstones prevent duplicate/conflicting starts from regaining proof. */
export function createLiveToolSummaries() {
  let scope: { selection: Selection; backendId: string; revision: number } | undefined
  const calls = new Map<string, DisplayCall | null>()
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
        scope = { selection, backendId, revision: 0 }
      }
      if (revision <= scope.revision) return
      scope.revision = revision
      if (event.type === 'agent_settled') { calls.clear(); return }
      if (!identity(event.toolCallId) || event.parentToolCallId != null) return
      const { toolCallId, toolName } = event
      if (event.type === 'tool_execution_start') {
        calls.set(toolCallId, calls.has(toolCallId) || !(ordinaryToolName(toolName) || toolName === ONEIRON_TOOLS.askUser)
          || privateToolDisplay(event) || privateToolDisplay(event.args) || Object.hasOwn(event, 'role') ? null
          : { name: toolName, grep: toolName === 'grep' && !incompleteDisplay(event) && grepInput(event.args),
            preview: !incompleteDisplay(event) && previewInput(event.args) })
        const call = calls.get(toolCallId)
        if (call?.preview) {
          const input = toolInput(call.name, event.args)
          if (input) liveSummaries.set(event, { input })
        }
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
        if (!final || !consistent || !call || !record(payload) || typeof event.isError !== 'boolean'
          || (Object.hasOwn(payload, 'isError') && payload.isError !== event.isError)) return
        const display = toolDisplay(call, payload, event.isError, { incomplete: incompleteDisplay(event) })
        if (display) liveSummaries.set(event, display)
      }
    }
  }
}
