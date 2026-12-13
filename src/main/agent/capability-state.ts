import { isAbsolute, resolve } from 'node:path'
import { RpcClient, VERSION } from '@earendil-works/pi-coding-agent'
import {
  CAPABILITY_RUNTIME_COMMAND, CAPABILITY_RUNTIME_SOURCE,
  type CapabilityApplication, type CapabilityItem, type CapabilityRuntimeNotice
} from '../../shared/capability-settings'
import { parseCapabilityItem } from '../../shared/capability-item'
import type { BackendRecord } from './types'

export type CapabilityCommands = Awaited<ReturnType<RpcClient['getCommands']>>
export interface BackendCapabilityState {
  requestedRevision: number
  appliedRevision?: number
  /** Package changes are independent of persisted preference revisions. */
  resourceGeneration?: number
  appliedResourceGeneration?: number
  attemptedResourceGeneration?: number
  state: 'applied' | 'pending' | 'applying' | 'failed'
  /** Local preference warning; the verified runtime remains usable. */
  error?: string
  notice?: CapabilityRuntimeNotice
  noticeClient?: RpcClient
  noticeTrust?: string
  /** Every application invalidates earlier read RPCs, even when its path is unchanged. */
  epoch: object
  /** Last verified metadata only; missing registrations are never execution receipts. */
  catalogue?: { client: RpcClient; cwd: string; trust: string; sourceRevision?: string; items: CapabilityItem[] }
  commands?: CapabilityCommands
  commandsPromise?: Promise<CapabilityCommands>
  applyPromise?: Promise<void>
  attemptedRevision?: number
  runPending?: boolean
  /** Explicit first input admitted while idle, not a fabricated settle receipt. */
  idleInputRunId?: string
  /** Only sources awaiting verification of their actual replacement RPC epoch.
   * A verified successor retires these receipts; this is no lifetime counter. */
  retiredRuntimeIds: string[]
  planCommandPath?: string
}

export function newBackendCapabilityState(revision: number): BackendCapabilityState {
  return { requestedRevision: revision, state: 'pending', retiredRuntimeIds: [], epoch: {} }
}

/** Explicit package mutation metadata only. Preserve the last runtime receipt. */
export function markCapabilityResourcesChanged(state: BackendCapabilityState): void {
  state.resourceGeneration = (state.resourceGeneration ?? 0) + 1
  state.catalogue = undefined
  if (!state.applyPromise) state.state = 'pending'
}

export function capabilityNeedsApplication(backend: BackendRecord): boolean {
  const state = backend.capability
  return !!state && (state.state !== 'applied' || state.appliedRevision !== state.requestedRevision
    || (state.appliedResourceGeneration ?? 0) !== (state.resourceGeneration ?? 0))
}

export function capabilityApplication(backends: readonly BackendRecord[], revision: number): CapabilityApplication {
  const pending = backends.filter(backend => !backend.capability || capabilityNeedsApplication(backend)
    || backend.capability.appliedRevision !== revision)
  const states = pending.map(backend => backend.capability)
  const failed = states.some(state => !state || state.state === 'failed')
  const applying = states.some(state => state?.applyPromise)
  const applied = backends.map(backend => backend.capability?.appliedRevision)
  const appliedRevision = applied.length && applied.every(value => value !== undefined && value === applied[0]) ? applied[0] : undefined
  return {
    state: !backends.length ? 'no-backend' : failed ? 'failed' : applying ? 'applying' : pending.length ? 'pending' : 'applied',
    requestedRevision: revision, ...(appliedRevision !== undefined ? { appliedRevision } : {}), pendingBackends: pending.length,
    ...(failed ? { message: '设置已保存；部分会话未确认应用，未知收尾的后端保持隔离，未自动重启或重试连接。' }
      : pending.length ? { message: '设置已保存；等待所属运行及实际调用收尾后应用。' } : {})
  }
}

export function capabilityBackendIdle(backend: BackendRecord): boolean {
  return backend.phase === 'running' && !backend.busy && !backend.compacting && !backend.awaitingRetry
    && !backend.historyMutation && !backend.historyStopFailed && !backend.sessionExportPending
    && !backend.activeRunId && !backend.localQueueDispatching && !backend.localQueueDispatchPromise
    && !backend.promptDispatch && !backend.steeringDispatchPromises?.size && !backend.controlDispatchPromises?.size
    && !backend.modelControlPromises?.size && !backend.runCompletionPromise
    && !backend.checkpointCreatePromise && !backend.checkpointRefreshPromise
    && !backend.subagentsModePending && !backend.capability?.runPending
    && !backend.rawQueue?.steering.length && !backend.rawQueue?.followUp.length
}

type RpcInternals = {
  getData(response: unknown): unknown
  send(command: { type: string }): Promise<unknown>
  requestId: number
}

/** SDK 1.10.0's thinking setter awaits send but discards its negative reply.
 * Only intercept that synchronous send; the SDK owns correlation and timeout. */
export function setSdkThinkingLevel(client: RpcClient, level: Parameters<RpcClient['setThinkingLevel']>[0]): Promise<void> {
  const rpc = client as unknown as RpcInternals
  const { send, getData } = RpcClient.prototype as unknown as RpcInternals
  if (VERSION !== '1.10.0' || typeof send !== 'function' || typeof getData !== 'function'
    || rpc.send !== send || rpc.getData !== getData) return client.setThinkingLevel(level)

  const hadOwnSend = Object.hasOwn(rpc, 'send')
  rpc.send = function (command) {
    if (command.type !== 'set_thinking_level') return send.call(this, command)
    const id = `req_${this.requestId + 1}`
    return send.call(this, command).then(response => {
      if (!record(response) || response.type !== 'response' || response.command !== command.type
        || response.id !== id || typeof response.success !== 'boolean') throw new Error('Thinking level RPC response mismatch')
      if (!response.success) getData.call(this, response)
      return response
    })
  }
  try { return client.setThinkingLevel(level) }
  finally {
    if (hadOwnSend) rpc.send = send
    else Reflect.deleteProperty(rpc, 'send')
  }
}

/** Same client/cwd/trust and the verified native command are the metadata
 * source fence. Preserve disabled extension slots without claiming availability. */
export function rememberCapabilityRuntimeItems(state: BackendCapabilityState, client: RpcClient,
  notice: CapabilityRuntimeNotice, trust: string): void {
  const previous = state.catalogue
  const items = new Map<string, CapabilityItem>()
  for (const entry of notice.items) items.set(entry.id, { ...entry })
  if (previous?.client === client && previous.cwd === notice.cwd && previous.trust === trust) {
    for (const entry of previous.items) {
      if (!items.has(entry.id)) items.set(entry.id, { ...entry, available: false,
        unavailableReason: '先前所属运行时已登记；当前入口未登记，开启偏好不代表可用。' })
    }
  }
  const sourceRevision = previous?.client === client && previous.cwd === notice.cwd && previous.trust === trust
    ? previous.sourceRevision : undefined
  state.catalogue = { client, cwd: notice.cwd, trust, sourceRevision, items: [...items.values()] }
}

function record(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === 'object' && !Array.isArray(value)
}
function text(value: unknown): value is string {
  return typeof value === 'string'
}
function path(value: unknown): value is string {
  return text(value) && !value.includes('\0') && !!value && isAbsolute(value) && resolve(value) === value
}

/** SDK's real command source is required. Names and the JSON body are not source receipts. */
export function capabilityCommandFrom(commands: CapabilityCommands, name: string, sourcePath: string): boolean {
  // The native runtime replaces only the exact materialized first-party module.
  // Ordinary CLI composition keeps the original source path.
  if (name === 'plan' && sourcePath.endsWith('/pion-plan-mode-extension.ts')
    && commands.some(command => command.name === name && command.sourceInfo?.path === '<inline:pion-owned-plan-mode>')) {
    sourcePath = '<inline:pion-owned-plan-mode>'
  }
  return commands.filter(command => command.name === name).length === 1 && commands.some(command =>
    command.name === name && command.source === 'extension' && command.sourceInfo?.path === sourcePath
    && command.sourceInfo.source === (sourcePath.startsWith('<inline:') ? 'inline' : 'cli')
    && command.sourceInfo.scope === 'temporary' && command.sourceInfo.origin === 'top-level')
}

/** Return only the explicit public whitelist; never spread a runtime payload. */
export function readCapabilityRuntimeNotice(commands: CapabilityCommands, scope: {
  cwd: string; sessionPath?: string; revision?: number; runtimeId?: string; retiredRuntimeIds?: readonly string[]
}): CapabilityRuntimeNotice {
  if (!Array.isArray(commands)
    || !capabilityCommandFrom(commands, CAPABILITY_RUNTIME_COMMAND, CAPABILITY_RUNTIME_SOURCE)) throw new Error('能力运行时来源未确认')
  const description = commands.find(command => command.name === CAPABILITY_RUNTIME_COMMAND)!.description
  if (typeof description !== 'string') throw new Error('能力运行时回执无效')
  const value: unknown = JSON.parse(description)
  if (!record(value) || value.version !== 1 || !Number.isSafeInteger(value.revision) || (value.revision as number) < 0
    || !text(value.runtimeId) || !value.runtimeId || !path(value.cwd) || value.cwd !== scope.cwd
    || (value.sessionPath !== undefined && !path(value.sessionPath)) || value.sessionPath !== scope.sessionPath
    || (scope.revision !== undefined && value.revision !== scope.revision)
    || (scope.runtimeId !== undefined && value.runtimeId !== scope.runtimeId)
    || scope.retiredRuntimeIds?.includes(value.runtimeId)
    || typeof value.subagentsEnabled !== 'boolean' || !Array.isArray(value.items)
    || !Array.isArray(value.notices) || !value.notices.every(notice => text(notice))) {
    throw new Error('能力运行时回执身份或修订不匹配')
  }
  const items = value.items.map(entry => {
    const item = parseCapabilityItem(entry)
    // A private receipt is atomic: one malformed entry rejects the whole notice.
    if (!item) throw new Error('能力运行时条目无效')
    return item
  })
  if (new Set(items.map(entry => entry.id)).size !== items.length) throw new Error('能力运行时条目重复')
  return { version: 1, revision: value.revision as number, runtimeId: value.runtimeId, cwd: value.cwd,
    ...(value.sessionPath !== undefined ? { sessionPath: value.sessionPath as string } : {}),
    subagentsEnabled: value.subagentsEnabled, items, notices: [...value.notices] as string[] }
}
