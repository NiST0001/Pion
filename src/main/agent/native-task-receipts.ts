import type { AgentSession, ExtensionFactory } from '@earendil-works/pi-coding-agent'
import type { PermissionRuntimeChannel } from '../../shared/desktop-protocol/policy-runtime'
import { parseNativeTaskRuntimeSnapshot } from '../../shared/desktop-protocol/policy-runtime'
import { createNativeTaskFactory } from './task-planning'

/** Private callback capability stays in this closure, never on pi/events/stdout.
 * The actual factory and SDK SessionManager objects are the local source proof;
 * FD3 and its captured connection supply the cross-process software boundary.
 * This provides no OS isolation against malicious same-account SDK code.
 */
export function createNativeTaskReceipts(options: {
  runtimeId: string
  channel: PermissionRuntimeChannel
  isCurrent(): boolean
}) {
  let owner: AgentSession | undefined
  let disposed = false, revision = 0, factoryGeneration = 0
  const clearProjection = async () => {
    try { await options.channel.publishNativeTasks?.(null) } catch { /* Observation only. */ }
  }
  const extension: ExtensionFactory = async pi => {
    const generation = ++factoryGeneration
    await clearProjection()
    pi.on('session_shutdown', async () => {
      if (generation !== factoryGeneration || disposed || !options.isCurrent()) return
      factoryGeneration++
      await clearProjection()
    })
    return createNativeTaskFactory(async (input, actualManager, ownedEntry) => {
      if (disposed || generation !== factoryGeneration || !options.isCurrent()) return
      const capturedRevision = ++revision
      if (input === null) { await clearProjection(); return }
      try {
        if (!owner || actualManager !== owner.sessionManager) throw new Error('Native task factory retired')
        const manager = owner.sessionManager
        const leafId = manager.getLeafId()
        // Only the compiled mutation factory supplies its actual appended object.
        // Restoration and list/get never issue a positive callback.
        const entry = leafId === null ? undefined : manager.getEntry(leafId)
        const data = entry?.type === 'custom' ? entry.data as { tasks?: unknown } | undefined : undefined
        if (!ownedEntry || entry !== ownedEntry || entry?.type !== 'custom'
          || entry.customType !== 'pion-task-state' || data?.tasks !== input
          || leafId !== entry.id) throw new Error('Native task branch source changed')
        if (!Array.isArray(input)) throw new Error('Native task full snapshot unavailable')
        const snapshot = parseNativeTaskRuntimeSnapshot({
          runtimeId: options.runtimeId, revision: capturedRevision,
          cwd: manager.getCwd(), sessionPath: manager.getSessionFile(), sessionId: manager.getSessionId(), leafId,
          tasks: input.map(task => ({ id: task.id, title: task.subject, status: task.status,
            ...(task.activeForm !== undefined ? { activeForm: task.activeForm } : {}),
            ...(task.description !== undefined ? { description: task.description } : {}) }))
        })
        await options.channel.publishNativeTasks!(snapshot)
        if (disposed || generation !== factoryGeneration || !options.isCurrent() || owner?.sessionManager !== manager
          || revision !== capturedRevision || manager.getLeafId() !== leafId || manager.getEntry(leafId) !== ownedEntry) throw new Error('Native task publication retired')
      } catch (error) {
        if (revision !== capturedRevision || generation !== factoryGeneration || disposed || !options.isCurrent()) throw error
        revision++
        // Keep the original publication and the revocation actually awaited.
        // A failed observation must never turn a committed SDK tool into error.
        await clearProjection()
        throw error
      }
    })(pi)
  }
  return {
    extension,
    attach(session: AgentSession) {
      if (owner || disposed) throw new Error('Native task owner already attached')
      owner = session
    },
    retire() { disposed = true; owner = undefined }
  }
}
