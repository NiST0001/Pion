import { ONEIRON_TOOLS } from '../../../shared/capabilities'
import { resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import type { PolicyExecutionRequest } from '../../../shared/desktop-protocol/policy-runtime'
import { encodeQuestionCustomAnswer, supportsCustomQuestionAnswer } from '../../../shared/question-answer'
import { RpcClient } from '@earendil-works/pi-coding-agent'
import type {
  ExtensionUiRequest, ExtensionUiResponse, ProjectToolPermissionPolicy, ToolPermissionRequest,
  ToolPermissionResolution, ToolPermissionRules
} from '../../../shared/types'
import { RUN_CHECKPOINT_MARKER, TOOL_PERMISSION_MARKER } from '../../tool-permissions'
import { parseToolPermissionMetadata } from '../tool-permission-request'
import type { BackendRecord, PendingExtensionUi, PendingProviderAuthUi, PendingToolPermission } from '../types'
import type { BridgeRuntime } from './runtime'

type PermissionsPort = Pick<BridgeRuntime,
  | 'backendPool' | 'capturePendingScope' | 'clearExtensionUiRequest' | 'clearToolPermissionRequest'
  | 'ensureRunCheckpoint' | 'handleToolPermissionExtensionRequest' | 'hostServicesClosing'
  | 'interruptOwnedTurn' | 'notifyToolPermissionRequested' | 'pendingRequests' | 'pendingScopeOwned'
  | 'policyEpoch' | 'policyPendingScopes' | 'policySessionGrants' | 'pushExtensionUiRequests'
  | 'pushToolPermissionRequests' | 'questionWaitStages' | 'respondToExtensionUi' | 'runStore'
  | 'scheduleCapabilityApplications' | 'toolPermissionStore' | 'yoloSessions'
>

export async function loadToolPermissions(bridge: PermissionsPort, { prepareExtension = true } = {}): Promise<void> {
  const results = await Promise.allSettled([bridge.toolPermissionStore.load(), bridge.runStore.load()])
  const errors = results.flatMap(result => result.status === 'rejected' ? [result.reason] : [])
  if (errors.length) throw new AggregateError(errors, 'Agent 存储初始化失败')
  // Native startup only reads. backendArgs materializes the generated
  // extension when a real runtime is requested.
  if (prepareExtension) await bridge.toolPermissionStore.ensureExtension()
}

export function getPendingToolPermissionRequests(bridge: PermissionsPort): ToolPermissionRequest[] {
  return bridge.pendingRequests.getToolPermissionRequests().map((request) => {
    // UI ownership follows the captured backend, not a canonical policy path
    // or extension metadata. Keep the private request unchanged for deny/grant.
    const backend = bridge.pendingRequests.getToolPermission(request.id)?.scope?.backend
    return backend ? { ...request, cwd: backend.cwd, sessionPath: backend.sessionPath } : request
  })
}

export function getPendingExtensionUiRequests(bridge: PermissionsPort): ExtensionUiRequest[] {
  return bridge.pendingRequests.getExtensionUiRequests()
}

export function getToolPermissionPolicy(bridge: PermissionsPort, cwd: string): Promise<ProjectToolPermissionPolicy> {
  return bridge.toolPermissionStore.getPolicy(cwd)
}

export function readNativeToolPermissionPolicy(bridge: PermissionsPort, cwd: string, assertCurrent: () => void) {
  return bridge.toolPermissionStore.readPolicySource(cwd, assertCurrent)
}

export function setNativeToolPermissionPolicy(
  bridge: PermissionsPort,
  cwd: string,
  updates: Partial<ToolPermissionRules> | null,
  expectedRevision: string,
  assertCurrent: () => void
) {
  return bridge.toolPermissionStore.setNativePolicy(cwd, updates, expectedRevision, assertCurrent)
}

export function setToolPermissionPolicy(
  bridge: PermissionsPort,
  cwd: string,
  updates: Partial<ToolPermissionRules> | null,
  assertCurrent: () => void = () => {}
): Promise<ProjectToolPermissionPolicy> {
  return bridge.toolPermissionStore.setPolicy(cwd, updates, assertCurrent)
}

export function clearToolPermissionRequest(bridge: PermissionsPort, id: string, _approved = false): PendingToolPermission | null {
  const pending = bridge.pendingRequests.clearToolPermissionRequest(id)
  bridge.policyPendingScopes.delete(id)
  pending?.resolveApproval?.(false)

  bridge.scheduleCapabilityApplications()
  return pending
}

export function clearBackendToolPermissionRequests(bridge: PermissionsPort, backendKey: string): void {
  for (const request of bridge.pendingRequests.getToolPermissionRequests()) {
    const pending = bridge.pendingRequests.getToolPermission(request.id)
    if (pending?.backendKey === backendKey) {
      bridge.policyPendingScopes.delete(request.id)
      pending.resolveApproval?.(false)
    }
  }
  bridge.pendingRequests.clearBackendToolPermissionRequests(backendKey)
}

export function clearExtensionUiRequest(bridge: PermissionsPort, id: string): PendingExtensionUi | null {
  const pending = bridge.pendingRequests.clearExtensionUiRequest(id)
  bridge.scheduleCapabilityApplications()
  return pending
}

export function clearBackendExtensionUiRequests(bridge: PermissionsPort, backendKey: string): void {
  bridge.pendingRequests.clearBackendExtensionUiRequests(backendKey)
}

function clearProviderAuthUiRequest(bridge: PermissionsPort, id: string): PendingProviderAuthUi | null {
  return bridge.pendingRequests.clearProviderAuthUiRequest(id)
}

export function respondToExtensionUi(client: RpcClient, id: string, response: ExtensionUiResponse): void {
  // Pi 0.84 documents extension_ui_response but RpcClient does not expose a
  // public sender for it. Write the documented JSONL frame to its child stdin
  // until the SDK provides a first-class method.
  const process = (client as unknown as {
    process: {
      stdin?: {
        destroyed?: boolean
        writable?: boolean
        write(data: string): unknown
      }
    } | null
  }).process
  const stdin = process?.stdin
  if (!stdin || stdin.destroyed || stdin.writable === false) {
    throw new Error('Agent 交互请求已失效')
  }
  stdin.write(`${JSON.stringify({ type: 'extension_ui_response', id, ...response })}\n`)
}

export async function authorizeRuntimeExecution(
  bridge: PermissionsPort,
  backend: BackendRecord,
  client: RpcClient,
  input: PolicyExecutionRequest,
  assertPipe: () => void
): Promise<() => void> {
  const scope = bridge.capturePendingScope(backend)
  const permission = input.permission
  const assertScope = () => {
    assertPipe()
    if (bridge.hostServicesClosing || client !== backend.client || !bridge.pendingScopeOwned(scope, backend)) {
      throw new Error('工具执行所属 Agent 已退休')
    }
  }
  assertScope()
  // These native coordination tools have no permission categories; their
  // separate admission checks still apply and the inherited pipe stays live.
  if (!permission && input.categories.length === 0
    && [ONEIRON_TOOLS.task, ONEIRON_TOOLS.askUser, ONEIRON_TOOLS.subagents].some(name => name === input.toolName)
    && resolve(input.cwd) === resolve(backend.cwd)) {
    const epoch = bridge.policyEpoch
    return () => { assertScope(); if (bridge.policyEpoch !== epoch) throw new Error('工具执行授权已过期') }
  }
  if (!permission || permission.toolName !== input.toolName || resolve(input.cwd) !== resolve(backend.cwd)
    || permission.policyCategories.length !== input.categories.length
    || permission.policyCategories.some(category => !input.categories.includes(category))) {
    throw new Error('工具执行权限元数据缺失或归属不匹配')
  }
  await bridge.toolPermissionStore.load()
  assertScope()
  const rules = bridge.toolPermissionStore.getPolicySnapshot(backend.cwd).rules
  if (input.categories.some(category => rules[category] === 'deny')) throw new Error('工具权限策略已拒绝执行')
  const forced = !permission.canRemember || permission.risks.length > 0
    || input.toolName === 'codemode'

  const yolo = bridge.yoloSessions.has(backend.key)

  const memo = bridge.policySessionGrants.get(client)
  const combination = JSON.stringify([...input.categories].sort())
  const granted = memo?.epoch === bridge.policyEpoch && memo.combinations.has(combination)
  const requiresApproval = !yolo && (forced || (input.categories.some(category => rules[category] !== 'allow') && !granted))
  let epoch = bridge.policyEpoch
  if (requiresApproval) {
    const id = randomUUID(), createdAt = Date.now()
    const request: ToolPermissionRequest = {
      id, cwd: backend.cwd, sessionPath: backend.sessionPath, toolName: permission.toolName,
      category: permission.category, policyCategories: [...permission.policyCategories],
      summary: permission.subagent ? `子代理 · ${permission.summary}` : permission.summary,
      detail: permission.detail, risks: [...permission.risks], canRemember: !forced,
      ...(permission.subagent ? { subagent: true } : {}),
      createdAt, timeoutAt: null
    }
    const result = await new Promise<{ allowed: boolean; epoch: object }>(resolveApproval => {
      bridge.pendingRequests.addToolPermission(id, {
        request, backendKey: backend.key, extensionRequestId: '', scope,
        resolveApproval: allowed => resolveApproval({ allowed, epoch: bridge.policyEpoch })
      })
      bridge.policyPendingScopes.set(id, assertScope)
      bridge.notifyToolPermissionRequested(request)
      bridge.pushToolPermissionRequests()
    })
    if (!result.allowed) throw new Error('工具执行未获授权')
    epoch = result.epoch
  }
  return () => {
    assertScope()
    if (bridge.policyEpoch !== epoch || input.categories.some(category => bridge.toolPermissionStore.getPolicySnapshot(backend.cwd).rules[category] === 'deny')) {
      throw new Error('工具执行授权已过期')
    }
  }
}

export async function resolveToolPermission(
  bridge: PermissionsPort,
  requestId: string,
  resolution: ToolPermissionResolution
): Promise<ProjectToolPermissionPolicy | null> {
  if (!['allow-once', 'allow-session', 'allow-project', 'deny'].includes(resolution)) {
    throw new Error('无效的工具权限决定')
  }
  const pending = bridge.pendingRequests.getToolPermission(requestId)
  if (!pending) throw new Error('工具权限请求已结束')
  if (
    (resolution === 'allow-session' || resolution === 'allow-project')
    && (!pending.request.canRemember || pending.request.risks.length > 0)
  ) {
    throw new Error('目录外、敏感路径和高风险操作只能单次允许')
  }

  const backend = bridge.backendPool.get(pending.backendKey)
  const assertPending = () => {
    if (bridge.hostServicesClosing || (pending.request.timeoutAt !== null && Date.now() >= pending.request.timeoutAt)
      || bridge.pendingRequests.getToolPermission(requestId) !== pending
      || !backend || !bridge.pendingScopeOwned(pending.scope, backend)) {
      throw new Error('工具权限请求已结束或所属会话已关闭')
    }
    bridge.policyPendingScopes.get(requestId)?.()
  }
  try { assertPending() } catch (error) { bridge.clearToolPermissionRequest(requestId); throw error }
  if (!backend) throw new Error('发起请求的 Agent 会话已关闭')
  let policy: ProjectToolPermissionPolicy | null = null
  let effectiveResolution = resolution
  if (resolution === 'allow-project') {
    policy = await bridge.toolPermissionStore.allowProjectCategories(
      pending.request.cwd,
      pending.request.policyCategories,
      assertPending
    )
    if (pending.request.policyCategories.some((category) => policy?.rules[category] === 'deny')) {
      effectiveResolution = 'deny'
    }
    if (bridge.pendingRequests.getToolPermission(requestId) !== pending) {
      throw new Error('工具权限请求已结束')
    }
    if (!bridge.pendingScopeOwned(pending.scope, backend)) {
      bridge.clearToolPermissionRequest(requestId)
      throw new Error('发起请求的 Agent 会话已关闭')
    }
  }
  // A denial still blocks execution; only a resulting tool error (or timeout)
  // latches the queue. It is not, by itself, an interrupted assistant turn.
  assertPending()
  if (pending.resolveApproval) {
    const denied = pending.request.policyCategories.some(category => bridge.toolPermissionStore.getPolicySnapshot(pending.request.cwd).rules[category] === 'deny')
    const approved = effectiveResolution !== 'deny' && !denied
    if (approved && effectiveResolution === 'allow-session') {
      let memo = bridge.policySessionGrants.get(pending.scope!.client)
      if (!memo || memo.epoch !== bridge.policyEpoch) {
        memo = { epoch: bridge.policyEpoch, combinations: new Set() }
        bridge.policySessionGrants.set(pending.scope!.client, memo)
      }
      memo.combinations.add(JSON.stringify([...pending.request.policyCategories].sort()))
    }
    pending.resolveApproval(approved)
  } else bridge.respondToExtensionUi(pending.scope!.client, pending.extensionRequestId, { value: effectiveResolution })
  bridge.clearToolPermissionRequest(requestId, effectiveResolution !== 'deny')
  return policy
}

export async function resolveExtensionUiRequest(bridge: PermissionsPort, requestId: string, response: ExtensionUiResponse): Promise<void> {
  const extensionPending = bridge.pendingRequests.getExtensionUi(requestId)
  const providerPending = bridge.pendingRequests.getProviderAuthUi(requestId)
  const request = extensionPending?.request ?? providerPending?.request
  if (!request) throw new Error('交互请求已结束')
  if (!response || typeof response !== 'object') throw new Error('无效的交互响应')
  let resolvedResponse = response
  if ('customAnswer' in response) {
    if (Array.isArray(response) || Object.keys(response).length !== 1
      || !extensionPending || providerPending || request.source === 'provider-auth'
      || !supportsCustomQuestionAnswer(request) || typeof response.customAnswer !== 'string'
      || !response.customAnswer.trim()) {
      throw new Error('无效的交互响应')
    }
    resolvedResponse = { value: encodeQuestionCustomAnswer(response.customAnswer) }
  } else {
    const cancelled = 'cancelled' in response && response.cancelled === true
    const hasValue = 'value' in response
      && typeof response.value === 'string'
    const valid = cancelled || (request.method === 'confirm'
      ? 'confirmed' in response && typeof response.confirmed === 'boolean'
      : request.method === 'select'
        ? hasValue && Boolean(request.options?.includes(response.value))
        : hasValue)
    if (!valid) throw new Error('无效的交互响应')
  }

  if (providerPending) {
    clearProviderAuthUiRequest(bridge, requestId)
    providerPending.resolve(response)
    return
  }

  const pending = extensionPending as PendingExtensionUi
  const backend = bridge.backendPool.get(pending.backendKey)
  if (!backend || !bridge.pendingScopeOwned(pending.scope, backend)) {
    bridge.clearExtensionUiRequest(requestId)
    throw new Error('发起请求的 Agent 会话已关闭')
  }
  // Ordinary cancellation/negative answers do not establish or clear a pause.
  // Timeout callbacks latch independently, before sending their cancellation.
  bridge.respondToExtensionUi(pending.scope!.client, pending.extensionRequestId, resolvedResponse)
  bridge.clearExtensionUiRequest(requestId)
}

export function handleToolPermissionExtensionRequest(bridge: PermissionsPort, backend: BackendRecord, event: unknown): boolean {
  if (typeof event !== 'object' || event === null) return false
  const request = event as {
    type?: string
    id?: string
    method?: string
    title?: string
    timeout?: number
  }
  if (
    request.type !== 'extension_ui_request'
    || request.method !== 'select'
    || typeof request.id !== 'string'
    || typeof request.title !== 'string'
  ) return false

  const scope = bridge.capturePendingScope(backend)
  // Silent checkpoint gate: create the run checkpoint before the first
  // write-capable tool executes, then release the tool immediately.
  if (request.title === RUN_CHECKPOINT_MARKER) {
    void bridge.ensureRunCheckpoint(backend)
      .catch((error: unknown) => {
        console.error('[oneiron] lazy checkpoint failed:', error)
      })
      .finally(() => {
        if (bridge.pendingScopeOwned(scope, backend)) {
          bridge.respondToExtensionUi(scope.client, request.id as string, { value: 'ready' })
        }
      })
    return true
  }

  if (!request.title.startsWith(TOOL_PERMISSION_MARKER)) return false

  try {
    const parsed = parseToolPermissionMetadata(request.title)
    if (!parsed) throw new Error('权限请求元数据无效')
    const categories = parsed.policyCategories
    const category = parsed.category

    // Yolo mode auto-approves every permission prompt for this session
    // without persisting any project rule or showing UI.
    if (bridge.yoloSessions.has(backend.key)) {

      bridge.respondToExtensionUi(backend.client, request.id, { value: 'allow-once' })
      return true
    }
    const id = randomUUID()
    const createdAt = Date.now()
    const timeoutMs = typeof request.timeout === 'number' ? request.timeout : null
    const permissionRequest: ToolPermissionRequest = {
      id,
      cwd: parsed.cwd,
      sessionPath: parsed.sessionPath ?? backend.sessionPath,
      toolName: parsed.toolName,
      category,
      policyCategories: [...new Set(categories)],
      summary: parsed.subagent ? `子代理 · ${parsed.summary}` : parsed.summary,
      ...(parsed.subagent ? { subagent: true } : {}),
      detail: parsed.detail,
      risks: parsed.risks,
      canRemember: parsed.canRemember,
      createdAt,
      timeoutAt: timeoutMs === null ? null : createdAt + timeoutMs
    }
    const timeout = timeoutMs === null ? undefined : setTimeout(() => {
      if (bridge.pendingRequests.getToolPermission(id)?.scope === scope && bridge.pendingScopeOwned(scope, backend)) {
        bridge.interruptOwnedTurn(backend, scope.runId)
      }
      bridge.clearToolPermissionRequest(id)
    }, timeoutMs)
    bridge.pendingRequests.addToolPermission(id, {
      request: permissionRequest,
      backendKey: backend.key,
      extensionRequestId: request.id,
      scope,
      timeout
    })
    bridge.notifyToolPermissionRequested(permissionRequest)
    bridge.pushToolPermissionRequests()
  } catch (error) {
    console.error('[oneiron] invalid tool permission request:', error)
    bridge.interruptOwnedTurn(backend, scope.runId)
    bridge.respondToExtensionUi(backend.client, request.id, { value: 'deny' })
  }
  return true
}

export function handleExtensionUiRequest(bridge: PermissionsPort, backend: BackendRecord, event: unknown): boolean {
  if (bridge.handleToolPermissionExtensionRequest(backend, event)) return true
  if (typeof event !== 'object' || event === null) return false
  const source = event as {
    type?: string
    id?: string
    method?: string
    title?: string
    options?: unknown
    message?: unknown
    placeholder?: unknown
    prefill?: unknown
    timeout?: unknown
  }
  if (source.type !== 'extension_ui_request') return false
  if (!['select', 'confirm', 'input', 'editor'].includes(source.method ?? '')) return false
  if (typeof source.id !== 'string') return true

  const scope = bridge.capturePendingScope(backend)
  const cancelInvalidRequest = (message: string): true => {
    bridge.interruptOwnedTurn(backend, scope.runId)
    console.error(`[oneiron] invalid extension UI request: ${message}`)
    try {
      bridge.respondToExtensionUi(backend.client, source.id as string, { cancelled: true })
    } catch (error) {
      console.error('[oneiron] failed to cancel invalid extension UI request:', error)
    }
    return true
  }
  if (typeof source.title !== 'string') {
    return cancelInvalidRequest('missing title')
  }

  const method = source.method as ExtensionUiRequest['method']
  const options = method === 'select' && Array.isArray(source.options)
    ? source.options.filter((option): option is string => typeof option === 'string')
    : undefined
  if (method === 'select' && !options) {
    return cancelInvalidRequest('select request has no options')
  }
  if (method === 'confirm' && typeof source.message !== 'string') {
    return cancelInvalidRequest('confirm request has no message')
  }

  const id = randomUUID()
  const createdAt = Date.now()
  const requestedTimeout = typeof source.timeout === 'number' && Number.isFinite(source.timeout)
    ? source.timeout
    : null
  const questionStage = bridge.questionWaitStages?.get(backend)
  const question = questionStage && (method === 'select' || method === 'input')
    && bridge.pendingScopeOwned(questionStage.scope, backend) ? questionStage : undefined
  if (questionStage) bridge.questionWaitStages?.delete(backend)
  const timeoutMs = question ? question.timeoutMs : requestedTimeout
  const request: ExtensionUiRequest = {
    id,
    cwd: backend.cwd,
    sessionPath: backend.sessionPath,
    method,
    title: source.title,
    options,
    message: typeof source.message === 'string' ? source.message : undefined,
    placeholder: typeof source.placeholder === 'string' ? source.placeholder : undefined,
    prefill: typeof source.prefill === 'string' ? source.prefill : undefined,
    createdAt,
    timeoutAt: timeoutMs === null ? null : createdAt + timeoutMs,
    ...(question ? { question: true } : {})
  }
  const timeout = timeoutMs === null ? undefined : setTimeout(() => {
    const pending = bridge.pendingRequests.getExtensionUi(id)
    if (!pending) return
    if (!bridge.pendingScopeOwned(pending.scope, backend)) {
      bridge.clearExtensionUiRequest(id)
      return
    }
    bridge.interruptOwnedTurn(backend, pending.scope?.runId)
    try {
      bridge.respondToExtensionUi(pending.scope!.client, pending.extensionRequestId, { cancelled: true })
    } catch (error) {
      console.error('[oneiron] failed to time out extension UI request:', error)
    }
    bridge.clearExtensionUiRequest(id)
  }, timeoutMs)
  bridge.pendingRequests.addExtensionUi(id, {
    request,
    backendKey: backend.key,
    extensionRequestId: source.id,
    scope,
    timeout
  })
  bridge.pushExtensionUiRequests()
  return true
}
