import type { SessionTask } from '../../../shared/types'
import type { NativeP4TaskScope, TaskEdit } from '../../../shared/desktop-protocol/native-p4-tasks'
import type { NativeConversationTarget, NativeExistingConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { capabilityNeedsApplication } from '../capability-state'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type TasksPort = Pick<BridgeRuntime,
  | 'cachedNativeTaskScope' | 'captureNativeConversationSend' | 'existingNativeBackend'
  | 'historyRevision' | 'policyPipes' | 'requireNativeActiveBackend' | 'sessionInfoScopeOwned'
  | 'sessionInfoSnapshots'
>

/** Accepted cached session facts only; never queries or prepares a backend. */
export function cachedNativeTaskScope(
  bridge: TasksPort,
  target: Pick<NativeConversationTarget, 'cwd' | 'sessionPath' | 'sessionId'>,
  assertCurrent: () => void
): NativeP4TaskScope | null {
  assertCurrent()
  let backend: BackendRecord | null
  try { backend = bridge.existingNativeBackend(target) } catch { assertCurrent(); return null }
  if (!backend) return null
  const cached = bridge.sessionInfoSnapshots?.get(backend)
  const display = backend.liveState
  if (!cached || !display || !bridge.sessionInfoScopeOwned(backend, cached)
    || cached.revision !== bridge.historyRevision || cached.sessionPath !== target.sessionPath
    || cached.info.sessionFile !== target.sessionPath || cached.info.sessionId !== target.sessionId
    || !target.sessionId || !target.sessionPath || !Number.isSafeInteger(display.revision) || display.revision < 0) return null
  assertCurrent()
  return { cwd: backend.cwd, sessionPath: target.sessionPath, sessionId: target.sessionId,
    backendId: display.backendId, ...(backend.usageBackendId ? { usageBackendId: backend.usageBackendId } : {}), revision: display.revision }
}

export async function editNativeTask(bridge: TasksPort, target: NativeExistingConversationTarget,
  backendId: string, task: TaskEdit, assertCurrent: () => void): Promise<void> {
  assertCurrent()
  const backend = bridge.requireNativeActiveBackend(target, backendId)
  const pipe = bridge.policyPipes.get(backend.client)
  if (!pipe) throw new Error('Task extension unavailable')
  const send = task.action === 'start' ? await bridge.captureNativeConversationSend(target, assertCurrent) : undefined
  const message = await pipe.runDesktop({ name: 'task-edit', argument: '', task,
    sessionId: target.sessionId, sessionPath: target.sessionPath, leafId: null })
  if (send && message) await send.dispatch('send', message, [], () => {})
}

/** Only the captured FD3 connection's owned-factory full branch receipt.
 * Reading stays pure memory and never restores tool/permission/usage events. */
export function readNativeTaskSnapshot(
  bridge: TasksPort,
  scope: NativeP4TaskScope
): { scope: NativeP4TaskScope; tasks: readonly SessionTask[] } | undefined {
  const current = bridge.cachedNativeTaskScope(scope, () => undefined)
  if (!current || current.backendId !== scope.backendId || current.revision !== scope.revision
    || current.usageBackendId !== scope.usageBackendId) return undefined
  const backend = bridge.existingNativeBackend(scope)
  if (!backend || (backend.capability && capabilityNeedsApplication(backend))) return undefined
  const receipt = bridge.policyPipes.get(backend.client)?.readNativeTasks()
  if (!receipt || receipt.cwd !== scope.cwd || receipt.sessionPath !== scope.sessionPath
    || receipt.sessionId !== scope.sessionId) return undefined
  const capability = backend.capability
  if (capability && (capability.noticeClient !== backend.client
    || backend.capabilityNoticeEpoch !== capability.epoch || capability.notice?.runtimeId !== receipt.runtimeId)) return undefined
  return { scope: { ...current }, tasks: receipt.tasks }
}
