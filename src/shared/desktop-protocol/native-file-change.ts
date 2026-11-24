/** Optional display evidence on a verified session.history.page toolResult message.
 * The enclosing toolCallId is the call identity; userEntryId is an SDK entry ID
 * in the same source revision. Consumers must wait for that actual user row and
 * a closed turn. No authority over files, Git, execution or rollback. */
export const NATIVE_FILE_CHANGE = '_pionFileChange'

export interface NativeCapturedFileChange {
  version: 1
  userEntryId: string
  path: string
  kind: 'edit' | 'write'
  /** Totals from the complete accepted capture, independent of preview clipping. */
  additions: number
  deletions: number
  /** Complete prefix of Pi numbered display lines. Writes use `+<line> <text>`;
   * an empty write has no lines, while a trailing LF in a nonempty write counts
   * as a final empty line, matching legacy turn statistics. */
  diff: string
  /** Number of captured display lines excluded from diff by the preview budget.
   * Pi's own edit context gap markers count as one display line each. */
  omittedLines: number
}
