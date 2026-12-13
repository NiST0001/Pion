import { sameScope, type NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'

/** The only possible second scope is the SDK allocation for a local draft. */
export function selectMediaEntries<Entry extends { scope: NativeConversationTarget }>(
  entries: ReadonlyMap<string, Entry>, ids: readonly string[], candidates: readonly NativeConversationTarget[],
  target: (scope: NativeConversationTarget) => NativeConversationTarget, fail: () => never
): Entry[] {
  if (!Array.isArray(candidates) || candidates.length < 1 || candidates.length > 2) fail()
  const scopes = candidates.map(target)
  if (scopes.length === 2 && (scopes[0].cwd !== scopes[1].cwd
    || (!sameScope(scopes[0], scopes[1]) && scopes.every(scope => scope.sessionPath !== null)))) fail()
  return ids.map(id => {
    const entry = entries.get(id)
    if (!entry || !scopes.some(scope => sameScope(scope, entry.scope))) return fail()
    return entry
  })
}

/** Synchronous move between store-validated targets. Undo restores the exact
 * captured entries and scope objects without consulting the store or guard. */
export function rebindMediaScope<Entry extends { scope: NativeConversationTarget }>(
  entries: ReadonlyMap<string, Entry>, source: NativeConversationTarget, actual: NativeConversationTarget,
  { selectIds, beforeCommit, fail }: {
    selectIds: (() => readonly string[]) | undefined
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
  const changes = moving.map(entry => ({ entry, before: entry.scope, after: { ...actual } }))
  beforeCommit()
  for (const change of changes) change.entry.scope = change.after
  return () => { for (const change of changes) change.entry.scope = change.before }
}
