import { RpcClient } from '@earendil-works/pi-coding-agent'
import { stopWithProcessExitBarrier } from '../../process-exit'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

const HISTORY_STOP_WAIT_MS = 5_000

type BackendStopPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable'
  | 'backendKeysBySessionPath' | 'backendPool' | 'cancelModelProviderAuth'
  | 'clearBackendExtensionUiRequests' | 'clearBackendToolPermissionRequests' | 'generatedImageBranchReads'
  | 'historyStopStatusErrors' | 'hostServicesClosing' | 'interruptBackendRuns' | 'markSubagentBackendGone'
  | 'pendingRequests' | 'pendingWriterOperations' | 'policyPipes' | 'processStopClient'
  | 'processStopClients' | 'pushRunCheckpoint' | 'pushRunningSessionPaths' | 'releaseStoppedBackend'
  | 'retainStoppingBackend' | 'retireRuntimeSources' | 'runStore' | 'runtimeFactory'
  | 'sessionInfoQueries' | 'sessionSelectionGeneration' | 'setStatus' | 'status' | 'stopBackendWriter'
  | 'stopBackends' | 'stopHistoryWriter' | 'stopInFlight' | 'stopping'
>

export function stop(bridge: BackendStopPort): Promise<void> {
  if (bridge.stopInFlight) return bridge.stopInFlight
  bridge.sessionSelectionGeneration += 1
  const finish = () => {
    bridge.stopInFlight = undefined
    if (!bridge.hostServicesClosing) bridge.stopping = false
  }
  bridge.stopInFlight = bridge.stopBackends().then(finish, error => {
    // A later app-quit retry must keep the same unknown-close receipt.
    if ((error as { closeUnknown?: boolean } | null)?.closeUnknown !== true) finish()
    throw error
  })
  return bridge.stopInFlight
}

export function processStopClient(bridge: BackendStopPort, backend: BackendRecord): RpcClient {
  const clients = bridge.processStopClients ??= new WeakMap()
  let adapter = clients.get(backend.client)
  if (!adapter) {
    const client = backend.client
    // Keep one identity for prepare/start, failed-start capture and all stop
    // paths. The getter follows a new start instead of pinning an old child.
    adapter = {
      get process() {
        const current = (client as unknown as { process: unknown }).process
        return current ?? backend.startupProcess ?? current
      },
      stop: () => client.stop()
    } as unknown as RpcClient
    clients.set(client, adapter)
  }
  return adapter
}

export function retainStoppingBackend(bridge: BackendStopPort, backend: BackendRecord): void {
  if (bridge.backendPool.get(backend.key) !== backend) return
  backend.historyStopFailed = true
  backend.phase = 'error'
}

function detachStoppedBackend(bridge: BackendStopPort, backend: BackendRecord): void {
  const current = bridge.backendPool.get(backend.key)
  if (current !== backend) return
  for (const clear of [() => bridge.clearBackendToolPermissionRequests(backend.key), () => bridge.clearBackendExtensionUiRequests(backend.key)]) {
    try { clear() } catch (error) { console.warn('[oneiron] stopped backend display cleanup failed:', error) }
  }
  bridge.backendPool.delete(backend.key)
  for (const [path, key] of bridge.backendKeysBySessionPath) {
    if (key === backend.key) bridge.backendKeysBySessionPath.delete(path)
  }
}

export function releaseStoppedBackend(bridge: BackendStopPort, backend: BackendRecord): void {
  bridge.markSubagentBackendGone(backend, true)
  bridge.retireRuntimeSources(backend)
  const recovery = bridge.historyStopStatusErrors?.get(backend)
  bridge.historyStopStatusErrors?.delete(backend)
  const recoverStatus = recovery && !bridge.stopping && bridge.backendPool.get(backend.key) === backend
    && backend.client === recovery.client && bridge.activeKey === backend.key && bridge.activeCwd === recovery.cwd
    && bridge.activeSessionPath === recovery.path && bridge.sessionSelectionGeneration === recovery.generation
    && bridge.status === recovery.status
  // File transactions keep their own path reservations, not a closed writer.
  detachStoppedBackend(bridge, backend)
  backend.historyStopFailed = false
  backend.startupProcess = undefined
  try {
    if (recoverStatus) bridge.setStatus({ phase: 'ready', cwd: recovery.cwd, error: undefined })
    bridge.pushRunningSessionPaths()
  } catch (error) { console.warn('[oneiron] stopped backend status publication failed:', error) }
}

export function pendingWriterOperations(bridge: BackendStopPort, backend: BackendRecord): Promise<unknown>[] {
  return [backend.promptDispatch?.promise, backend.localQueueDispatchPromise,
    ...(backend.steeringDispatchPromises ?? []), ...(backend.controlDispatchPromises ?? []),
    ...(backend.modelControlPromises ?? []), backend.runCompletionPromise, backend.checkpointCreatePromise, backend.checkpointRefreshPromise,
    backend.capability?.commandsPromise, backend.capability?.applyPromise, bridge.sessionInfoQueries?.get(backend)?.promise,
    ...(bridge.generatedImageBranchReads?.get(backend) ?? [])]
    .filter((pending): pending is NonNullable<typeof pending> => !!pending)
}

export function stopBackendWriter(bridge: BackendStopPort, backend: BackendRecord, started = true): Promise<void> {
  const client = backend.client
  if (backend.historyStop) {
    if (backend.historyStop.client !== client) return Promise.reject(Object.assign(new Error('历史写入进程的所属 client 已改变'), { closeUnknown: true }))
    return backend.historyStop.promise
  }
  const pipe = bridge.policyPipes?.get(client)
  pipe?.retire()
  // A rejected SDK stop can still have an actual exit and closed stdio.
  // Drain the original policy pipe in either case before retiring that writer.
  const process = stopWithProcessExitBarrier(bridge.processStopClient(backend), started)
    .catch((error: unknown) => {
      if ((error as { closeUnknown?: boolean } | null)?.closeUnknown) throw error
      return { error }
    })
    .then(async failure => { await pipe?.confirmProcessExit(); return failure })
  const pending = bridge.pendingWriterOperations(backend)
  // Ordinary RPC rejection is expected after a stop. Wait for each actual owner.
  const promise = Promise.allSettled([process, ...pending] as const).then(([exit]) => {
    if (exit.status === 'rejected') {
      throw Object.assign(new Error(exit.reason instanceof Error
        ? exit.reason.message : 'Agent process/RPC close remains unknown'), { closeUnknown: true, cause: exit.reason })
    }
    bridge.releaseStoppedBackend(backend)
    if (exit.value) throw exit.value.error
  })
  backend.historyStop = { client, promise }
  void promise.catch(() => bridge.retainStoppingBackend(backend))
  return promise
}

export function stopHistoryWriter(bridge: BackendStopPort, backend: BackendRecord, started = true): Promise<void> {
  const barrier = bridge.stopBackendWriter(backend, started)
  // This UI wait may expire. historyStop always retains the deadline-free
  // barrier, allowing a later close to release only this captured incarnation.
  return new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(new Error('Timed out waiting for Agent process/RPC exit and stdio close'))
    }, HISTORY_STOP_WAIT_MS)
    void barrier.then(() => { clearTimeout(timer); resolve() }, error => {
      clearTimeout(timer)
      reject(error)
    })
  })
}

export async function stopBackends(bridge: BackendStopPort): Promise<void> {

  for (const request of bridge.pendingRequests.getToolPermissionRequests()) bridge.pendingRequests.getToolPermission(request.id)?.resolveApproval?.(false)
  bridge.stopping = true
  // Retire native preflights before awaiting their original start promises.
  const preflightStops = new Map<BackendRecord, Promise<void>>()
  if (bridge.runtimeFactory) for (const backend of bridge.backendPool.values()) {
    const client = backend.client
    bridge.policyPipes?.get(client)?.retire()
    if ((client as unknown as { process?: unknown }).process) {
      void bridge.stopBackendWriter(backend).catch(() => {})
    } else if (bridge.runtimeFactory.didNotSpawn?.(client) === true) {
      try { preflightStops.set(backend, Promise.resolve(client.stop())) }
      catch (error) { preflightStops.set(backend, Promise.reject(error)) }
    }
  }
  bridge.cancelModelProviderAuth()
  const errors: unknown[] = []
  const collect = (results: PromiseSettledResult<unknown>[]): void => {
    errors.push(...results.flatMap(result => result.status === 'rejected' ? [result.reason] : []))
  }
  const stops = new Map<BackendRecord, Promise<void>>()
  const stopOwnedBackend = (backend: BackendRecord): Promise<void> => {
    const existing = stops.get(backend)
    if (existing) return existing
    backend.historyMutation = true
    bridge.markSubagentBackendGone(backend, false)
    // Persistence and process stop proceed together. Each backend waits only
    // for its own initialization/replacement, never another session's work.
    const interruption = Promise.resolve().then(() => bridge.interruptBackendRuns(
      backend, 'Oneiron 已退出；本轮及未发送的排队消息都未自动重放。'))
    const exit = (async () => {
      collect(await Promise.allSettled([preflightStops.get(backend), backend.startPromise, backend.capability?.applyPromise]))
      await bridge.stopBackendWriter(backend, bridge.runtimeFactory?.didNotSpawn?.(backend.client) !== true)
    })()
    const operation = Promise.allSettled([interruption, exit]).then(collect)
    stops.set(backend, operation)
    return operation
  }
  const pendingStarts = bridge.backendPool.pendingStarts()
  const work = [...bridge.backendPool.values()].map(stopOwnedBackend)
  // Starts not yet published in the pool remain reserved and join shutdown
  // when their actual preparation settles; stopping prevents new admission.
  work.push(...pendingStarts.map(async start => { await stopOwnedBackend(await start) }))
  try { bridge.pendingRequests.clearAll() } catch (error) { errors.push(error) }
  bridge.activeKey = null
  bridge.activeCwd = undefined
  bridge.activeSessionPath = undefined
  // Keep pool/path reservations through the actual process/stdio/RPC close.
  collect(await Promise.allSettled(work))
  const closeUnknown = errors.some(error => (error as { closeUnknown?: boolean } | null)?.closeUnknown)
  bridge.pushRunningSessionPaths()
  if (!closeUnknown) bridge.setStatus({ phase: 'stopped', cwd: undefined })
  bridge.pushRunCheckpoint()
  try { await bridge.runStore.flush() } catch (error) { errors.push(error) }
  if (errors.length) {
    const unknown = errors.some(error => (error as { closeUnknown?: boolean } | null)?.closeUnknown)
    throw Object.assign(new AggregateError(errors, unknown
      ? 'Agent shutdown close remains unknown' : 'Agent shutdown storage/cleanup failed'), { closeUnknown: unknown })
  }
}

export async function interruptBackendRuns(bridge: BackendStopPort, backend: BackendRecord, message: string): Promise<void> {

  const runIds = new Set([
    backend.activeRunId,
    ...backend.pendingRunIds,
    ...(backend.companionRunIds ?? []),
    ...(backend.localFollowUps ?? []).map((item) => item.runId)
  ].filter((id): id is string => Boolean(id)))
  await Promise.all([...runIds].map(async (id) => {
    const run = bridge.runStore.get(id)
    if (!run) return
    if (run.state === 'queued') {
      if (run.interruptedAt !== undefined) return
      bridge.runStore.update(id, (current) => {
        current.interruptedAt = Date.now()
        current.error = current.error ?? message
      })
      return
    }
    await bridge.runStore.markInterrupted(id, message)
  }))
  await bridge.runStore.flush()
}

export async function stopBackend(bridge: BackendStopPort, key: string): Promise<void> {
  bridge.assertHistoryAvailable()
  const backend = bridge.backendPool.get(key)
  if (!backend) return
  if (backend.historyStopFailed) throw new Error('旧 Agent 退出状态未知，请重启 Oneiron 后再操作此会话')
  if (backend.capability?.applyPromise) throw new Error('能力应用仍在收尾，未停止或重启后端')
  backend.historyMutation = true

  try {
    await bridge.interruptBackendRuns(
      backend,
      'Agent 后端已停止；本轮及未发送的排队消息未自动重放。'
    )
    bridge.markSubagentBackendGone(backend, false)
    bridge.clearBackendToolPermissionRequests(key)
    bridge.clearBackendExtensionUiRequests(key)
    await bridge.stopHistoryWriter(backend)
    bridge.pushRunningSessionPaths()
  } finally {
    backend.historyMutation = false
  }
}
