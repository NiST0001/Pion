import { messageText, messageThinking, messageToolCalls, type WireMessage } from '../../../shared/types'
import { transferSnapshotThinkingSummary } from '../../../shared/responses-display-summary'

/** Keep SDK envelopes intact. Only message/tool-result display payloads are
 * copied and bounded; their programmatic structuredContent stays in the SDK. */
export function projectAgentDisplay<T>(input: T, nativeDisplay = false): T {
  let nodes = 8192, remaining = 32 * 1024 * 1024, clipped = 0
  const copy = (value: unknown, content: boolean, depth: number, identity = false): unknown => {
    if (--nodes < 0 || depth > 16 || remaining <= 0) { clipped++; return undefined }
    if (typeof value === 'string') {
      const max = identity ? remaining : content ? 24 * 1024 * 1024 : 1024 * 1024
      const size = Buffer.byteLength(value)
      // An identity must never become a shared truncation label.
      if (size > max || size > remaining) { clipped++; return identity ? undefined : '[输出过长，显示已省略]' }
      remaining -= size
      return value
    }
    if (value === null || typeof value === 'boolean' || typeof value === 'number' && Number.isFinite(value)) return value
    if (!value || typeof value !== 'object') return undefined
    if (Array.isArray(value)) {
      const result: unknown[] = []
      for (let index = 0; index < value.length; index++) {
        if (nodes <= 0 || remaining <= 0) { clipped++; break }
        const projected = copy(value[index], content, depth + 1)
        if (projected !== undefined) result.push(projected)
      }
      return result
    }
    const result: Record<string, unknown> = {}
    const raw = value as Record<string, unknown>
    // The native wire consumes tool identity and image slots, never the private
    // argument tree or image bytes. Keep redaction/widget evidence on the part.
    const part = nativeDisplay && content && depth === 1 ? raw.type : undefined
    for (const key of Object.keys(raw)) {
      if (key === 'structuredContent' || key === '__proto__'
        || part === 'toolCall' && key === 'arguments' || part === 'image' && key === 'data') continue
      remaining -= Buffer.byteLength(key)
      if (nodes <= 0 || remaining <= 0) {
        clipped++
        if (content) return undefined
        break
      }
      const before = clipped
      const identity = part === 'toolCall' && (key === 'id' || key === 'name')
      const projected = copy(raw[key], content && ['type', 'text', 'thinking', 'data'].includes(key), depth + 1, identity)
      if (projected !== undefined) result[key] = projected
      else if (content && clipped !== before) return undefined // Omit an incomplete content part as a whole.
    }
    return result
  }
  const payload = (value: unknown): unknown => {
    if (!value || typeof value !== 'object' || Array.isArray(value)) return value
    const { structuredContent: _structuredContent, ...result } = value as Record<string, unknown>
    const before = clipped
    for (const key of ['content', 'details']) {
      if (Object.hasOwn(result, key)) {
        const source = result[key]
        result[key] = copy(source, key === 'content', 0)
        if (key === 'content') transferSnapshotThinkingSummary(source, result[key])
      }
    }
    if (clipped !== before) {
      // Compare this SDK message with its own projection, including text after
      // large tool arguments. Empty final fields remain authoritative.
      const text = messageText(value as WireMessage)
      const thinking = messageThinking(value as WireMessage)
      const lostCalls = nativeDisplay && messageToolCalls(value as WireMessage).length !== messageToolCalls(result as WireMessage).length
      result._pionLiveTruncatedFields = [
        ...(lostCalls ? ['toolCalls'] : []),
        ...(text && text !== messageText(result as WireMessage) ? ['text'] : []),
        ...(thinking && thinking !== messageThinking(result as WireMessage) ? ['thinking'] : []),
        'error', 'diff', 'outputText', 'subagentBatch'
      ]
    }
    return result
  }
  const event = input as Record<string, unknown> | null
  if (!event || typeof event !== 'object' || Array.isArray(event)) return input
  const result = { ...event }
  delete result._pionSdkAssistantAppend
  if (event.type === 'tool_execution_end' && event.result) result.result = payload(event.result)
  if (event.type === 'tool_execution_update' && event.partialResult) result.partialResult = payload(event.partialResult)
  if (event.type === 'message' || event.type === 'message_start' || event.type === 'message_update' || event.type === 'message_end') {
    if (event.message) result.message = payload(event.message)
  }
  if (event.type === 'turn_end' && Array.isArray(event.toolResults)) result.toolResults = event.toolResults.map(payload)
  if (event.type === 'agent_end' && Array.isArray(event.messages)) result.messages = event.messages.map(payload)
  if (event.type === 'entry_appended' && event.entry) result.entry = projectAgentDisplay(event.entry, nativeDisplay)
  if (event.type === 'message_update' && event.assistantMessageEvent && typeof event.assistantMessageEvent === 'object') {
    const delta = { ...event.assistantMessageEvent as Record<string, unknown> }
    for (const key of ['partial', 'message', 'error']) if (delta[key]) delta[key] = payload(delta[key])
    result.assistantMessageEvent = delta
  }
  return result as T
}
