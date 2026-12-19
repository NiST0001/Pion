import { IPC_EVENTS } from '../../../shared/ipc'
import { SubagentSessionStore } from '../subagent-session-store'
import type { SubagentSessionList, SubagentSessionSnapshot } from '../../../shared/subagent-sessions'
import type { BackendRecord } from '../types'
import type { BridgeRuntime } from './runtime'

type SubagentSessionsPort = Pick<BridgeRuntime,
  | 'deletedSubagentParentPaths' | 'generatedImageRuntimeGenerations' | 'hiddenSubagentBackends'
  | 'nativeStderrSources' | 'pendingWriterOperations' | 'policyPipes' | 'retireToolReceiptScope'
  | 'subagentRuntimeSources' | 'subagentSessionStore' | 'subagentVisibilityRevision' | 'toolReceiptScopes'
  | 'win'
>

function visibleSubagentSessions(bridge: SubagentSessionsPort): SubagentSessionList {
  const list = bridge.subagentSessionStore?.list() ?? { revision: 0, sessions: [] }
  // Fences need survive only while their retained records do; no unbounded
  // accumulation across completed/expired branches or deleted parents.
  const backendIds = new Set(list.sessions.map((session) => session.backendId))
  const paths = new Set(list.sessions.map((session) => session.parentSessionPath))
  for (const id of bridge.hiddenSubagentBackends ?? []) if (!backendIds.has(id)) bridge.hiddenSubagentBackends?.delete(id)
  for (const path of bridge.deletedSubagentParentPaths ?? []) if (!paths.has(path)) bridge.deletedSubagentParentPaths?.delete(path)
  return { ...list, revision: list.revision + (bridge.subagentVisibilityRevision ?? 0),
    sessions: list.sessions.filter((session) => !bridge.hiddenSubagentBackends?.has(session.backendId)
      && !(session.parentSessionPath && bridge.deletedSubagentParentPaths?.has(session.parentSessionPath))) }
}

export function pushSubagentSessions(bridge: SubagentSessionsPort): void {
  const win = bridge.win
  if (!win || win.isDestroyed?.() || win.webContents.isDestroyed?.()) return
  try { win.webContents.send(IPC_EVENTS.SubagentSessions, visibleSubagentSessions(bridge)) }
  catch (error) { console.warn('[oneiron] subagent display publication failed:', error) }
}

function assertSubagentOwner(bridge: SubagentSessionsPort, ownerId: number): void {
  const win = bridge.win
  if (!win || win.webContents.id !== ownerId || win.isDestroyed?.() || win.webContents.isDestroyed?.()) {
    throw new Error('只允许所属主窗口读取子会话')
  }
}

export function getSubagentSessions(bridge: SubagentSessionsPort, ownerId: number): SubagentSessionList {
  assertSubagentOwner(bridge, ownerId)
  return visibleSubagentSessions(bridge)
}

export function getSubagentSession(bridge: SubagentSessionsPort, id: string, backendId: string, ownerId: number): SubagentSessionSnapshot | null {
  assertSubagentOwner(bridge, ownerId)
  const valid = (value: unknown): value is string => typeof value === 'string' && value.length > 0
  if (!valid(id) || !valid(backendId)) throw new Error('子会话标识无效')
  // Share the list's expiry and visibility fence before reading details; a
  // retained record must not be readable when its parent branch is hidden.
  if (!visibleSubagentSessions(bridge).sessions.some((session) => session.id === id && session.backendId === backendId)) return null
  return bridge.subagentSessionStore?.get(id, backendId) ?? null
}

/** Application shutdown only; logical project/session stops retain completed views. */
export function disposeSubagentSessions(bridge: SubagentSessionsPort): void {
  bridge.subagentSessionStore?.dispose()
  bridge.subagentSessionStore = undefined
  bridge.hiddenSubagentBackends?.clear()
  bridge.deletedSubagentParentPaths?.clear()
}

function updateSubagentLifetime(bridge: SubagentSessionsPort, update: (store: SubagentSessionStore) => void): void {
  if (!bridge.subagentSessionStore) return
  try { update(bridge.subagentSessionStore) }
  catch (error) { console.warn('[oneiron] subagent display lifetime publication failed:', error) }
}

export function markSubagentBackendGone(bridge: SubagentSessionsPort, backend: BackendRecord, exitConfirmed: boolean): void {
  const id = backend.liveState?.backendId
  if (id) updateSubagentLifetime(bridge, store => store.markBackendGone(id, exitConfirmed))
}

export function retireRuntimeSources(bridge: SubagentSessionsPort, backend: BackendRecord, confirmed = true): void {
  bridge.nativeStderrSources?.delete(backend)
  const id = backend.liveState?.backendId
  for (const runtime of bridge.subagentRuntimeSources?.get(backend) ?? []) {
    if (id) updateSubagentLifetime(bridge, store => store.markRuntimeGone(id, runtime, confirmed))
  }
  if (!confirmed) return
  // A replacement can reuse both the RpcClient and the session file.
  ;(bridge.generatedImageRuntimeGenerations ??= new WeakMap()).set(backend, {})
  bridge.subagentRuntimeSources?.delete(backend)


  bridge.retireToolReceiptScope(backend)
  bridge.toolReceiptScopes?.delete(backend)
  backend.nativeToolReceipts?.clear()
}

export function observeSubagentProcessExit(bridge: SubagentSessionsPort, backend: BackendRecord): void {
  const client = backend.client
  if (!Object.prototype.hasOwnProperty.call(client, 'process')) return
  const child = (client as unknown as { process: unknown }).process
  if (!child || typeof child !== 'object') return
  const process = child as Partial<Pick<import('node:child_process').ChildProcess, 'exitCode' | 'signalCode' | 'once' | 'removeListener'>> & {
    stdio?: { closed: boolean }[]
  }
  if (typeof process.once !== 'function' || typeof process.removeListener !== 'function'
    || (process.exitCode !== null && !Number.isInteger(process.exitCode))
    || (process.signalCode !== null && (typeof process.signalCode !== 'string' || !process.signalCode))
    || !Array.isArray(process.stdio) || (process.stdio.length !== 3 && process.stdio.length !== 4)
    || process.stdio.some(stream => !stream || typeof stream.closed !== 'boolean')) return
  const id = backend.liveState?.backendId
  if (!id) return
  // Display invalidation is immediate; terminal retention additionally waits
  // for this captured child's stdio and every owned RPC/checkpoint operation.
  const exited = () => {
    bridge.policyPipes?.get(client)?.retire()

    updateSubagentLifetime(bridge, store => store.markBackendGone(id, false))
  }
  const closed = () => {
    if ((process.exitCode == null && process.signalCode == null) || !process.stdio!.every(stream => stream.closed)) return
    process.removeListener!('exit', exited)
    const stop = backend.historyStop?.client === client ? backend.historyStop.promise : undefined
    const pipeClose = bridge.policyPipes?.get(client)?.confirmProcessExit()
    void Promise.allSettled([...bridge.pendingWriterOperations(backend), ...(stop ? [stop] : []), ...(pipeClose ? [pipeClose] : [])]).then(results => {
      if (results.some(result => result.status === 'rejected' && (result.reason as { closeUnknown?: boolean } | null)?.closeUnknown)) return
      updateSubagentLifetime(bridge, store => store.markBackendGone(id, true))
    })
  }
  process.once('exit', exited)
  process.once('close', closed)
  if (process.exitCode != null || process.signalCode != null) exited()
  if ((process.exitCode != null || process.signalCode != null) && process.stdio.every(stream => stream.closed)) {
    process.removeListener('close', closed)
    closed()
  }
}
