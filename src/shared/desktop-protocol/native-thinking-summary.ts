/** #103: Optional display-only assistant message field. Never part of the
 * prompt, ordinary answer text, thinking blocks, identity, or execution state. */
export const NATIVE_THINKING_SUMMARY = '_pionThinkingSummary'
export const NATIVE_THINKING_SUMMARY_BYTES = 8 * 1024
export type NativeThinkingSummarySource = 'openai-responses' | 'openai-codex-responses'
export interface NativeThinkingSummary {
  /** Exact reviewed provider/adapter identity; never a model or display alias. */
  readonly source: NativeThinkingSummarySource
  readonly text: string
  /** True when this display projection retained only a prefix. Independent of stream state. */
  readonly partial: boolean
}
