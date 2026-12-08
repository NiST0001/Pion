import { isAbsolute, resolve } from 'node:path'
import { RpcClient, VERSION } from '@earendil-works/pi-coding-agent'
import {
  CAPABILITY_RUNTIME_COMMAND, CAPABILITY_RUNTIME_MAX_CHARS, CAPABILITY_RUNTIME_SOURCE,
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
  /** A rejected replacement RPC can be a timeout, not a negative close receipt. */
  quarantined?: boolean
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
  if (!state.applyPromise && !state.quarantined) state.state = 'pending'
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

export type CapabilityRpcRejection = { command: 'set_model'; provider: string; modelId: string } | { command: 'compact' }
  | { command: 'export_html' | 'set_thinking_level'; requestId: string | undefined }
const negativeResponses = new WeakMap<Error, { client: RpcClient; command: string; requestId: string; message: string }>()
const observedClients = new WeakSet<RpcClient>()
type RpcInternals = {
  getData(response: unknown): unknown
  send(command: { type: string }): Promise<unknown>
  requestId?: number
}

function decodeCapabilityResponse(
  client: RpcClient, decode: RpcInternals['getData'], receiver: RpcInternals, response: unknown, thinkingRequestId?: string
): unknown {
  try { return decode.call(receiver, response) }
  catch (error) {
    if (error instanceof Error && record(response) && response.type === 'response' && response.success === false
      && typeof response.id === 'string' && /^req_[1-9][0-9]*$/.test(response.id)
      && (response.command === 'set_model' || response.command === 'compact' || response.command === 'export_html'
        || (response.command === 'set_thinking_level' && response.id === thinkingRequestId))
      && typeof response.error === 'string' && response.error === error.message) {
      negativeResponses.set(error, { client, command: response.command, requestId: response.id, message: response.error })
    }
    throw error
  }
}

/** SDK 1.4.0 erases RPC negatives into ordinary Errors in getData. Observe that
 * exact decoder; the next request ID belongs to a synchronously invoked command. */
function observeCapabilityRpcDecoder(client: RpcClient): string | undefined {
  if (VERSION !== '1.4.0') return
  const rpc = client as unknown as RpcInternals
  if (!observedClients.has(client)) {
    const decode = (RpcClient.prototype as unknown as RpcInternals).getData
    if (typeof decode !== 'function' || rpc.getData !== decode) return
    rpc.getData = function (this: RpcInternals, response) { return decodeCapabilityResponse(client, decode, this, response) }
    observedClients.add(client)
  }
  const requestId = rpc.requestId
  return typeof requestId === 'number' && Number.isSafeInteger(requestId) && requestId >= 0 && requestId < Number.MAX_SAFE_INTEGER
    ? `req_${requestId + 1}` : undefined
}

export function observeCapabilityRpcRejections(client: RpcClient): string | undefined
export function observeCapabilityRpcRejections<T>(client: RpcClient, invokeThinking: (requestId: string | undefined) => Promise<T>): Promise<T>
export function observeCapabilityRpcRejections<T>(client: RpcClient, invokeThinking?: (requestId: string | undefined) => Promise<T>): string | undefined | Promise<T> {
  const requestId = observeCapabilityRpcDecoder(client)
  if (!invokeThinking) return requestId
  const rpc = client as unknown as RpcInternals
  const { send, getData } = RpcClient.prototype as unknown as RpcInternals
  if (!requestId || typeof send !== 'function' || typeof getData !== 'function' || rpc.send !== send) return invokeThinking(undefined)

  // setThinkingLevel only awaits send(), discarding even negative responses.
  // Inspect the original send's matched reply for this invocation only. Its
  // timeout/pipe rejection bypasses decoding and remains unknown to the owner.
  const hadOwnSend = Object.hasOwn(rpc, 'send')
  rpc.send = function (this: RpcInternals, command) {
    const pending = send.call(this, command)
    if (command.type !== 'set_thinking_level') return pending
    return pending.then(response => {
      if (!record(response) || response.type !== 'response' || response.command !== command.type
        || response.id !== requestId || typeof response.success !== 'boolean') throw new Error('Thinking level RPC response mismatch')
      if (!response.success) decodeCapabilityResponse(client, getData, this, response, requestId)
      return response
    })
  }
  try { return invokeThinking(requestId) }
  finally {
    if (hadOwnSend) rpc.send = send
    else Reflect.deleteProperty(rpc, 'send')
  }
}

export function knownCapabilityRpcRejection(client: RpcClient, error: unknown, expected?: CapabilityRpcRejection): boolean {
  if (!(error instanceof Error) || !expected) return false
  const receipt = negativeResponses.get(error)
  negativeResponses.delete(error)
  if (!receipt || receipt.client !== client || receipt.command !== expected.command) return false
  if (expected.command === 'export_html' || expected.command === 'set_thinking_level') return receipt.requestId === expected.requestId
  return expected.command === 'set_model'
    ? receipt.message === `Model not found: ${expected.provider}/${expected.modelId}`
      || receipt.message === `No API key for ${expected.provider}/${expected.modelId}`
    : receipt.message === 'Nothing to compact (session too small)' || receipt.message === 'Already compacted'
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
      if (items.size >= 1024) break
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
function text(value: unknown, max: number): value is string {
  return typeof value === 'string' && value.length <= max && !/[\u0000-\u001f\u007f]/.test(value)
}
function path(value: unknown): value is string {
  return text(value, 16_000) && !!value && isAbsolute(value) && resolve(value) === value
}

/** SDK's real command source is required. Names and the JSON body are not source receipts. */
export function capabilityCommandFrom(commands: CapabilityCommands, name: string, sourcePath: string): boolean {
  return commands.filter(command => command.name === name).length === 1 && commands.some(command =>
    command.name === name && command.source === 'extension' && command.sourceInfo?.path === sourcePath
    && command.sourceInfo.source === (sourcePath.startsWith('<inline:') ? 'inline' : 'cli')
    && command.sourceInfo.scope === 'temporary' && command.sourceInfo.origin === 'top-level')
}

/** Return only the explicit public whitelist; never spread a runtime payload. */
export function readCapabilityRuntimeNotice(commands: CapabilityCommands, scope: {
  cwd: string; sessionPath?: string; revision?: number; runtimeId?: string; retiredRuntimeIds?: readonly string[]
}): CapabilityRuntimeNotice {
  if (!Array.isArray(commands) || commands.length > 4096
    || !capabilityCommandFrom(commands, CAPABILITY_RUNTIME_COMMAND, CAPABILITY_RUNTIME_SOURCE)) throw new Error('能力运行时来源未确认')
  const description = commands.find(command => command.name === CAPABILITY_RUNTIME_COMMAND)!.description
  if (typeof description !== 'string' || description.length > CAPABILITY_RUNTIME_MAX_CHARS) throw new Error('能力运行时回执无效')
  const value: unknown = JSON.parse(description)
  if (!record(value) || value.version !== 1 || !Number.isSafeInteger(value.revision) || (value.revision as number) < 0
    || !text(value.runtimeId, 256) || !value.runtimeId || !path(value.cwd) || value.cwd !== scope.cwd
    || (value.sessionPath !== undefined && !path(value.sessionPath)) || value.sessionPath !== scope.sessionPath
    || (scope.revision !== undefined && value.revision !== scope.revision)
    || (scope.runtimeId !== undefined && value.runtimeId !== scope.runtimeId)
    || scope.retiredRuntimeIds?.includes(value.runtimeId)
    || typeof value.subagentsEnabled !== 'boolean' || !Array.isArray(value.items) || value.items.length > 1024
    || !Array.isArray(value.notices) || value.notices.length > 65 || !value.notices.every(notice => text(notice, 512))) {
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
