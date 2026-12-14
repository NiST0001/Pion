import { PLAN_READ_ONLY_BUILTIN_TOOL_NAMES } from '../../../shared/capabilities'
import type { NativeToolOutput, NativeToolSummary } from '../../../shared/desktop-protocol/native-tool-summary'
import { historyRedacted } from './history-branch'

const ordinary = new Set<string>([...PLAN_READ_ONLY_BUILTIN_TOOL_NAMES, 'edit', 'write', 'bash', 'powershell'])
export const ordinaryToolName = (v: unknown): v is string => typeof v === 'string' && ordinary.has(v)
const record = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v)
const identity = (v: unknown): v is string => typeof v === 'string' && v.length > 0 && !v.includes('\0')
export const privateToolDisplay = (v: unknown): boolean => record(v) && (v.parentToolCallId != null
  || ['widgetKey', 'widgetLines', 'source', 'private']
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
  if (!Array.isArray(content)) return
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

function previewInput(_name: string, args: unknown, _cwd: string): boolean {
  return record(args) && !privateToolDisplay(args) && args.binary !== true
}

function previewOutput(_name: string, result: Record<string, unknown>, _isError: boolean): NativeToolOutput | undefined {
  const { content, details } = result
  if (!Array.isArray(content) || content.some(part => !record(part) || historyRedacted(part)
    || privateToolDisplay(part) || part.type !== 'text' || typeof part.text !== 'string')) return
  const part = { text: content.map(part => part.text).join('\n') }
  const truncated = record(details) && Object.keys(details).length > 0
  const normalized = part.text.replace(/\x1b\[[0-9;:]{0,64}m/g, '').replace(/\r\n?/g, '\n')
  const text = normalized.replace(/[\p{Cf}\u2028\u2029]/gu, '').replace(/\t/g, '    ')
  if (!text.trim()) return
  return { version: 1, text, omitted: truncated }
}

interface ToolDisplay { text: NativeToolSummary; output?: NativeToolOutput }
interface HistorySummary extends ToolDisplay { toolName: string }
const historySummaries = new WeakMap<object, ReadonlyMap<object, HistorySummary>>()
export const historyToolSummaries = (page: object) => historySummaries.get(page)
export function attachHistoryToolSummaries(page: object, rows: ReadonlyMap<object, HistorySummary>): void {
  if (rows.size) historySummaries.set(page, rows)
}
export function historyToolSummary(link: { name: string; call: Record<string, unknown>; result: Record<string, unknown>; assistant?: Record<string, unknown> }, cwd: string, includeOutput = true): HistorySummary | undefined {
  if (!ordinaryToolName(link.name) || historyRedacted(link.assistant) || historyRedacted(link.call)
    || privateToolDisplay(link.call) || privateToolDisplay(link.call.arguments)
    || link.result.role !== 'toolResult' || typeof link.result.isError !== 'boolean') return
  const text = summarizeToolOutput(link.result,
    link.name === 'grep' && !incompleteDisplay(link.call) && grepInput(link.call.arguments), link.result.isError)
  if (text !== undefined) {
    const output = includeOutput && text.startsWith('输出已省略（') && !privateToolDisplay(link.assistant) && !incompleteDisplay(link.call)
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
  let scope: { selection: Selection; backendId: string; revision: number } | undefined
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
        scope = { selection, backendId, revision: 0 }
      }
      if (revision <= scope.revision) return
      scope.revision = revision
      if (event.type === 'agent_settled') { calls.clear(); return }
      if (!identity(event.toolCallId) || event.parentToolCallId != null) return
      const { toolCallId, toolName } = event
      if (event.type === 'tool_execution_start') {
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
