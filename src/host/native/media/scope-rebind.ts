import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'

export const sameScope = (a: NativeConversationTarget, b: NativeConversationTarget): boolean =>
  a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId

/** Synchronous move between store-validated targets. Undo restores the exact
 * captured entries and scope objects without consulting the store or guard. */
export function rebindMediaScope<Entry extends { scope: NativeConversationTarget }>(
  entries: ReadonlyMap<string, Entry>, source: NativeConversationTarget, actual: NativeConversationTarget,
  { selectIds, assertBudget, beforeCommit, fail }: {
    selectIds: (() => readonly string[]) | undefined
    assertBudget: (destination: readonly Entry[]) => void
    beforeCommit: () => void
    fail: () => never
  }
): () => void {
  if (source.cwd !== actual.cwd || (source.sessionPath !== null && !sameScope(source, actual))
    || actual.sessionPath === null || actual.sessionId === null) fail()
  const moving = selectIds === undefined
    ? [...entries.values()].filter(entry => sameScope(entry.scope, source))
    : selectIds().map(id => {
      const entry = entries.get(id)
      if (!entry || (!sameScope(entry.scope, source) && !sameScope(entry.scope, actual))) return fail()
      return entry
    }).filter(entry => !sameScope(entry.scope, actual))
  if (!moving.length) return () => {}
  const existing = [...entries.values()].filter(entry => sameScope(entry.scope, actual) && !moving.includes(entry))
  assertBudget([...existing, ...moving])
  const changes = moving.map(entry => ({ entry, before: entry.scope, after: { ...actual } }))
  beforeCommit()
  for (const change of changes) change.entry.scope = change.after
  return () => { for (const change of changes) change.entry.scope = change.before }
}
