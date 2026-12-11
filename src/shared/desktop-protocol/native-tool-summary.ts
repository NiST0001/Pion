/** Optional G1 display text, produced only from a correlated ordinary tool final.
 * On history: page.entries[].message (role=toolResult, exact toolCallId/toolName).
 * On live: the selected tool_execution_end envelope (exact toolCallId/toolName).
 * Absence is the identity/status-only fallback, not evidence of an empty result.
 */
export const NATIVE_TOOL_SUMMARY = '_pionToolSummary'
export type NativeToolSummary = string
/** Inert preview; never substitute the original tool body or details. */
export const NATIVE_TOOL_OUTPUT = '_pionToolOutput'
export interface NativeToolOutput {
  version: 1
  text: string
  omitted: boolean
}
