/** Optional G1 display text, produced only from a correlated ordinary tool or ask-user final.
 * On history: page.entries[].message (role=toolResult, exact toolCallId/toolName).
 * On live: the selected tool_execution_end envelope (exact toolCallId/toolName).
 * Absence is the identity/status-only fallback, not evidence of an empty result.
 */
export const NATIVE_TOOL_SUMMARY = '_pionToolSummary'

/** Display-only fields on an SDK assistant call or its selected execution start.
 * For ask-user, parameters holds the question; output.text holds only the
 * confirmed answer, including on windowed pages. The summary is not an answer.
 * No raw argument object, edit bodies, environment map or structured results. */
export const NATIVE_TOOL_INPUT = '_pionToolInput'
export interface NativeToolInput { version: 1; path?: string; parameters?: string }
export type NativeToolSummary = string
/** Inert preview; never substitute the original tool body or details. */
export const NATIVE_TOOL_OUTPUT = '_pionToolOutput'
export interface NativeToolOutput {
  version: 1
  text: string
  omitted: boolean
}
