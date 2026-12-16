import type { AgentBridge } from '../../../main/agent/agent-bridge'
import type { NativeBusinessContext } from './types'
import type { NativeP4SessionSelectionReceipt } from './session-source'
import { createNativeP4DesktopCommandExecutor, type NativeP4CommandsPorts } from './commands'

export interface NativeP4CommandSourceDependencies {
  connection: object
  bridge: Partial<Pick<AgentBridge, 'importDesktopSession'>> & Pick<AgentBridge, 'captureNativeCommandLease' | 'prepareNativeCommandLease' | 'withSessionOperation'
    | 'getSessionCommandInfo' | 'copyLastAssistantText' | 'exportSessionForCommand' | 'getPiChangelog' | 'listSessions' | 'captureNativeSessionIntent'>
  currentSelection(): NativeP4SessionSelectionReceipt | null
  /** Explicit composition fact; false keeps copy unsupported before any query. */
  clipboardAvailable: boolean
}

/** Construction and cached capture perform no SDK calls. Only explicit prepare
 * reads the selected existing client; original host selection receipt fences ABA. */
export function createNativeP4CommandSource(ports: NativeP4CommandSourceDependencies): NativeP4CommandsPorts & {
  retire(): void
  shutdown(): Promise<void>
} {
  let retired = false
  const pending = new Set<Promise<unknown>>()
  const capture = (context: NativeBusinessContext) => {
    context.assertCurrent()
    const receipt = ports.currentSelection(), target = context.target
    if (retired || !receipt || !target || receipt.connection !== ports.connection || receipt.ownerId !== context.ownerId
      || receipt.target.cwd !== target.cwd || receipt.target.sessionPath !== target.sessionPath
      || receipt.target.sessionId !== target.sessionId || receipt.target.selectionRevision !== target.selectionRevision) return null
    const selection = receipt.selection, epoch = receipt.selectionEpoch
    const snapshot = { ...target }
    // Persist only the selection/owner receipt across requests. Business intent
    // high-water advances on list/execute and is checked by each new caller.
    const stableCheck = () => {
      if (retired || ports.currentSelection() !== receipt || receipt.connection !== ports.connection
        || receipt.selection !== selection || receipt.selectionEpoch !== epoch || receipt.ownerId !== context.ownerId
        || receipt.target.cwd !== snapshot.cwd || receipt.target.sessionPath !== snapshot.sessionPath
        || receipt.target.sessionId !== snapshot.sessionId || receipt.target.selectionRevision !== snapshot.selectionRevision) throw new Error('Native command selection retired')
      receipt.assertCurrent()
    }
    const check = () => { context.assertCurrent(); stableCheck() }
    check()
    return { target: snapshot, check, stableCheck }
  }
  const track = <T>(work: Promise<T>): Promise<T> => {
    pending.add(work)
    void work.then(() => pending.delete(work), () => pending.delete(work))
    return work
  }
  const execute = createNativeP4DesktopCommandExecutor(ports.bridge)
  return {
    clipboardAvailable: ports.clipboardAvailable,
    captureExisting(context) {
      const scope = capture(context)
      return scope ? ports.bridge.captureNativeCommandLease(scope.target, scope.check) : null
    },
    prepareExisting(context) {
      const scope = capture(context)
      if (!scope) return Promise.resolve(null)
      return track(ports.bridge.prepareNativeCommandLease(scope.target, scope.stableCheck))
    },
    sessionName(name, context) {
      const scope = capture(context)
      if (!scope?.target.sessionPath || !scope.target.sessionId) throw new Error('Saved session required')
      const { target, check } = scope
      return track(ports.bridge.listSessions(target.cwd).then(async rows => {
        check()
        const row = rows.find(item => item.projectCwd === target.cwd && item.path === target.sessionPath
          && item.id === target.sessionId && !item.optimistic)
        if (!row) throw new Error('Native session source identity changed')
        if (!name) return row.name
        const session = ports.bridge.captureNativeSessionIntent(target, context.ownerId, check)
        await session.rename(name, { beforeMutation: check, committed() {} })
        return name
      }))
    },
    async importSession(path, context) {
      const scope = capture(context)
      if (!scope || !ports.bridge.importDesktopSession) throw new Error('Session selection unavailable')
      return track(ports.bridge.importDesktopSession(scope.target.cwd, path, scope.check))
    },
    async readChangelog(context) {
      const scope = capture(context)
      if (!scope) throw new Error('Native command selection unavailable')
      scope.check()
      const result = await track(ports.bridge.getPiChangelog(context.ownerId))
      scope.check()
      return result
    },
    executeDesktopCommand(raw, lease, context) {
      const scope = capture(context)
      if (!scope) throw new Error('Native command selection unavailable')
      if (/^\/copy(?:\s|$)/i.test(raw.trim()) && !ports.clipboardAvailable) throw new Error('System clipboard unsupported')
      return track(execute(raw, lease, { ...context, assertCurrent: scope.check }))
    },
    retire() { retired = true },
    async shutdown() { await Promise.allSettled([...pending]) }
  }
}
