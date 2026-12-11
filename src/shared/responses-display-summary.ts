import { type NativeThinkingSummary } from './desktop-protocol/native-thinking-summary'

const record = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)

/** Call only for an admitted SDK message_end or verified persisted SDK message.
 * The reviewed Responses/Codex adapters serialize output_item.done's reasoning
 * item into thinkingSignature. Read only summary[].text of type summary_text.
 * The SDK RPC subscription merges native summary deltas and private reasoning
 * deltas into thinking_delta, so wait for the stable terminal artifact. */
export function responsesDisplaySummary(message: unknown): NativeThinkingSummary | undefined {
  if (!record(message) || message.role !== 'assistant' || message.parentToolCallId != null
    || 'widgetKey' in message || 'widgetLines' in message
    || !Array.isArray(message.content)) return
  const source = message.provider === 'openai' && message.api === 'openai-responses' ? 'openai-responses'
    : message.provider === 'openai-codex' && message.api === 'openai-codex-responses' ? 'openai-codex-responses' : undefined
  if (!source) return
  let text = ''
  let verified = false
  for (const part of message.content) {
    if (!record(part) || 'widgetKey' in part || 'widgetLines' in part) return
    if (part.type !== 'thinking' || part.redacted !== undefined && part.redacted !== false) continue
    const encoded = part.thinkingSignature
    if (typeof encoded !== 'string' || !encoded.startsWith('{')) continue
    let item: unknown
    try {
      item = JSON.parse(encoded)
    } catch { continue }
    if (!record(item) || item.type !== 'reasoning' || typeof item.id !== 'string' || !item.id
      || !Array.isArray(item.summary)) continue
    const summaries: string[] = []
    for (const summary of item.summary) {
      if (!record(summary) || summary.type !== 'summary_text' || typeof summary.text !== 'string') break
      summaries.push(summary.text)
    }
    if (summaries.length !== item.summary.length) continue
    verified = true
    for (const summary of summaries) {
      if (text) text += '\n\n'
      text += summary
    }
  }
  // An empty verified summary closes an earlier observation. An unavailable
  // artifact conveys no such information (e.g. aborted before output_item.done).
  if (verified) return { source, text, partial: false }
}

// Process-local only. Use content identity through Main's metadata spreads;
// explicitly transfer the receipt to the cloned snapshot. History uses the
// same private handoff from the verified reader to the display serializer.
const snapshotSummaries = new WeakMap<object, NativeThinkingSummary>()
export function captureSnapshotThinkingSummary(source: unknown, content: unknown): NativeThinkingSummary | undefined {
  if (!Array.isArray(content)) return
  const summary = responsesDisplaySummary(source)
  if (summary) snapshotSummaries.set(content, summary)
  else snapshotSummaries.delete(content)
  return summary
}
export function snapshotThinkingSummary(content: unknown): NativeThinkingSummary | undefined {
  return Array.isArray(content) ? snapshotSummaries.get(content) : undefined
}
export function transferSnapshotThinkingSummary(source: unknown, clone: unknown): void {
  const summary = snapshotThinkingSummary(source)
  if (summary && Array.isArray(clone)) snapshotSummaries.set(clone, summary)
}
