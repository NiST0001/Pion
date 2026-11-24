/** Optional G1 display text, produced only from a correlated ordinary tool final.
 * On history: page.entries[].message (role=toolResult, exact toolCallId/toolName).
 * On live: the selected tool_execution_end envelope (exact toolCallId/toolName).
 * Absence is the identity/status-only fallback, not evidence of an empty result.
 */
export const NATIVE_TOOL_SUMMARY = '_pionToolSummary'
export type NativeToolSummary = '无输出' | '输出已省略' | `输出已省略（${number} 段文本）` | '搜索报告：未找到匹配'
/** Inert preview; never substitute the original tool body or details. */
export const NATIVE_TOOL_OUTPUT = '_pionToolOutput'
export const NATIVE_TOOL_OUTPUT_BYTES = 2048
export const NATIVE_TOOL_OUTPUT_LINES = 24
export interface NativeToolOutput {
  version: 1
  text: string
  omitted: boolean
}
// Counts are canonical ASCII decimals 1–128. The fixed search report is only
// emitted for a correlated successful grep final with the SDK sentinel shape.
