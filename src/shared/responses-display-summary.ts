import { Buffer } from 'node:buffer'
import { NATIVE_THINKING_SUMMARY_BYTES, type NativeThinkingSummary } from './desktop-protocol/native-thinking-summary'

const record = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
const itemKeys = new Set(['type', 'id', 'summary', 'status', 'content', 'encrypted_content'])
const maxItemBytes = 1024 * 1024

/** Call only for an admitted SDK message_end or verified persisted SDK message.
 * The reviewed Responses/Codex adapters serialize output_item.done's reasoning
 * item into thinkingSignature. Read only summary[].text of type summary_text.
 * The SDK RPC subscription merges native summary deltas and private reasoning
 * deltas into thinking_delta, so wait for the stable terminal artifact. */
export function responsesDisplaySummary(message: unknown): NativeThinkingSummary | undefined {
  if (!record(message) || message.role !== 'assistant' || message.parentToolCallId != null
    || 'widgetKey' in message || 'widgetLines' in message
    || !Array.isArray(message.content) || message.content.length > 4096) return
  const source = message.provider === 'openai' && message.api === 'openai-responses' ? 'openai-responses'
    : message.provider === 'openai-codex' && message.api === 'openai-codex-responses' ? 'openai-codex-responses' : undefined
  if (!source) return
  let text = '', partial = false, bytes = 0, remainingInput = 2 * maxItemBytes
  let verified = false
  const append = (value: string) => {
    for (const point of value) {
      const size = Buffer.byteLength(point)
      if (bytes + size > NATIVE_THINKING_SUMMARY_BYTES) { partial = true; break }
      // JSON consumers require Unicode scalar values; reject malformed source.
      if (point.length === 1 && /[\uD800-\uDFFF]/.test(point)) return false
      text += point; bytes += size
    }
    return true
  }
  for (const part of message.content) {
    if (!record(part) || 'widgetKey' in part || 'widgetLines' in part) return
    if (part.type !== 'thinking' || part.redacted !== undefined && part.redacted !== false) continue
    const encoded = part.thinkingSignature
    if (typeof encoded !== 'string' || !encoded.startsWith('{')) continue
    if (encoded.length > maxItemBytes) return
    const size = Buffer.byteLength(encoded)
    if (size > maxItemBytes) return
    remainingInput -= size
    if (remainingInput < 0) return
    let item: unknown
    try {
      item = JSON.parse(encoded)
      // The reviewed adapter uses JSON.stringify(item), not arbitrary metadata
      // or free-form strings. This also rejects duplicate decoded keys.
      if (JSON.stringify(item) !== encoded) continue
    } catch { continue }
    if (!record(item) || item.type !== 'reasoning' || typeof item.id !== 'string' || !item.id
      || Object.keys(item).some(key => !itemKeys.has(key))
      || item.status !== undefined && item.status !== 'completed' && item.status !== 'incomplete'
      || !Array.isArray(item.summary) || item.summary.length > 128) continue
    const summaries: string[] = []
    for (const summary of item.summary) {
      if (!record(summary) || summary.type !== 'summary_text' || typeof summary.text !== 'string'
        || Object.keys(summary).length !== 2) break
      summaries.push(summary.text)
    }
    if (summaries.length !== item.summary.length) continue
    verified = true
    for (const summary of summaries) {
      const paragraph = summary.trim()
      if (!paragraph || partial) continue
      if (text) append('\n\n')
      if (!partial && !append(paragraph)) return
    }
  }
  // An empty verified summary closes an earlier observation. An unavailable
  // artifact conveys no such information (e.g. aborted before output_item.done).
  if (verified) return { source, text: text.trimEnd(), partial }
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
