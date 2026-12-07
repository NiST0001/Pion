import { basename, dirname, isAbsolute, join, resolve } from 'node:path'
import { createHash, randomUUID } from 'node:crypto'
import { link, mkdir, open, readFile, realpath, stat, unlink, writeFile } from 'node:fs/promises'
import { constants as fsConstants, type BigIntStats } from 'node:fs'
import type { AgentHostServices, AgentHostWindow } from '../../host/agent-host'
import type { AgentRuntimeFactory } from '../../host/agent-runtime'
import type { NativeP4ModeLease } from '../../host/native/business/capabilities'
import type { NativeGeneratedImageClaimer } from '../../host/native/media/generated-images'
import type { NativeGeneratedImageTransfer, PolicyExecutionRequest } from '../../shared/desktop-protocol/policy-runtime'
import { IMAGE_GENERATION_TOOL_NAME } from '../../shared/image-generation'
import { generatedImageBridgeReceipt, type GeneratedImageBranchReader, type GeneratedImageScope } from './generated-image-bridge-receipt'
import type { NativeP4TaskScope } from '../../shared/desktop-protocol/native-p4-tasks'
import type { NativeP4ModelsLease } from '../../host/native/business/models'
import type { NativeConversationTarget } from '../../shared/desktop-protocol/native-conversation'
import type { NativeRuntimeDiagnostics } from '../../shared/desktop-protocol/native-command-diagnostics'
import { projectRuntimeStderr, unavailableStderr } from './native-diagnostics'
import { nativeModelDisplayName, nativeModelText, nativeThinkingLevels, type NativeP4ModelIdentity } from '../../shared/desktop-protocol/native-p4-models'
import { getSupportedThinkingLevels } from '@earendil-works/pi-ai'
import { attachPolicyOwnerPipe } from '../../host/policy-pipe'
import type { Duplex } from 'node:stream'
import { describeAgentSdkPaths, type AgentSdkPaths } from '../../host/agent-sdk-paths'
import { subagentSettingsFilePath } from '../subagent-settings'
import { questionSettingsFilePath, type QuestionSettingsStore } from '../question-settings'
import type { UsageLedgerCollector } from '../../shared/usage-overview'
import { capabilityEnabled, CAPABILITY_RUNTIME_COMMAND, DEFAULT_CAPABILITY_PREFERENCES, type CapabilitySettingsSnapshot, type CapabilitySettingsUpdate } from '../../shared/capability-settings'
import type { CapabilitySettingsStore } from '../capability-settings'
import { readCapabilityResources } from '../capability-catalogue'
import { capabilityApplication, capabilityBackendIdle, capabilityCommandFrom, capabilityNeedsApplication, knownCapabilityRpcRejection, markCapabilityResourcesChanged, newBackendCapabilityState, observeCapabilityRpcRejections, readCapabilityRuntimeNotice, rememberCapabilityRuntimeItems, type CapabilityCommands, type CapabilityRpcRejection } from './capability-state'
import { encodeQuestionCustomAnswer, supportsCustomQuestionAnswer } from '../../shared/question-answer'
import { QUESTION_WAIT_WIDGET_KEY, parseQuestionWaitMetadata, type QuestionWaitMetadata } from '../../shared/question-settings'
import { DEFAULT_SUBAGENTS_ENABLED } from '../../shared/subagents'
import { IPC_EVENTS } from '../../shared/ipc'
import type { McpStatusSnapshot, McpStatusTarget } from '../../shared/mcp'
import type { PiChangelog, SessionCommandInfo, SessionCommandTarget } from '../../shared/slash-command-protocol'
import {
  publishSessionCommandExport,
  readPiChangelog,
  SESSION_COMMAND_TEXT_MAX_BYTES,
  SessionCommandFileStateUnknownError,
  sessionCommandExportPath,
  sessionCommandJsonl,
  writeSessionCommandJsonl
} from './slash-command-files'
import {
  ProjectTrustStore,
  RpcClient,
  SessionManager,
  SettingsManager,
  VERSION,
  hasTrustRequiringProjectResources
} from '@earendil-works/pi-coding-agent'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type {
  AddModelProviderInput,
  AgentCapabilities,
  AgentMode,
  AgentStatus,
  BranchInfo,
  DeleteSessionResult,
  ExtensionUiRequest,
  ExtensionUiResponse,
  ForkMessageOption,
  ImageContent,
  MessageRevertRequest,
  MessageRevertResult,
  ModelOption,
  ModelProviderAuthState,
  ModelProviderAuthType,
  ModelProviderInfo,
  ProjectToolPermissionPolicy,
  ProjectTrustInfo,
  RunCheckpointStatus,
  SessionEntriesPage,
  SessionHistoryIndex,
  SessionInfo,
  SessionMeta,
  SessionTaskRun,
  SkillInfo,
  SlashCommandInfo,
  ToolPermissionRequest,
  ToolPermissionResolution,
  ToolPermissionRules,
  WireEntry,
  WireMessage
} from '../../shared/types'
import { messageText, messageThinking, messageToolCalls, messageTimestamp, QueuedMessageTargetError } from '../../shared/types'
import {
  deriveSessionTaskRuns,
  taskHistorySnapshotFromEntry,
  taskHistorySnapshotFromResult
} from '../../shared/task-history'
import type { SessionTaskHistoryEvent } from '../../shared/task-history'
import { AsyncLocalStorage } from 'node:async_hooks'
import { createWorktreeBranch, listBranchInfos, renameGitBranch, type NativeWorktreeHooks } from '../git'
import {
  createGitRunCheckpoint,
  inspectGitRunCheckpoint,
  rollbackGitRunCheckpoint
} from '../checkpoints'
import { pionRuntimePath } from '../pi-runtime'
import type {
  RunOperation,
  RunOperationState,
  RunRecoveryCandidate,
  RunTelemetryQuery,
  RunTelemetryUpdate
} from '../../shared/operations'
import { EMPTY_TOKEN_USAGE, RunStore } from '../run-store'
import {
  RUN_CHECKPOINT_MARKER,
  TOOL_PERMISSION_MARKER,
  TOOL_PERMISSION_TIMEOUT_MS,
  ToolPermissionStore
} from '../tool-permissions'
import { parseToolPermissionMetadata } from './tool-permission-request'
import { computerUsePolicyCategories } from '../tool-permissions'
import { ComputerUseAgentBridge, ComputerUseAgentProtocolError, type ComputerUseAgentAdmission, type ComputerUseAgentBridgeOptions } from './computer-use-bridge'
import { COMPUTER_USE_ACT_TOOL, COMPUTER_USE_OBSERVE_TOOL, COMPUTER_USE_AGENT_LIMITS, COMPUTER_USE_AGENT_SOURCE_FIELD, isComputerUseAgentTitle, parseComputerUseAgentSource, stripComputerUseAgentImages, type ComputerUseAgentRequest, type ComputerUseAgentSource } from '../../shared/computer-use-agent'
import type { ComputerUseOwner } from '../../shared/computer-use'
import { ensureNativeTaskExtension } from './task-planning'
import { ensureNativePlanModeExtension } from './plan-mode'
import { BackendPool } from './backend-pool'
import { SessionListCache } from './session-list-cache'
import { SessionTokenCache } from './session-token-cache'
import { SessionDiscovery } from './session-discovery'
import { readNativeMessageRevert, revertSessionMessage, type NativeMessageRevertProof } from './message-revert'
import { publishSessionChild, type SessionPublicationFact } from './session-publication'
import { prepareProcessStart, stopWithProcessExitBarrier } from '../process-exit'
import { prepareWorktreeBranchDeletion } from '../git/branch-delete'
import type { BranchDeleteRequest, BranchDeleteResult } from '../../shared/branches'
import { applyBackendEvent } from './backend-events'
import { SessionNotificationTurn } from './session-notification'
import type { NotificationSessionContext, SessionCompletionNotice } from '../system-notifications'
import { LiveSessionProjection, type LiveMessageIdentityScope } from './live-session-state'
import { reclaimCompletedToolReceipts } from './completed-tool-receipts'
import type { ToolReceiptArchive } from './tool-receipt-archive'
import { SubagentSessionStore } from './subagent-session-store'
import { SUBAGENT_SESSION_WIDGET_KEY } from '../../shared/subagent-sessions'
import type { SubagentSessionList, SubagentSessionSnapshot } from '../../shared/subagent-sessions'
import {
  cacheMcpStatusWidget,
  isMcpStatusWidget,
  mcpBackendScope,
  projectMcpStatusTarget,
  readCachedMcpStatus,
  unknownMcpStatus,
  waitingMcpStatus
} from './mcp-status-bridge'
import { PendingRequestStore } from './pending-requests'
import { projectQueueSnapshot } from './queue-projection'
import { ProviderAuthUi } from './provider-auth-ui'
import type { SessionModelPreferenceStore } from '../app-settings'
import { ProviderConfigStore } from '../provider-config'
import type { ProviderVisibilityStore } from '../provider-visibility'
import { ProviderAuthService } from '../provider-auth'
import { loadAgentCapabilities } from './capabilities'
import { restoreSessionModelPreference } from './session-preferences'
import {
  filterToolResults,
  sessionBranch,
  sessionMode,
  sessionTasks,
  sessionTurnTimings,
  toTreeNodeLite,
  toWireEntry,
  toolCallIds
} from './wire'

import {
  BUILTIN_SLASH_COMMANDS,
  CHECKPOINT_CHANNEL,
  EVENT_CHANNEL,
  EXTENSION_UI_CHANNEL,
  EXTENSION_UI_TIMEOUT_MS,
  MODEL_PROVIDER_AUTH_CHANNEL,
  RUNNING_SESSIONS_CHANNEL,
  RUN_TELEMETRY_CHANNEL,
  SESSIONS_CHANNEL,
  STATE_CHANNEL,
  STATE_REFRESH_EVENTS,
  STATUS_CHANNEL,
  TOOL_PERMISSION_CHANNEL,
  TREE_CHANNEL,
  UNREAD_SESSIONS_CHANNEL
} from './constants'
import type {
  BackendPhase,
  BackendRecord,
  BackendSessionInfoQuery,
  BackendSessionInfoScope,
  BackendSessionInfoSnapshot,
  PendingExtensionUi,
  PendingBackendScope,
  PendingProviderAuthUi,
  PendingToolPermission,
  ProviderAuthOperation,
  PushedTree,
  RunCompletedListener,
  SessionCompletedListener,
  ToolPermissionRequestedListener
} from './types'
import {
  addTokenUsage,
  normalizeTokenUsage,
  pathExists,
  promptPreview
} from './utils'

import { transferSnapshotThinkingSummary } from '../../shared/responses-display-summary'
import { NATIVE_USER_APPEND_ENTRY, NATIVE_USER_APPEND_ENV, nativeUserAppendStart } from '../../host/native/conversation/history-live-evidence'
import type { NativeHistorySourceSnapshot } from '../../host/native/conversation/history-reader'

// Reviewed with the pinned 1.4.0 adapter: spawn and process assignment precede
// the first await. Only that exact entry can attest a null, never-created child.
const PINNED_RPC_START = RpcClient.prototype.start
const HISTORY_STOP_WAIT_MS = 5_000

/** Keep SDK envelopes intact. Only message/tool-result display payloads are
 * copied and bounded; their programmatic structuredContent stays in the SDK. */
export function projectAgentDisplay<T>(input: T): T {
  let nodes = 8192, remaining = 32 * 1024 * 1024, clipped = 0
  const copy = (value: unknown, content: boolean, depth: number): unknown => {
    if (--nodes < 0 || depth > 16 || remaining <= 0) { clipped++; return undefined }
    if (typeof value === 'string') {
      const max = content ? 24 * 1024 * 1024 : 1024 * 1024
      const size = Buffer.byteLength(value)
      if (size > max || size > remaining) { clipped++; return '[输出过长，显示已省略]' }
      remaining -= size
      return value
    }
    if (value === null || typeof value === 'boolean' || typeof value === 'number' && Number.isFinite(value)) return value
    if (!value || typeof value !== 'object') return undefined
    if (Array.isArray(value)) {
      if (value.length > 4096) clipped++
      const result: unknown[] = []
      for (let index = 0; index < Math.min(value.length, 4096); index++) {
        if (nodes <= 0 || remaining <= 0) { clipped++; break }
        const projected = copy(value[index], content, depth + 1)
        if (projected !== undefined) result.push(projected)
      }
      return result
    }
    const result: Record<string, unknown> = {}
    const keys = Object.keys(value)
    if (keys.length > 4096) clipped++
    for (const key of keys.slice(0, 4096)) {
      if (key === 'structuredContent' || key === '__proto__' || key.length > 512) continue
      const before = clipped
      const projected = copy((value as Record<string, unknown>)[key], content && ['type', 'text', 'thinking', 'data'].includes(key), depth + 1)
      if (projected !== undefined) result[key] = projected
      else if (content && clipped !== before) return undefined // Omit an incomplete content part as a whole.
    }
    return result
  }
  const payload = (value: unknown): unknown => {
    if (!value || typeof value !== 'object' || Array.isArray(value)) return value
    const { structuredContent: _structuredContent, ...result } = value as Record<string, unknown>
    const before = clipped
    for (const key of ['content', 'details']) {
      if (Object.hasOwn(result, key)) {
        const source = result[key]
        result[key] = copy(source, key === 'content', 0)
        if (key === 'content') transferSnapshotThinkingSummary(source, result[key])
      }
    }
    if (clipped !== before) {
      // Compare this SDK message with its own projection, including text after
      // large tool arguments. Empty final fields remain authoritative.
      const text = messageText(value as WireMessage)
      const thinking = messageThinking(value as WireMessage)
      result._pionLiveTruncatedFields = [
        ...(text && text !== messageText(result as WireMessage) ? ['text'] : []),
        ...(thinking && thinking !== messageThinking(result as WireMessage) ? ['thinking'] : []),
        'error', 'diff', 'outputText', 'subagentBatch'
      ]
    }
    return result
  }
  const event = input as Record<string, unknown> | null
  if (!event || typeof event !== 'object' || Array.isArray(event)) return input
  const result = { ...event }
  if (event.type === 'tool_execution_end' && event.result) result.result = payload(event.result)
  if (event.type === 'tool_execution_update' && event.partialResult) result.partialResult = payload(event.partialResult)
  if (event.type === 'message' || event.type === 'message_start' || event.type === 'message_update' || event.type === 'message_end') {
    if (event.message) result.message = payload(event.message)
  }
  if (event.type === 'turn_end' && Array.isArray(event.toolResults)) result.toolResults = event.toolResults.map(payload)
  if (event.type === 'agent_end' && Array.isArray(event.messages)) result.messages = event.messages.map(payload)
  if (event.type === 'entry_appended' && event.entry) result.entry = projectAgentDisplay(event.entry)
  if (event.type === 'message_update' && event.assistantMessageEvent && typeof event.assistantMessageEvent === 'object') {
    const delta = { ...event.assistantMessageEvent as Record<string, unknown> }
    for (const key of ['partial', 'message', 'error']) if (delta[key]) delta[key] = payload(delta[key])
    result.assistantMessageEvent = delta
  }
  return result as T
}

/**
 * Owns the per-session pi agent RPC subprocesses.
 *
 * pi runs headless (`node dist/cli.js --mode rpc`) and speaks JSON lines on
 * stdin/stdout; `RpcClient` handles the framing. A session backend is loaded
 * when its session is selected and remains alive while another session is
 * selected. A global pool retains at most ten backends across all projects and
 * worktrees; the oldest is evicted before loading an eleventh. Only the active
 * backend's events are forwarded.
 */
export interface ComputerUseAgentHostOptions extends Omit<ComputerUseAgentBridgeOptions, 'authorize' | 'assertPolicy' | 'onRevoked'> {
  /** Actual live main-frame/document incarnation, supplied by main/index only. */
  document(): { windowId: number; generation: number; frame: object }
}

export class AgentBridge {
  private computerUseAgent?: ComputerUseAgentBridge
  private computerUseAgentHost?: ComputerUseAgentHostOptions
  private computerUseSessionIdentities?: WeakMap<BackendRecord, { client: RpcClient; runtimeId: string; sessionPath: string; sessionId: string; identity: object }>
  private computerUseWatchAdmissions?: WeakMap<BackendRecord, Map<string, { client: RpcClient; request: ComputerUseAgentRequest; admission: Promise<ComputerUseAgentAdmission>; cleanup?: ComputerUseAgentAdmission; released?: boolean }>>
  private subagentRuntimeSources?: WeakMap<BackendRecord, Set<string>>
  /** Stable captured-child adapter, shared by startup, UI stops and shutdown. */
  private processStopClients?: WeakMap<RpcClient, RpcClient>
  private stoppedBackendReservations?: Map<BackendRecord, { cwd: string; paths: Set<string> }>
  private confirmedStoppedBackends?: WeakSet<BackendRecord>
  private historyStopStatusErrors?: WeakMap<BackendRecord, {
    client: RpcClient; generation: number; cwd: string; path: string; status: AgentStatus
  }>
  private readonly backendPool = new BackendPool()
  private subagentSessionStore?: SubagentSessionStore
  private hiddenSubagentBackends?: Set<string>
  private deletedSubagentParentPaths?: Set<string>
  private subagentVisibilityRevision?: number

  private subagentSessions(): SubagentSessionStore {
    return this.subagentSessionStore ??= new SubagentSessionStore(() => this.pushSubagentSessions())
  }

  private visibleSubagentSessions(): SubagentSessionList {
    const list = this.subagentSessionStore?.list() ?? { revision: 0, sessions: [] }
    // Fences need survive only while their retained records do; no unbounded
    // accumulation across completed/expired branches or deleted parents.
    const backendIds = new Set(list.sessions.map((session) => session.backendId))
    const paths = new Set(list.sessions.map((session) => session.parentSessionPath))
    for (const id of this.hiddenSubagentBackends ?? []) if (!backendIds.has(id)) this.hiddenSubagentBackends?.delete(id)
    for (const path of this.deletedSubagentParentPaths ?? []) if (!paths.has(path)) this.deletedSubagentParentPaths?.delete(path)
    return { ...list, revision: list.revision + (this.subagentVisibilityRevision ?? 0),
      sessions: list.sessions.filter((session) => !this.hiddenSubagentBackends?.has(session.backendId)
        && !(session.parentSessionPath && this.deletedSubagentParentPaths?.has(session.parentSessionPath))) }
  }

  private pushSubagentSessions(): void {
    const win = this.win
    if (!win || win.isDestroyed?.() || win.webContents.isDestroyed?.()) return
    try { win.webContents.send(IPC_EVENTS.SubagentSessions, this.visibleSubagentSessions()) }
    catch (error) { console.warn('[pion] subagent display publication failed:', error) }
  }

  private assertSubagentOwner(ownerId: number): void {
    const win = this.win
    if (!win || win.webContents.id !== ownerId || win.isDestroyed?.() || win.webContents.isDestroyed?.()) {
      throw new Error('只允许所属主窗口读取子会话')
    }
  }

  getSubagentSessions(ownerId: number): SubagentSessionList {
    this.assertSubagentOwner(ownerId)
    return this.visibleSubagentSessions()
  }

  getSubagentSession(id: string, backendId: string, ownerId: number): SubagentSessionSnapshot | null {
    this.assertSubagentOwner(ownerId)
    const valid = (value: unknown): value is string => typeof value === 'string' && value.length > 0
      && value.length <= 256 && !value.includes('\0')
    if (!valid(id) || !valid(backendId)) throw new Error('子会话标识无效')
    // Share the list's expiry and visibility fence before reading details; a
    // retained record must not be readable when its parent branch is hidden.
    if (!this.visibleSubagentSessions().sessions.some((session) => session.id === id && session.backendId === backendId)) return null
    return this.subagentSessionStore?.get(id, backendId) ?? null
  }

  /** Application shutdown only; logical project/session stops retain completed views. */
  disposeSubagentSessions(): void {
    this.subagentSessionStore?.dispose()
    this.subagentSessionStore = undefined
    this.hiddenSubagentBackends?.clear()
    this.deletedSubagentParentPaths?.clear()
  }

  private updateSubagentLifetime(update: (store: SubagentSessionStore) => void): void {
    if (!this.subagentSessionStore) return
    try { update(this.subagentSessionStore) }
    catch (error) { console.warn('[pion] subagent display lifetime publication failed:', error) }
  }

  private markSubagentBackendGone(backend: BackendRecord, exitConfirmed: boolean): void {
    const id = backend.liveState?.backendId
    if (id) this.updateSubagentLifetime(store => store.markBackendGone(id, exitConfirmed))
  }

  private retireRuntimeSources(backend: BackendRecord, confirmed = true): void {
    this.nativeStderrSources?.delete(backend)
    const id = backend.liveState?.backendId
    for (const runtime of this.subagentRuntimeSources?.get(backend) ?? []) {
      if (id) this.updateSubagentLifetime(store => store.markRuntimeGone(id, runtime, confirmed))
    }
    if (!confirmed) return
    // A replacement can reuse both the RpcClient and the session file.
    ;(this.generatedImageRuntimeGenerations ??= new WeakMap()).set(backend, {})
    this.subagentRuntimeSources?.delete(backend)
    this.computerUseWatchAdmissions?.delete(backend)
    this.computerUseSessionIdentities?.delete(backend)
    this.retireToolReceiptScope(backend)
    this.toolReceiptScopes?.delete(backend)
    backend.nativeToolReceipts?.clear()
  }

  private observeSubagentProcessExit(backend: BackendRecord): void {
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
    const usageBackendId = backend.usageBackendId
    if (!id) return
    // Display invalidation is immediate; terminal retention additionally waits
    // for this captured child's stdio and every owned RPC/checkpoint operation.
    const exited = () => {
      this.policyPipes?.get(client)?.retire()
      if (usageBackendId) this.computerUseAgent?.revokeBackend(usageBackendId)
      this.updateSubagentLifetime(store => store.markBackendGone(id, false))
    }
    const closed = () => {
      if ((process.exitCode == null && process.signalCode == null) || !process.stdio!.every(stream => stream.closed)) return
      process.removeListener!('exit', exited)
      const stop = backend.historyStop?.client === client ? backend.historyStop.promise : undefined
      const pipeClose = this.policyPipes?.get(client)?.confirmProcessExit()
      void Promise.allSettled([...this.pendingWriterOperations(backend), ...(stop ? [stop] : []), ...(pipeClose ? [pipeClose] : [])]).then(results => {
        if (results.some(result => result.status === 'rejected' && (result.reason as { closeUnknown?: boolean } | null)?.closeUnknown)) return
        this.updateSubagentLifetime(store => store.markBackendGone(id, true))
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
  private stopping = false
  private stopInFlight?: Promise<void>
  private hostServicesClosing = false
  private hostServicesShutdown?: Promise<void>
  private sessionRemovalPaths?: Set<string>
  private usageLedger?: UsageLedgerCollector
  private capabilitySettings?: CapabilitySettingsStore
  private capabilityScheduleQueued = false
  private capabilityQuarantinedCwds?: Set<string>
  private startupQuarantinedCwds?: Set<string>
  private readonly backendKeysBySessionPath = new Map<string, string>()
  /** Failed paths remain isolated until their captured writer barrier confirms closure. */
  private quarantinedSessionPaths?: Set<string>
  private readonly desiredModes = new Map<string, AgentMode>()
  private readonly nativePreparedKeys = new Set<string>()
  /** Sessions whose latest completed run the user has not opened yet. */
  private readonly unreadSessionPaths = new Map<string, {
    generation: number; cwd: string; sessionId?: string; title?: string
    firstGeneration?: number; completionCount?: number; completionPreview?: { runId: string; text: string }
  }>()
  private unreadGeneration = 0
  /** Sessions whose tool-permission prompts are auto-approved (yolo mode). */
  private readonly yoloSessions = new Set<string>()
  private readonly sessionManagers = new Map<string, SessionManager>()
  private sessionListCache?: SessionListCache
  private sessionTokenCache?: SessionTokenCache
  private sessionDiscovery?: SessionDiscovery
  private sessionListRevision = 0
  private sessionListWindowEpoch = {}
  private readonly sessionManagerSignatures = new Map<string, string>()
  private readonly sessionCompletedListeners = new Set<SessionCompletedListener>()
  private readonly toolPermissionRequestedListeners = new Set<ToolPermissionRequestedListener>()
  private readonly runCompletedListeners = new Set<RunCompletedListener>()
  private projectTrustStore?: ProjectTrustStore
  private sdkRoot?: AgentSdkPaths
  private readonly toolPermissionStore = new ToolPermissionStore(() => this.hostUserData())
  private questionSettings?: QuestionSettingsStore
  private policyEpoch = {}
  private readonly policyPipes = new WeakMap<RpcClient, ReturnType<typeof attachPolicyOwnerPipe>>()
  private readonly policySessionGrants = new WeakMap<RpcClient, { epoch: object; combinations: Set<string> }>()
  private readonly policyPendingScopes = new Map<string, () => void>()
  private readonly pendingRequests: PendingRequestStore
  private readonly providerAuthUi: ProviderAuthUi
  private providerMutationInFlight = false
  private providerReloading = false
  private providerAuthOperation: ProviderAuthOperation | null = null
  private nativeAuthObserver?: () => void
  private generatedImageRuntimeGenerations?: WeakMap<BackendRecord, object>
  private readonly generatedImageBranchReads = new WeakMap<BackendRecord, Set<Promise<unknown>>>()
  private nativeGeneratedImageObserver?: (receipt: object, target: GeneratedImageScope) => Promise<void>
  private readonly nativeGeneratedImageSources = new WeakMap<object, {
    scope: GeneratedImageScope; bytes: Uint8Array; details: NativeGeneratedImageTransfer['details']; claim(owner: () => void): void
    source: Pick<ReturnType<typeof generatedImageBridgeReceipt>, 'toolCallId' | 'assertCurrent' | 'verifyBinding'>
  }>()
  private nativeProviderCatalogue: ModelProviderInfo[] | null = null
  private newSessionInFlight: Promise<void> | null = null
  private sessionSelectionGeneration = 0
  /** Event generations are backend-local: RPC responses have no run/event correlation ID. */
  private dispatchLifecycles?: WeakMap<BackendRecord, { generation: number; token?: symbol }>
  private steeringMarkers?: WeakMap<BackendRecord, Array<{ token: symbol; message: string }>>
  /** Ephemeral admission receipts; persisted raw run errors never restore queue notices. */
  private queueAdmissionErrors?: WeakMap<BackendRecord, Map<string, { client: RpcClient; cwd: string; sessionPath?: string }>>
  private backendEventSources?: WeakMap<BackendRecord, { client: RpcClient; cwd: string }>
  private questionWaitStages?: WeakMap<BackendRecord, QuestionWaitMetadata & { scope: PendingBackendScope }>
  /** UI deadlines stop waiting, not the underlying RPC; retain its slot until settlement. */
  private sessionInfoQueries?: WeakMap<BackendRecord, BackendSessionInfoQuery>
  private sessionInfoSnapshots?: WeakMap<BackendRecord, BackendSessionInfoSnapshot & {
    identityRuntimeId?: string
    identitySelectionGeneration: number
  }>
  private notificationTurns?: WeakMap<BackendRecord, SessionNotificationTurn>
  private notificationNameEpochs?: WeakMap<BackendRecord, { pending: boolean }>
  private toolReceiptArchive?: ToolReceiptArchive
  private toolReceiptScopes?: WeakMap<BackendRecord, { id: string; client: RpcClient; retired: boolean }>
  private toolReceiptArchiveErrorReported = false

  configureToolReceiptArchive(archive: ToolReceiptArchive): void {
    if (this.toolReceiptArchive) throw new Error('工具回执回收已配置')
    this.toolReceiptArchive = archive
  }

  private prepareToolReceipt(backend: BackendRecord, toolCallId: string): boolean {
    const archive = this.toolReceiptArchive
    if (!archive) return true // Legacy/test hosts retain the original conservative capacity gate.
    try {
      this.toolReceiptScopes ??= new WeakMap()
      let scope = this.toolReceiptScopes.get(backend)
      if (!scope) {
        scope = { id: randomUUID(), client: backend.client, retired: false }
        this.toolReceiptScopes.set(backend, scope)
      }
      if (scope.retired || scope.client !== backend.client || archive.has(scope.id, toolCallId)) return false
      const receipts = backend.nativeToolReceipts!
      // Batch only under pressure: avoid an archive batch for every tool end.
      if (receipts.size >= 384) reclaimCompletedToolReceipts(receipts, scope.id, archive)
      if (receipts.size < 512) return true
      // A rejected start must remain rejected if capacity is freed in a later run.
      archive.remember(scope.id, [toolCallId])
      return false
    } catch {
      this.reportToolReceiptArchiveError()
      return false // Failed replay lookup/publication never grants a fresh source.
    }
  }

  private retireToolReceiptScope(backend: BackendRecord): void {
    const scope = this.toolReceiptScopes?.get(backend)
    if (!scope || scope.retired) return
    scope.retired = true
    try { this.toolReceiptArchive?.forget(scope.id) } catch { this.reportToolReceiptArchiveError() }
  }

  private reportToolReceiptArchiveError(): void {
    if (this.toolReceiptArchiveErrorReported) return
    this.toolReceiptArchiveErrorReported = true
    console.error('[pion] 已完成工具回执索引不可用，已保留原回执并拒绝新的来源准入。')
  }

  private dispatchLifecycle(backend: BackendRecord): { generation: number; token?: symbol } {
    this.dispatchLifecycles ??= new WeakMap()
    let lifecycle = this.dispatchLifecycles.get(backend)
    if (!lifecycle) {
      lifecycle = { generation: 0 }
      this.dispatchLifecycles.set(backend, lifecycle)
    }
    return lifecycle
  }

  private backendStillOwned(backend: BackendRecord): boolean {
    return !this.stopping && !backend.historyMutation && !backend.historyStopFailed
      && this.backendPool.get(backend.key) === backend
  }

  private capturePendingScope(backend: BackendRecord): PendingBackendScope {
    const lifecycle = this.dispatchLifecycle(backend)
    return { backend, client: backend.client, runId: backend.activeRunId,
      token: lifecycle.token, generation: lifecycle.generation }
  }

  private pendingScopeOwned(scope: PendingBackendScope | undefined, backend: BackendRecord): boolean {
    if (!scope) return false
    const lifecycle = this.dispatchLifecycle(backend)
    return scope.backend === backend && this.backendStillOwned(backend)
      && backend.client === scope.client && backend.activeRunId === scope.runId
      && lifecycle.token === scope.token && lifecycle.generation === scope.generation
  }

  /** Preserve failed-turn classification without imposing a lasting queue policy. */
  private interruptOwnedTurn(backend: BackendRecord, runId: string | null | undefined = backend.activeRunId): void {
    if (!this.backendStillOwned(backend) || !backend.activeRunId
      || (runId && backend.activeRunId !== runId)) return
    backend.turnInterrupted = true
    backend.queueAutoReady = false
  }

  private reserveDispatch(backend: BackendRecord): { owns: () => boolean; ownsReservation: () => boolean } {
    const lifecycle = this.dispatchLifecycle(backend)
    const generation = lifecycle.generation
    const client = backend.client
    // Queuing/steering while a prompt is reserved must not steal that prompt's
    // event-free recovery lease. Competing idle state reads still invalidate it.
    const token = backend.busy && lifecycle.token ? lifecycle.token : Symbol('dispatch lease')
    lifecycle.token = token
    const ownsReservation = (): boolean => this.backendStillOwned(backend)
      && backend.client === client && lifecycle.token === token
    return { ownsReservation, owns: () => ownsReservation() && lifecycle.generation === generation }
  }

  private recoverPromptFailure(
    backend: BackendRecord, lease: { owns: () => boolean }, run: RunOperation | null | undefined, error: unknown
  ): void {
    if (!lease.owns() || (run && (backend.activeRunId !== run.id
      || this.runStore.get(run.id)?.state !== 'dispatching'))) return
    this.interruptOwnedTurn(backend, run?.id)
    backend.queueAutoReady = false
    const attempted = run && this.runStore.get(run.id)?.dispatchedAt !== undefined
    // An RPC rejection is not proof that the child stopped or never accepted
    // the input. Keep its reservation until the real lifecycle closes it.
    if (!attempted) {
      backend.activeRunId = undefined
      backend.busy = false
    }
    if (run) this.runStore.update(run.id, (current) => {
      if (current.state !== 'dispatching') return
      current.state = attempted ? 'interrupted' : 'failed'
      if (attempted) current.interruptedAt = Date.now()
      else current.settledAt = Date.now()
      current.error = error instanceof Error ? error.message : String(error)
    })
  }

  private assertDispatchLease(lease: { owns: () => boolean }): void {
    if (!lease.owns()) throw new Error('Agent 运行状态已改变，请重试')
  }

  /** Acceptance is not completion. Only an event-free handled dispatch owns the busy reservation. */
  private async dispatchPrompt(
    backend: BackendRecord, runId: string, message: string, images?: ImageContent[],
    lease = this.reserveDispatch(backend), onInvoke?: () => void, beforeInvoke?: () => void,
    onAccepted?: () => void
  ): Promise<void> {
    this.assertDispatchLease(lease)
    if (capabilityNeedsApplication(backend)) throw new Error('能力开关尚未应用，输入保持未发送')
    if (backend.promptDispatch || backend.controlDispatchPromises?.size) throw new Error('上一条输入的派发仍在收尾，请稍后再试')
    beforeInvoke?.()
    const lifecycle = this.dispatchLifecycle(backend)
    const generation = lifecycle.generation
    const token = lifecycle.token
    const client = backend.client
    // Never let agent_start adopt an unrelated, still-local queued message.
    backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== runId)
    backend.activeRunId = runId
    backend.turnInterrupted = false
    backend.queueAutoReady = false
    // Rejections are recovered only by the caller's original lease; an event
    // or replacement may already own the backend by the time this rejects.
    type Disposition = Awaited<ReturnType<BackendRecord['client']['prompt']>>
    let accept!: (value: Disposition) => void
    let reject!: (error: unknown) => void
    const pending = new Promise<Disposition>((resolve, fail) => { accept = resolve; reject = fail })
    const slot: NonNullable<BackendRecord['promptDispatch']> = { promise: pending, runId }
    backend.promptDispatch = slot
    try {
      // Register before invoking RPC: synchronous lifecycle events must see it.
      this.runStore.update(runId, (run) => { run.dispatchedAt ??= Date.now() })
      onInvoke?.()
      if (backend.capability) backend.capability.runPending = true
      try { void client.prompt(message, images).then(accept, reject) } catch (error) { reject(error) }
      const disposition = await pending
      onAccepted?.()
      if (!this.backendStillOwned(backend) || backend.client !== client) return
      this.runStore.update(runId, (run) => {
        run.dispatchedAt ??= Date.now()
        if (disposition === 'handled' && (run.state === 'dispatching' || run.state === 'running')) {
          run.state = 'discarded'
          run.settledAt = Date.now()
          run.stopReason = 'input-handled'
        }
      })
      if (disposition !== 'handled') return
      // Independent extension work cannot prove this handled input completed.
      if (backend.queueSettledRunId === runId) {
        // Keep the real settle identity for receipt cleanup, without authorizing FIFO dispatch.
        backend.queueAutoReady = false
      }
      if (backend.activeRunId !== runId) return
      backend.activeRunId = undefined
      if (lifecycle.token !== token || lifecycle.generation !== generation) return
      if (backend.capability) backend.capability.runPending = false
      backend.queueAutoReady = false
      lifecycle.token = undefined
      backend.busy = Boolean(backend.controlDispatchPromises?.size || backend.steeringDispatchPromises?.size
        || backend.runCompletionPromise || backend.checkpointCreatePromise || backend.checkpointRefreshPromise)
      backend.localQueueDispatching = false
      this.pushQueueSnapshot(backend)
      this.pushRunningSessionPaths()
      this.dispatchNextLocalFollowUp(backend)
    } catch (error) {
      if (this.backendStillOwned(backend) && backend.client === client && backend.promptDispatch === slot
        && (backend.activeRunId === runId || backend.queueSettledRunId === runId)) {
        this.interruptOwnedTurn(backend, runId)
      }
      throw error
    } finally {
      if (this.backendStillOwned(backend) && backend.client === client && backend.promptDispatch === slot) {
        backend.promptDispatch = undefined
        const settledHere = slot.settledGeneration !== undefined
          && slot.settledGeneration === this.dispatchLifecycle(backend).generation
          && this.dispatchLifecycle(backend).token === token
        if (settledHere && !backend.activeRunId && !backend.compacting
          && !backend.controlDispatchPromises?.size && !backend.steeringDispatchPromises?.size
          && !backend.runCompletionPromise && !backend.checkpointCreatePromise
          && !backend.checkpointRefreshPromise) backend.busy = false
        if (settledHere) this.dispatchNextLocalFollowUp(backend)
        this.scheduleCapabilityApplications()
        this.pushRunningSessionPaths()
      }
    }
  }

  private async dispatchSteering(
    backend: BackendRecord, message: string, images: ImageContent[], marker: symbol, runId?: string,
    onAccepted?: () => void, onInvoked?: () => void
  ): Promise<void> {
    if (backend.capability?.applyPromise || backend.capability?.quarantined) throw new Error('能力开关应用中或收尾未知，未插入消息')
    const client = backend.client
    type Disposition = Awaited<ReturnType<BackendRecord['client']['steer']>>
    let accept!: (value: Disposition) => void
    let reject!: (error: unknown) => void
    const receipt = new Promise<Disposition>((resolve, fail) => { accept = resolve; reject = fail })
    backend.steeringDispatchPromises ??= new Set()
    backend.steeringDispatchPromises.add(receipt)
    try {
      // Register before invoking RPC, including synchronously emitted settlement.
      onInvoked?.()
      try { void client.steer(message, images).then(accept, reject) } catch (error) { reject(error) }
      const disposition = await receipt
      onAccepted?.()
      if (disposition !== 'handled' || !this.backendStillOwned(backend) || backend.client !== client) return
      if (runId) {
        backend.companionRunIds = backend.companionRunIds?.filter((id) => id !== runId)
        this.runStore.update(runId, (run) => {
          if (run.state !== 'running' && run.state !== 'dispatching') return
          run.state = 'discarded'
          run.settledAt = Date.now()
          run.stopReason = 'input-handled'
        })
      }
      this.unmarkDirectSteering(backend, message, marker)
    } finally {
      backend.steeringDispatchPromises.delete(receipt)
      this.scheduleCapabilityApplications()
    }
  }
  private branchDeletionInFlight = false
  private nativeGitMutationScope = new AsyncLocalStorage<object>()
  private nativeGitMutationLease?: object
  private nativeGitReservedBackends = new WeakMap<object, ReadonlySet<BackendRecord>>()

  /** Holds the actual helper Promise, including unknown-close quarantine. */
  async withNativeGitMutation<T>(cwd: string, operation: () => Promise<T>): Promise<T> {
    this.assertNativeGitMutationReady(cwd)
    if (this.nativeGitMutationLease && this.nativeGitMutationScope.getStore() === this.nativeGitMutationLease) return operation()
    const lease = {}
    this.nativeGitMutationLease = lease
    let policyLease: Awaited<ReturnType<ToolPermissionStore['beginExecution']>> | undefined
    try {
      policyLease = await this.toolPermissionStore.beginExecution(cwd, ['write', 'shell', 'external'], () => {
        if (this.nativeGitMutationLease !== lease || this.stopping || this.hostServicesClosing
          || this.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Native Git mutation owner retired')
      })
      return await this.nativeGitMutationScope.run(lease, operation)
    } finally {
      policyLease?.release()
      this.nativeGitReservedBackends.delete(lease)
      if (this.nativeGitMutationLease === lease) this.nativeGitMutationLease = undefined
    }
  }
  private unconfirmedStoppedWorktreeCwds = new Set<string>()
  private messageRevertInFlight = false
  private sessionMigrationInFlight = false
  private sessionOperationsInFlight = 0
  /** Held across every actual export RPC/FS await. Unknown scratch writers
   * isolate further exports, not unrelated session operations or SDK events. */
  private sessionCommandExportInFlight = false
  private sessionCommandFilesUnknown = false
  private sessionCommandReads?: Set<'info' | 'copy' | 'changelog'>
  private historyRevision = 0
  private activeKey: string | null = null
  private activeCwd: string | undefined
  private activeSessionPath: string | undefined
  private win: AgentHostWindow | null = null
  private status: AgentStatus = { phase: 'stopped' }
  private readonly pendingTelemetryPushes = new Map<string, RunOperation>()
  private telemetryPushTimer: ReturnType<typeof setTimeout> | null = null

  constructor(
    private readonly runStore: RunStore,
    private readonly sessionModelPreferences?: SessionModelPreferenceStore,
    private providerConfigStore?: ProviderConfigStore,
    private providerAuthService?: ProviderAuthService,
    private readonly providerVisibility?: ProviderVisibilityStore,
    private readonly host?: AgentHostServices,
    private readonly runtimeFactory?: AgentRuntimeFactory
  ) {
    this.toolPermissionStore.onChanged(() => { this.policyEpoch = {} })
    this.pendingRequests = new PendingRequestStore({
      pushToolPermissionRequests: () => this.pushToolPermissionRequests(),
      pushExtensionUiRequests: () => this.pushExtensionUiRequests()
    })
    this.providerAuthUi = new ProviderAuthUi({
      pendingRequests: this.pendingRequests,
      getCwd: () => this.activeCwd ?? this.status.cwd,
      getOperation: () => this.providerAuthOperation,
      pushState: () => this.pushModelProviderAuthState(),
      openExternal: (url) => this.requireHost().openExternal(url),
      autoOpenExternal: !this.host?.nativeProviderAuth,
      sourceObserver: () => this.nativeAuthObserver?.()
    })
    this.runStore.onChanged((run) => { this.computerUseAgent?.recheck(); this.scheduleRunTelemetry(run) })
  }

  configureQuestionSettings(store: QuestionSettingsStore): void {
    if (this.hostServicesClosing) throw new Error('Agent 宿主正在关闭')
    this.questionSettings = store
  }

  /** Private Node composition DI; install before starting any native backend.
   * Observer must await Store.retain and project metadata only. No renderer port. */
  configureNativeGeneratedImageObserver(observer: (receipt: object, target: GeneratedImageScope) => Promise<void>): void {
    if (this.host?.nativeScopedEvents !== true || this.hostServicesClosing || this.nativeGeneratedImageObserver) throw new Error('Native generated image observer unavailable')
    this.nativeGeneratedImageObserver = observer
  }

  /** Trusted composition only: authority comes from the captured pipe and owner.
   * #102 FD3 handoff: the pipe supplies its admitted transfer ID as the byte
   * consumer's second argument, then dispatches the validated post-append
   * proof through generatedImageBind on the same connection. */
  attachOwnedPolicyPipe(stream: Duplex, options: Omit<Parameters<typeof attachPolicyOwnerPipe>[1], 'store' | 'questions'>): ReturnType<typeof attachPolicyOwnerPipe> {
    const imagePorts = { generatedImageConsumer: options.generatedImageConsumer, generatedImageBind: options.generatedImageBind }
    return attachPolicyOwnerPipe(stream, {
      cwd: options.cwd, store: this.toolPermissionStore,
      assertCurrent: () => {
        if (this.hostServicesClosing || this.stopping) throw new Error('Agent 宿主已退休')
        options.assertCurrent()
      },
      questions: () => {
        if (!this.questionSettings) throw new Error('AI 提问设置服务尚未接线')
        return this.questionSettings.get()
      },
      authorize: options.authorize,
      ...(this.host?.nativeScopedEvents === true && this.nativeGeneratedImageObserver ? imagePorts : {}),
      onRetire: options.onRetire
    })
  }

  private requireHost(): AgentHostServices {
    if (!this.host) throw new Error('Agent 宿主服务尚未接线')
    return this.host
  }

  private sdkPaths(): AgentSdkPaths {
    return this.sdkRoot ??= describeAgentSdkPaths(this.requireHost().sdkAgentDirPath())
  }

  private trustStore(): ProjectTrustStore {
    return this.projectTrustStore ??= new ProjectTrustStore(this.sdkPaths().agentDir)
  }

  private authService(): ProviderAuthService {
    if (this.hostServicesClosing) throw new Error('Agent 宿主正在关闭')
    return this.providerAuthService ??= ProviderAuthService.forAgentDir(this.sdkPaths().agentDir)
  }

  private configStore(): ProviderConfigStore {
    if (this.hostServicesClosing) throw new Error('Agent 宿主正在关闭')
    return this.providerConfigStore ??= new ProviderConfigStore(this.sdkPaths().agentDir)
  }

  private hostUserData(): string {
    const path = this.requireHost().userDataPath()
    if (typeof path !== 'string' || !isAbsolute(path) || path.includes('\0')) throw new Error('Agent 宿主配置目录无效')
    return path
  }

  private getActiveBackend(): BackendRecord | null {
    return this.activeKey ? this.backendPool.get(this.activeKey) ?? null : null
  }

  configureUsageLedger(ledger: UsageLedgerCollector): void {
    this.usageLedger = ledger
  }

  configureCapabilitySettings(store: CapabilitySettingsStore): void {
    if (this.capabilitySettings) throw new Error('能力开关设置已配置')
    this.capabilitySettings = store
    store.onChanged(preferences => {
      for (const backend of this.backendPool.values()) {
        const state = backend.capability ??= newBackendCapabilityState(preferences.revision)
        state.requestedRevision = preferences.revision
        if (!state.applyPromise && !state.quarantined) state.state = 'pending'
      }
      this.scheduleCapabilityApplications()
    })
  }

  /** Host composition hook after an explicit successful package mutation.
   * Registers existing runtimes only; the normal capability gate owns reloads. */
  notifyPluginResourcesChanged(): void {
    if (this.stopping) return
    const preferences = this.capabilitySettings?.getSnapshot()
    if (!preferences) return
    for (const backend of this.backendPool.values()) {
      if (backend.phase !== 'running' && backend.phase !== 'starting') continue
      const state = backend.capability ??= newBackendCapabilityState(preferences.revision)
      markCapabilityResourcesChanged(state)
    }
    this.scheduleCapabilityApplications()
  }

  /** Metadata only. Captures the actual selected cwd and live window, never starts an Agent. */
  private captureCapabilitySettings(cwd: string | undefined, assertCurrent: () => void) {
    if (cwd !== undefined && (typeof cwd !== 'string' || !cwd || cwd.length > 16_000
      || !isAbsolute(cwd) || resolve(cwd) !== cwd || /[\u0000-\u001f\u007f]/.test(cwd))) throw new Error('能力设置项目目录无效')
    const store = this.capabilitySettings
    if (!store) throw new Error('能力开关设置尚未配置')
    const win = this.win
    const frame = win?.webContents.mainFrame
    const selectedCwd = this.activeCwd
    const generation = this.sessionSelectionGeneration
    const key = this.activeKey
    const sessionPath = this.activeSessionPath
    const trust = cwd === undefined ? undefined : this.getProjectTrust(cwd)
    const trustKey = JSON.stringify(trust)
    const assertOwned = () => {
      assertCurrent()
      if (!win || this.win !== win || win.isDestroyed?.() || win.webContents.isDestroyed?.()
        || win.webContents.mainFrame !== frame || frame?.detached || this.capabilitySettings !== store
        || (cwd !== undefined && (cwd !== this.activeCwd || this.activeCwd !== selectedCwd
          || generation !== this.sessionSelectionGeneration || key !== this.activeKey || sessionPath !== this.activeSessionPath
          || JSON.stringify(this.getProjectTrust(cwd)) !== trustKey))) throw new Error('能力设置所属窗口、项目或信任状态已改变')
    }
    assertOwned()
    return { store, assertOwned, trusted: trust?.decision === 'trusted' }
  }

  private async readCapabilityCommands(backend: BackendRecord, revision?: number, replacement = false): Promise<CapabilityCommands> {
    const state = backend.capability
    if (!state) return backend.client.getCommands()
    const client = backend.client
    if (state.noticeClient && state.noticeClient !== client) {
      state.notice = undefined
      state.commands = undefined
      this.quarantineCapabilityBackend(backend)
      throw new Error('能力回执所属客户端已改变')
    }
    // A polling settings page must not inspect a partially replaced runtime.
    if (state.applyPromise && revision === undefined) return state.commands ?? []
    const trust = JSON.stringify(this.getProjectTrust(backend.cwd))
    if (state.noticeTrust !== undefined && state.noticeTrust !== trust) throw new Error('能力回执所属项目信任已改变')
    if (state.commandsPromise) return state.commandsPromise
    const cwd = backend.cwd
    const sessionPath = backend.sessionPath
    const generation = this.dispatchLifecycle(backend).generation
    const epoch = state.epoch
    const runtimeId = state.notice?.runtimeId
    const pending = (async () => {
      const commands = await client.getCommands()
      if (!this.backendStillOwned(backend) || backend.client !== client || backend.capability !== state
        || backend.cwd !== cwd || backend.sessionPath !== sessionPath || state.epoch !== epoch
        || JSON.stringify(this.getProjectTrust(cwd)) !== trust
        || this.dispatchLifecycle(backend).generation !== generation) throw new Error('能力运行时所属会话已改变')
      let notice: ReturnType<typeof readCapabilityRuntimeNotice>
      try {
        notice = readCapabilityRuntimeNotice(commands, { cwd, sessionPath, revision: replacement ? undefined : revision ?? state.appliedRevision,
          runtimeId, retiredRuntimeIds: state.retiredRuntimeIds })
      } catch {
        this.quarantineCapabilityBackend(backend)
        throw new Error('能力运行时回执来源或身份未确认')
      }
      const desired = this.capabilitySettings?.getSnapshot()
      if (!desired || notice.revision > desired.revision || (replacement && revision !== undefined && notice.revision < revision)) throw new Error('能力运行时修订尚未确认')
      state.notice = notice
      backend.capabilityNoticeEpoch = epoch
      state.noticeClient = client
      state.noticeTrust = trust
      rememberCapabilityRuntimeItems(state, client, notice, trust)
      // Only these three command receipts are needed across a replacement.
      // Never cache arbitrary extension descriptions or private source metadata.
      const receipts = commands.filter(command => [CAPABILITY_RUNTIME_COMMAND, 'plan', 'pion-subagents'].includes(command.name))
      if (receipts.length > 8) throw new Error('原生命令来源存在冲突')
      state.commands = receipts.map(command => ({ name: command.name, source: command.source,
        description: command.name === CAPABILITY_RUNTIME_COMMAND ? command.description : command.description?.slice(0, 1024),
        sourceInfo: { path: command.sourceInfo.path.slice(0, 16_000), source: command.sourceInfo.source.slice(0, 128),
          scope: command.sourceInfo.scope, origin: command.sourceInfo.origin } }))
      return commands
    })()
    state.commandsPromise = pending
    try { return await pending }
    finally { if (state.commandsPromise === pending) state.commandsPromise = undefined }
  }

  async getCapabilitySettings(cwd?: string, assertCurrent: () => void = () => undefined): Promise<CapabilitySettingsSnapshot> {
    const scope = this.captureCapabilitySettings(cwd, assertCurrent)
    const preferences = await scope.store.get()
    scope.assertOwned()
    const backend = cwd === undefined ? undefined : this.getActiveBackend() ?? undefined
    const backendClient = backend?.client
    const backendPath = backend?.sessionPath
    const backendCapability = backend?.capability
    const capabilityEpoch = backendCapability?.epoch
    const resourceGeneration = backendCapability?.resourceGeneration
    const assertRuntime = () => {
      if (backend && (this.getActiveBackend() !== backend || backend.client !== backendClient || backend.sessionPath !== backendPath
        || backend.capability !== backendCapability || backend.capability?.epoch !== capabilityEpoch
        || backend.capability?.resourceGeneration !== resourceGeneration)) throw new Error('能力设置所属运行时已改变')
    }
    let runtimeNotice = backend?.capability?.noticeClient === backendClient ? backend?.capability?.notice : undefined
    let unavailable = false
    if (backend && backend.cwd === cwd && backend.phase === 'running' && !backend.historyMutation && !backend.historyStopFailed) {
      try {
        await this.readCapabilityCommands(backend)
        runtimeNotice = backend.capability?.noticeClient === backendClient ? backend.capability?.notice : undefined
      } catch { unavailable = true; runtimeNotice = undefined }
      scope.assertOwned()
      assertRuntime()
    }
    const trust = cwd === undefined ? undefined : JSON.stringify(this.getProjectTrust(cwd))
    if (runtimeNotice?.cwd !== cwd || runtimeNotice?.sessionPath !== backend?.sessionPath
      || backend?.capability?.noticeTrust !== trust) runtimeNotice = undefined
    const catalogue = backend?.capability?.catalogue
    const runtimeItems = catalogue && catalogue.client === backendClient && catalogue.cwd === cwd && catalogue.trust === trust
      ? catalogue.items.map(item => unavailable || !runtimeNotice || backend?.capability?.applyPromise || backend?.capability?.quarantined
        ? { ...item, available: false, unavailableReason: '所属运行时当前来源未确认。' } : item)
      : runtimeNotice?.items
    let resources = await readCapabilityResources({ cwd, projectTrusted: scope.trusted, preferences, runtimeItems })
    scope.assertOwned()
    assertRuntime()
    if (catalogue && runtimeItems && catalogue.client === backendClient && catalogue.cwd === cwd && catalogue.trust === trust) {
      if (catalogue.sourceRevision && catalogue.sourceRevision !== resources.catalogueRevision) {
        // Saved preferences are excluded from this source revision. A real
        // package/config/source change retires missing historical slots.
        resources = await readCapabilityResources({ cwd, projectTrusted: scope.trusted, preferences, runtimeItems: runtimeNotice?.items })
        scope.assertOwned()
        assertRuntime()
        if (backend?.capability?.catalogue === catalogue) catalogue.items = runtimeNotice?.items.map(item => ({ ...item })) ?? []
      }
      if (backend?.capability?.catalogue === catalogue) catalogue.sourceRevision = resources.catalogueRevision
    }
    // Never spread resources: extension/skill/prompt/theme paths are private.
    return { ...(cwd !== undefined ? { cwd } : {}), revision: preferences.revision,
      catalogueRevision: resources.catalogueRevision, items: resources.items.map(item => ({
        id: item.id, kind: item.kind, name: item.name, label: item.label, description: item.description,
        origin: item.origin, enabled: item.enabled, available: item.available,
        ...(item.unavailableReason ? { unavailableReason: item.unavailableReason } : {})
      })), notices: [...new Set([...resources.notices, ...(runtimeNotice?.notices ?? []),
        ...[...this.backendPool.values()].flatMap(backend => backend.capability?.error ? [backend.capability.error] : []),
        ...(unavailable || (backend && !runtimeNotice) ? ['所属运行时能力回执暂不可用；动态目录保持未知，未重载或连接。'] : [])])],
      application: capabilityApplication([...this.backendPool.values()], preferences.revision) }
  }

  async updateCapabilitySettings(request: CapabilitySettingsUpdate, assertCurrent: () => void = () => undefined): Promise<CapabilitySettingsSnapshot> {
    if (!request || typeof request !== 'object' || Array.isArray(request)
      || Object.keys(request).some(key => !['cwd', 'expectedRevision', 'catalogueRevision', 'change'].includes(key))
      || !Number.isSafeInteger(request.expectedRevision) || request.expectedRevision < 0
      || typeof request.catalogueRevision !== 'string' || !/^[a-f0-9]{64}$/.test(request.catalogueRevision)) throw new Error('能力开关请求无效')
    const cwd = request.cwd
    const expectedRevision = request.expectedRevision
    const catalogueRevision = request.catalogueRevision
    const change = structuredClone(request.change)
    const scope = this.captureCapabilitySettings(cwd, assertCurrent)
    const current = await this.getCapabilitySettings(cwd, scope.assertOwned)
    scope.assertOwned()
    if (current.catalogueRevision !== catalogueRevision || current.revision !== expectedRevision) throw new Error('能力目录或设置已变更，请刷新后重试')
    const saved = await scope.store.update(expectedRevision, change, current.items, scope.assertOwned)
    scope.assertOwned()
    // Return the committed desired value immediately, not a read that waits on
    // its own runtime replacement (or races an empty session's allocated path).
    return { ...current, revision: saved.revision,
      items: current.items.map(item => ({ ...item, enabled: capabilityEnabled(saved, item.id, item.kind, item.enabled) })),
      application: capabilityApplication([...this.backendPool.values()], saved.revision) }
  }

  private quarantineCapabilityBackend(backend: BackendRecord): void {
    if (backend.capability) { backend.capability.state = 'failed'; backend.capability.quarantined = true }
    this.capabilityQuarantinedCwds ??= new Set()
    this.capabilityQuarantinedCwds.add(backend.cwd)
    if (backend.sessionPath) {
      this.quarantinedSessionPaths ??= new Set()
      this.quarantinedSessionPaths.add(resolve(backend.sessionPath))
    }
  }

  private setCapabilityPreferenceError(backend: BackendRecord, error?: string): void {
    const state = backend.capability
    if (!state) return
    const previous = state.error
    state.error = error
    if (this.getActiveBackend() === backend && this.activeSessionPath === backend.sessionPath
      && (error || (previous && this.status.error === previous))) this.setStatus({ error })
  }

  private retryKnownCapabilityApplication(backend: BackendRecord): void {
    const state = backend.capability
    if (state?.state === 'failed' && !state.quarantined) {
      state.attemptedRevision = undefined
      state.state = 'pending'
    }
    this.scheduleCapabilityApplications()
  }

  /** Native mutation RPCs have no run receipt. A timeout cannot make a later
   * factory safe; retain their actual Promise and isolate unknown failures. */
  private async capabilityControl<T>(backend: BackendRecord, operation: () => Promise<T>, negative?: CapabilityRpcRejection, signal?: AbortSignal, beforeInvoke?: (ownControl?: Promise<T>) => void): Promise<T> {
    signal?.throwIfAborted()
    if (!backend.capability) { beforeInvoke?.(); return operation() }
    if (backend.capability.quarantined || backend.capability.applyPromise) throw new Error('能力运行时正在应用或收尾未知')
    const client = backend.client
    if (negative?.command !== 'set_thinking_level') observeCapabilityRpcRejections(client)
    let expected = negative
    let invoked = false
    const invoke = () => { invoked = true; return operation() }
    const pending: Promise<T> = Promise.resolve().then(() => {
      if (!this.backendStillOwned(backend) || backend.client !== client) throw new Error('原生命令所属后端已改变')
      signal?.throwIfAborted()
      beforeInvoke?.(pending)
      if (negative?.command === 'set_thinking_level') {
        return observeCapabilityRpcRejections(client, requestId => {
          expected = { command: 'set_thinking_level', requestId }
          return invoke()
        })
      }
      return invoke()
    })
    const controls = backend.controlDispatchPromises ??= new Set()
    controls.add(pending)
    try { return await pending }
    catch (error) {
      if (invoked && !knownCapabilityRpcRejection(client, error, expected)) this.quarantineCapabilityBackend(backend)
      throw error
    } finally {
      controls.delete(pending)
      this.scheduleCapabilityApplications()
    }
  }

  private capabilityHasPendingInteraction(backend: BackendRecord): boolean {
    return this.pendingRequests.getToolPermissionRequests().some(request => this.pendingRequests.getToolPermission(request.id)?.backendKey === backend.key)
      || this.pendingRequests.getExtensionUiRequests().some(request => this.pendingRequests.getExtensionUi(request.id)?.backendKey === backend.key)
      || [...(this.computerUseWatchAdmissions?.get(backend)?.values() ?? [])].some(watch => !watch.released)
  }

  /** Only explicit saves and reliable lifecycle/operation close hooks call this. Never a getter. */
  private scheduleCapabilityApplications(): void {
    if (!this.capabilitySettings || this.capabilityScheduleQueued || this.stopping) return
    this.capabilityScheduleQueued = true
    queueMicrotask(() => {
      this.capabilityScheduleQueued = false
      if (this.stopping || !this.win || this.win.isDestroyed?.() || this.win.webContents.isDestroyed?.()
        || this.win.webContents.mainFrame?.detached || this.sessionOperationsInFlight || this.newSessionInFlight || this.providerMutationInFlight
        || this.sessionMigrationInFlight || this.branchDeletionInFlight || this.messageRevertInFlight
        || this.sessionCommandExportInFlight || this.backendPool.pendingStartCount
        || [...this.backendPool.values()].some(backend => backend.capability?.applyPromise)) return
      for (const backend of this.backendPool.values()) {
        const state = backend.capability
        if (!state || this.nativePreparedKeys?.has(backend.key) || !capabilityNeedsApplication(backend) || state.quarantined
          || (state.attemptedRevision === state.requestedRevision
            && (state.attemptedResourceGeneration ?? 0) === (state.resourceGeneration ?? 0)) || !this.backendStillOwned(backend)
          || !capabilityBackendIdle(backend) || this.capabilityHasPendingInteraction(backend)) continue
        state.attemptedRevision = state.requestedRevision
        state.attemptedResourceGeneration = state.resourceGeneration ?? 0
        const resourceGeneration = state.attemptedResourceGeneration
        state.state = 'applying'
        state.epoch = {}
        // Reserve synchronously, before the first state/FS/RPC await.
        const operation = Promise.resolve().then(() => this.applyCapabilitySettings(backend, resourceGeneration))
        state.applyPromise = operation
        void operation.catch(() => {
          state.state = 'failed'
        }).finally(() => {
          if (state.applyPromise !== operation) return
          state.applyPromise = undefined
          const verifiedEpoch = backend.capabilityNoticeEpoch === state.epoch && !state.quarantined
          state.epoch = {}
          if (verifiedEpoch) backend.capabilityNoticeEpoch = state.epoch
          if (!this.backendStillOwned(backend)) return
          this.scheduleCapabilityApplications()
          if (!capabilityNeedsApplication(backend)) {
            const idleInput = state.idleInputRunId
            state.idleInputRunId = undefined
            const index = idleInput ? backend.localFollowUps?.findIndex(item => item.runId === idleInput) ?? -1 : -1
            if (index >= 0) {
              void this.promoteLocalFollowUp(backend, index).catch(() => {
                if (!this.backendStillOwned(backend)) return
                this.runStore.update(idleInput!, run => { if (run.state === 'queued') run.error = '能力已应用，但输入尚未发送；请手动重试该排队项。' })
                this.pushQueueSnapshot(backend)
              })
            } else this.dispatchNextLocalFollowUp(backend)
          }
          void this.pushSessionInfo()
        })
        break
      }
    })
  }

  private async applyCapabilitySettings(backend: BackendRecord, resourceGeneration = backend.capability?.resourceGeneration ?? 0): Promise<void> {
    const store = this.capabilitySettings!
    const capability = backend.capability!
    const client = backend.client
    const cwd = backend.cwd
    const originalPath = backend.sessionPath
    let expectedPath = originalPath
    const lifecycle = this.dispatchLifecycle(backend)
    const generation = lifecycle.generation
    const win = this.win
    const frame = win?.webContents.mainFrame
    const trust = JSON.stringify(this.getProjectTrust(cwd))
    const preference = backend.subagentsEnabled ?? DEFAULT_SUBAGENTS_ENABLED
    const modelPreferences = this.sessionModelPreferences
    const mode = this.desiredModes.get(backend.key) ?? backend.modePrimed ?? 'build'
    let invoked = false
    let modelToRemember: { provider: string; modelId: string } | undefined
    const assertOwned = () => {
      if (!this.backendStillOwned(backend) || backend.client !== client || backend.cwd !== cwd
        || backend.sessionPath !== expectedPath || backend.capability !== capability || this.capabilitySettings !== store
        || lifecycle.generation !== generation || (win && (this.win !== win || win.isDestroyed?.()
          || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached))
        || JSON.stringify(this.getProjectTrust(cwd)) !== trust || !capabilityBackendIdle(backend) || this.capabilityHasPendingInteraction(backend)
        || this.sessionMigrationInFlight || this.branchDeletionInFlight || this.messageRevertInFlight
        || this.sessionCommandExportInFlight || this.newSessionInFlight || this.providerMutationInFlight) throw new Error('能力应用所属会话或实际空闲状态已改变')
    }
    try {
      if (capability.commandsPromise) await capability.commandsPromise.catch(() => undefined)
      const preferences = await store.get()
      assertOwned()
      const before = await client.getState()
      assertOwned()
      if (before.isStreaming !== false || before.isCompacting !== false || before.pendingMessageCount !== 0
        || before.sessionFile !== originalPath) throw new Error('SDK 尚未确认能力应用所需的空闲会话身份')
      let persisted = false
      if (originalPath) {
        try {
          const file = await stat(originalPath)
          if (!file.isFile()) throw new Error('会话不是普通文件')
          persisted = true
        } catch (error) { if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error }
        assertOwned()
      }
      if (persisted) {
        // Opening a missing allocated path would silently create a different session.
        const manager = this.openSessionManager(originalPath!)
        if (resolve(manager.getCwd()) !== cwd || manager.getSessionId() !== before.sessionId) throw new Error('持久会话归属已改变')
      } else if (before.messageCount !== 0) throw new Error('未落盘会话包含消息，未替换运行时')
      assertOwned()
      const previousRuntime = capability.notice?.runtimeId
      if (backend.usageBackendId) this.computerUseAgent?.revokeBackend(backend.usageBackendId)
      this.computerUseAgent?.recheck()
      invoked = true
      // Public RPC awaits shutdown and recreates the runtime even for the SAME path.
      // No private command, /reload, prompt, stop or replacement transport is used.
      const result = persisted ? await client.switchSession(originalPath!) : await client.newSession()
      // A cancelled SDK switch/new is a negative receipt: its old runtime is
      // still live. Do not retire its source, cache, id or MCP observation.
      if (result.cancelled) { invoked = false; throw new Error('扩展取消了能力运行时替换') }
      assertOwned()
      capability.retiredRuntimeIds = previousRuntime ? [previousRuntime] : []
      this.retireRuntimeSources(backend)
      if (backend.mcpStatus) backend.mcpStatus.expired = true
      capability.notice = undefined
      capability.noticeTrust = undefined
      capability.commands = undefined
      const after = await client.getState()
      assertOwned()
      if (after.isStreaming !== false || after.isCompacting !== false || after.pendingMessageCount !== 0
        || (persisted && (after.sessionFile !== originalPath || after.sessionId !== before.sessionId))
        || (!persisted && after.messageCount !== 0)) throw new Error('替代运行时会话身份未确认')
      // Keep the original ComputerUse unwatch cleanup identity until the real
      // replacement RPC closes. Never authenticate a new capture source from
      // the capability receipt; future tools still need their own factory proof.
      const computerRuntime = backend.computerUseRuntimeId
      if (computerRuntime) {
        backend.computerUseRetiredRuntimeIds = [computerRuntime]
        backend.computerUseRuntimeId = undefined
        this.computerUseSessionIdentities?.delete(backend)
      }
      if (!persisted && after.sessionFile !== originalPath) {
        if (after.sessionFile && (!isAbsolute(after.sessionFile) || resolve(after.sessionFile) !== after.sessionFile)) throw new Error('替代运行时路径无效')
        if (originalPath && this.backendKeysBySessionPath.get(originalPath) === backend.key) this.backendKeysBySessionPath.delete(originalPath)
        backend.sessionPath = expectedPath = after.sessionFile
        if (expectedPath) {
          this.backendKeysBySessionPath.set(expectedPath, backend.key)
          this.updateRunSession(backend, expectedPath, after.sessionId)
        }
        if (this.activeKey === backend.key && this.activeSessionPath === originalPath) this.activeSessionPath = expectedPath
      }
      // Let an overlapping committed file write publish its main-owned revision
      // before checking the child factory's immutable snapshot receipt.
      await store.get()
      assertOwned()
      const commands = await this.readCapabilityCommands(backend, preferences.revision, true)
      assertOwned()
      // A concurrent committed save may be picked up by the factory. Accept
      // only its verified revision within the desired store's real range.
      const acknowledged = readCapabilityRuntimeNotice(commands, { cwd, sessionPath: expectedPath,
        retiredRuntimeIds: capability.retiredRuntimeIds })
      const appliedRevision = acknowledged.revision
      // Restore exact model/thinking, including unsaved picker choices. Never choose a fallback.
      const modelChanged = before.model?.provider !== after.model?.provider || before.model?.id !== after.model?.id
      if (before.model && modelChanged) {
        await client.setModel(before.model.provider, before.model.id)
        assertOwned()
      } else if (!before.model && after.model) throw new Error('空会话原无模型，替代运行时意外选择了模型')
      if (modelChanged || after.thinkingLevel !== before.thinkingLevel) {
        await client.setThinkingLevel(before.thinkingLevel)
        assertOwned()
      }
      if (before.sessionName !== after.sessionName) {
        if (!before.sessionName) throw new Error('替代运行时意外设置了原本未命名的会话')
        await client.setSessionName(before.sessionName)
        assertOwned()
      }
      if (before.steeringMode !== after.steeringMode) { await client.setSteeringMode(before.steeringMode); assertOwned() }
      if (before.followUpMode !== after.followUpMode) { await client.setFollowUpMode(before.followUpMode); assertOwned() }
      if (before.autoCompactionEnabled !== after.autoCompactionEnabled) { await client.setAutoCompaction(before.autoCompactionEnabled); assertOwned() }
      if (!capability.planCommandPath || !capabilityCommandFrom(commands, 'plan', capability.planCommandPath)) throw new Error('Pion 计划模式命令来源未确认')
      if (await client.prompt(mode === 'plan' ? '/plan start' : '/plan exit') !== 'handled') throw new Error('Pion 模式恢复未被原生命令处理')
      assertOwned()
      backend.modePrimed = mode
      if (!preference && acknowledged.subagentsEnabled) {
        // Named native factory source; an arbitrary same-name plugin is not sufficient.
        if (!capabilityCommandFrom(commands, 'pion-subagents', '<inline:pion-subagents>')) throw new Error('Pion 子代理命令来源未确认')
        if (await client.prompt('/pion-subagents off') !== 'handled') throw new Error('Pion 子代理偏好未恢复')
        assertOwned()
      }
      backend.subagentsEnabled = preference // Effective global off is NOT the user's session preference.
      await this.readCapabilityCommands(backend, appliedRevision)
      assertOwned()
      const final = await client.getState()
      assertOwned()
      if (final.sessionFile !== expectedPath || final.sessionId !== after.sessionId || final.sessionName !== before.sessionName
        || final.isStreaming !== false || final.isCompacting !== false || final.pendingMessageCount !== 0
        || (!persisted && final.messageCount !== 0)
        || final.model?.provider !== before.model?.provider || final.model?.id !== before.model?.id
        || final.thinkingLevel !== before.thinkingLevel) throw new Error('能力应用后的会话、名称或模型未确认')
      if (!persisted && expectedPath && expectedPath !== originalPath && before.model) {
        modelToRemember = { provider: before.model.provider, modelId: before.model.id }
      }
      capability.appliedRevision = appliedRevision
      capability.retiredRuntimeIds = [] // All older read RPCs are fenced by their captured epoch.
      capability.appliedResourceGeneration = resourceGeneration
      capability.state = capability.requestedRevision === appliedRevision
        && (capability.resourceGeneration ?? 0) === resourceGeneration ? 'applied' : 'pending'
    } catch (error) {
      capability.state = 'failed'
      // The public SDK rejects timeouts/transport failures without proving that
      // shutdown, MCP close or the replacement factory has actually finished.
      if (invoked) {
        this.retireRuntimeSources(backend, false)
        this.quarantineCapabilityBackend(backend)
      }
      throw error
    }
    // Shell preference storage is independent of the verified SDK replacement.
    // Preserve the old path's entry and allow explicit model-save retry on failure.
    if (modelToRemember && expectedPath && modelPreferences) {
      const assertPreferenceOwned = () => {
        assertOwned()
        if (this.sessionModelPreferences !== modelPreferences) throw new Error('会话模型偏好存储已改变')
      }
      try {
        assertPreferenceOwned()
        await modelPreferences.setSessionModel(expectedPath, modelToRemember, assertPreferenceOwned)
        assertPreferenceOwned()
        this.setCapabilityPreferenceError(backend)
      } catch (error) {
        console.warn('[pion] capability applied; session model preference save failed:', error)
        try { assertPreferenceOwned() } catch { return }
        this.setCapabilityPreferenceError(backend, '能力已应用；会话模型偏好保存失败，可重新选择当前模型重试。')
      }
    }
  }

  configureComputerUseAgent(host: ComputerUseAgentHostOptions): void {
    if (this.computerUseAgent) throw new Error('ComputerUse Agent already configured')
    this.computerUseAgentHost = host
    this.computerUseAgent = new ComputerUseAgentBridge({ ...host,
      authorize: (scope, operation) => this.requestComputerUseApproval(scope, operation),
      onRevoked: scope => {
        for (const request of this.pendingRequests.getToolPermissionRequests()) {
          const pending = this.pendingRequests.getToolPermission(request.id)
          if (pending?.resolveApproval && pending.scope?.backend.usageBackendId === scope.owner.backendId && pending.scope.runId === scope.owner.runId) this.clearToolPermissionRequest(request.id)
        }
      },
      assertPolicy: (scope, operation) => {
        const policy = this.toolPermissionStore.getPolicySnapshot(scope.cwd)
        if (computerUsePolicyCategories(operation).some(category => policy.rules[category] === 'deny')) throw new ComputerUseAgentProtocolError('permission-denied')
      }
    })
    this.toolPermissionStore.onChanged(() => this.computerUseAgent?.recheck())
  }

  assertComputerUseAgentOwned(owner: Readonly<ComputerUseOwner>, operation: 'start' | 'capture' | 'act'): void {
    if (!this.computerUseAgent) throw new ComputerUseAgentProtocolError('unavailable')
    this.computerUseAgent.assertOwned(owner, operation)
  }

  revokeComputerUseAgent(): void { this.computerUseAgent?.revoke() }
  onComputerUseState(state: import('../../shared/computer-use').ComputerUseStatus): void { this.computerUseAgent?.onServiceState(state) }

  /** The source field is stamped by the actual runtime factory event adapter,
   * after checking its tool definition/execute incarnation. SDK's ordinary
   * tool_execution_start has only a name and is deliberately insufficient. */
  private computerUseSource(backend: BackendRecord, event: unknown, toolCallId?: string): ComputerUseAgentSource | undefined {
    try {
      const source = parseComputerUseAgentSource((event as Record<string, unknown>)[COMPUTER_USE_AGENT_SOURCE_FIELD])
      if (!backend.computerUseAgentNonce || source.runtimeNonce !== backend.computerUseAgentNonce || source.toolCallId !== toolCallId
        || backend.computerUseRetiredRuntimeIds?.includes(source.runtimeId)) return undefined
      if (backend.computerUseRuntimeId !== source.runtimeId) {
        if (backend.computerUseRuntimeId) {
          backend.computerUseRetiredRuntimeIds = [backend.computerUseRuntimeId]
          this.computerUseAgent?.recheck()
        }
        backend.computerUseRuntimeId = source.runtimeId
        this.computerUseAgent?.recheck()
      }
      return source
    } catch { return undefined }
  }

  private admitComputerUseRequest(backend: BackendRecord, client: RpcClient, request: ComputerUseAgentRequest): Promise<ComputerUseAgentAdmission> {
    // Return the exact shared Promise: watch delivery queues before cleanup
    // waiting on that same admission, including an immediately cached getAuth.
    try { return this.prepareComputerUseRequest(backend, client, request) }
    catch (error) { return Promise.reject(error) }
  }

  private prepareComputerUseRequest(backend: BackendRecord, client: RpcClient, request: ComputerUseAgentRequest): Promise<ComputerUseAgentAdmission> {
    const host = this.computerUseAgentHost
    if (!host?.enabled) throw new ComputerUseAgentProtocolError('unavailable')
    if (request.operation === 'unwatch') {
      const watch = request.watchRequestId && this.computerUseWatchAdmissions?.get(backend)?.get(request.watchRequestId)
      if (!watch || watch.client !== client || watch.request.runtimeId !== request.runtimeId
        || watch.request.runtimeNonce !== request.runtimeNonce || watch.request.provider !== request.provider || watch.request.modelId !== request.modelId) throw new ComputerUseAgentProtocolError('source-unverified')
      // Reuse the ORIGINAL pending admission, never infer a new run or create a
      // watch from cleanup. Its actual state RPC must settle before cleanup.
      return watch.admission.then(admission => admission, error => {
        if (!watch.cleanup) throw error
        return watch.cleanup
      }).then(admission => {
        if (this.computerUseWatchAdmissions?.get(backend)?.get(request.watchRequestId!) !== watch) throw new ComputerUseAgentProtocolError('source-unverified')
        admission.assertCleanupCurrent()
        return admission
      })
    }
    // RPC ui.input emits no sourceInfo. Observe/act bind the actual running
    // factory ROOT receipt; retained binds that exact now-ended observe receipt.
    // Egress/watch use only a runtime previously proven by such a real receipt;
    // an unregistered restarted/tainted runtime cannot self-register via nonce.
    const receiptSource = request.toolCallId ? backend.nativeToolReceipts?.get(request.toolCallId)?.computerUseSource : undefined
    const source: ComputerUseAgentSource | undefined = receiptSource ?? (!request.toolCallId && backend.computerUseRuntimeId === request.runtimeId && backend.computerUseAgentNonce === request.runtimeNonce
      ? { version: 1, runtimeId: request.runtimeId, runtimeNonce: request.runtimeNonce } : undefined)
    if (!source || source.runtimeId !== request.runtimeId || source.runtimeNonce !== request.runtimeNonce) throw new ComputerUseAgentProtocolError('source-unverified')
    const pending = this.capturePendingScope(backend)
    const selection = this.sessionSelectionGeneration
    const cwd = backend.cwd
    const sessionPath = backend.sessionPath
    const backendId = backend.usageBackendId
    const runId = backend.activeRunId
    const document = host.document()
    const cleanupIdentity = request.operation === 'watch' ? this.computerUseSessionIdentities?.get(backend) : undefined
    let sessionIdentity: object | undefined = cleanupIdentity?.identity
    let watchSessionChanged = false
    const assertCleanupCurrent = (): void => {
      // Cleanup survives run/permission withdrawal, retaining the captured
      // backend/client/runtime/session rather than trusting cleanup payloads.
      if (this.backendPool.get(backend.key) !== backend || backend.client !== client || backend.cwd !== cwd || backend.sessionPath !== sessionPath
        || backend.usageBackendId !== backendId || backend.computerUseRuntimeId !== source.runtimeId || backend.computerUseAgentNonce !== source.runtimeNonce
        || !sessionIdentity || this.computerUseSessionIdentities?.get(backend)?.identity !== sessionIdentity || watchSessionChanged) throw new ComputerUseAgentProtocolError('source-unverified')
    }
    const assertCurrent = (): void => {
      const currentDocument = host.document()
      const run = runId && this.runStore.get(runId)
      if (!this.pendingScopeOwned(pending, backend) || backend.client !== client || !runId || !backendId
        || backend.phase !== 'running' || !backend.busy || backend.compacting || backend.controlDispatchPromises?.size
        || backend.capability?.applyPromise || backend.capability?.quarantined
        || this.activeKey !== backend.key || this.activeCwd !== cwd || backend.cwd !== cwd || backend.sessionPath !== sessionPath
        || selection !== this.sessionSelectionGeneration || backend.computerUseRuntimeId !== request.runtimeId
        || backend.computerUseAgentNonce !== request.runtimeNonce || backend.usageBackendId !== backendId
        || (sessionIdentity !== undefined && this.computerUseSessionIdentities?.get(backend)?.identity !== sessionIdentity)
        || this.yoloSessions.has(backend.key) || (this.desiredModes.get(backend.key) ?? backend.modePrimed ?? 'build') !== 'build'
        || !run || run.id !== backend.activeRunId || run.usageBackendId !== backendId || run.cwd !== cwd
        || (run.state !== 'dispatching' && run.state !== 'running' && run.state !== 'ending')
        || (sessionPath !== undefined && run.sessionPath !== sessionPath)
        || currentDocument.windowId !== document.windowId || currentDocument.generation !== document.generation || currentDocument.frame !== document.frame
        || !this.win || this.win.isDestroyed?.() || this.win.webContents.isDestroyed?.() || this.win.webContents.id !== document.windowId) throw new ComputerUseAgentProtocolError('scope-revoked')
    }
    const assertRequestCurrent = (): void => {
      assertCurrent()
      if (request.operation !== 'observe' && request.operation !== 'act') {
        // A normal root model request happens between tool batches. A stream
        // requested while codemode/subagents/another root tool is still running
        // is not admitted as the parent's screenshot egress channel.
        if ([...(backend.nativeToolReceipts?.values() ?? [])].some(receipt => receipt.state === 'running'
          && receipt.runId === runId && receipt.backendId === backendId && !receipt.parentId)) throw new ComputerUseAgentProtocolError('source-unverified')
        if (request.operation !== 'retained') return
      }
      const receipt = request.toolCallId && backend.nativeToolReceipts?.get(request.toolCallId)
      const name = request.operation === 'act' ? COMPUTER_USE_ACT_TOOL : COMPUTER_USE_OBSERVE_TOOL
      if (!receipt || receipt.state !== (request.operation === 'retained' ? 'ended' : 'running') || receipt.parentId || receipt.rootId !== request.toolCallId
        || receipt.name !== name || receipt.backendId !== backendId || receipt.runId !== runId
        || receipt.computerUseSource?.runtimeId !== source.runtimeId || receipt.computerUseSource.runtimeNonce !== source.runtimeNonce
        || receipt.computerUseSource.toolCallId !== request.toolCallId) throw new ComputerUseAgentProtocolError('source-unverified')
    }
    assertRequestCurrent()
    const resolveAdmission = async (): Promise<ComputerUseAgentAdmission> => {
      if (request.operation === 'watch') assertRequestCurrent() // Watch starts after its synchronous registration.
      // Pure state RPC on the already captured client; no backend/auth/model start.
      const state = await client.getState()
      if (request.operation === 'watch' && cleanupIdentity && (cleanupIdentity.client !== client || cleanupIdentity.runtimeId !== source.runtimeId
        || cleanupIdentity.sessionPath !== sessionPath || state.sessionFile !== cleanupIdentity.sessionPath || state.sessionId !== cleanupIdentity.sessionId)) watchSessionChanged = true
      assertRequestCurrent()
      const model = state.model
      if (!model || model.provider !== request.provider || model.id !== request.modelId || !model.input?.includes('image')) throw new ComputerUseAgentProtocolError('model-unavailable')
      if (!sessionPath || !isAbsolute(sessionPath) || resolve(sessionPath) !== sessionPath || state.sessionFile !== sessionPath
        || typeof state.sessionId !== 'string' || !state.sessionId || state.sessionId.length > 256) throw new ComputerUseAgentProtocolError('source-unverified')
      const identities = this.computerUseSessionIdentities ??= new WeakMap()
      let identity = identities.get(backend)
      if (request.operation === 'watch' && identity && (identity.client !== client || identity.runtimeId !== source.runtimeId
        || identity.sessionPath !== sessionPath || identity.sessionId !== state.sessionId)) throw new ComputerUseAgentProtocolError('source-unverified')
      if (request.operation === 'retained' && (!request.retained || request.retained.sessionFile !== sessionPath || request.retained.sessionId !== state.sessionId
        || !identity || identity.client !== client || identity.runtimeId !== source.runtimeId || identity.sessionPath !== sessionPath || identity.sessionId !== state.sessionId)) throw new ComputerUseAgentProtocolError('source-unverified')
      if (!identity || identity.client !== client || identity.runtimeId !== source.runtimeId || identity.sessionPath !== sessionPath || identity.sessionId !== state.sessionId) {
        identity = { client, runtimeId: source.runtimeId, sessionPath, sessionId: state.sessionId, identity: Object.freeze({}) }
        identities.set(backend, identity)
      }
      sessionIdentity = identity.identity
      return { owner: Object.freeze({ ownerWindowId: document.windowId, backendId: backendId!, runtimeId: source.runtimeId, runId: runId!, generation: pending.generation }),
        cwd, sessionPath, sessionId: state.sessionId, sessionIdentity, provider: model.provider, modelId: model.id, imageSupported: true, assertCurrent, assertRequestCurrent, assertCleanupCurrent }
    }
    if (request.operation === 'watch') {
      const registrations = this.computerUseWatchAdmissions ??= new WeakMap()
      let watches = registrations.get(backend)
      if (!watches) { watches = new Map(); registrations.set(backend, watches) }
      if (watches.has(request.requestId)
        || [...watches.values()].filter(watch => !watch.released).length >= COMPUTER_USE_AGENT_LIMITS.maxRequests) throw new ComputerUseAgentProtocolError('busy')
      // Register before getState starts. The Promise closes over this captured
      // client/runtime/session/root/run; an early unwatch waits for that work.
      const releaseWatch = (): void => {
        if (registrations.get(backend) !== watches || watches!.get(request.requestId) !== registration || registration.released) return
        registration.released = true
        watches!.delete(request.requestId)
        watches!.set(request.requestId, registration) // Recency belongs to the first real cleanup ACK.
        // Preserve exact recent cleanup ACKs; active/unknown watches stay pinned.
        let completed = [...watches!.values()].filter(watch => watch.released).length
        for (const [id, watch] of watches!) {
          if (completed <= COMPUTER_USE_AGENT_LIMITS.maxRequests) break
          if (watch.released) { watches!.delete(id); completed-- }
        }
        this.scheduleCapabilityApplications()
      }
      const admission: Promise<ComputerUseAgentAdmission> = Promise.resolve().then(resolveAdmission).then(value => {
        value.releaseWatch = releaseWatch
        return value
      })
      const registration: { client: RpcClient; request: ComputerUseAgentRequest; admission: Promise<ComputerUseAgentAdmission>; cleanup?: ComputerUseAgentAdmission; released: boolean } = { client, request, admission, released: false }
      watches.set(request.requestId, registration)
      void admission.catch(() => {
        if (registrations.get(backend) !== watches || watches!.get(request.requestId) !== registration) return
        // execute never gets past await admit for this rejected ORIGINAL Promise,
        // so no watcher exists. Reuse only the previously verified SDK identity.
        if (cleanupIdentity && cleanupIdentity.client === client && cleanupIdentity.runtimeId === source.runtimeId && cleanupIdentity.sessionPath === sessionPath) {
          try {
            assertCleanupCurrent()
            const denied = (): never => { throw new ComputerUseAgentProtocolError('source-unverified') }
            registration.cleanup = { owner: Object.freeze({ ownerWindowId: document.windowId, backendId: backendId!, runtimeId: source.runtimeId, runId: runId!, generation: pending.generation }),
              cwd, sessionPath: cleanupIdentity.sessionPath, sessionId: cleanupIdentity.sessionId, sessionIdentity: cleanupIdentity.identity,
              provider: request.provider, modelId: request.modelId, imageSupported: false, assertCurrent: denied, assertRequestCurrent: denied,
              assertCleanupCurrent, releaseWatch, assertWatchNotInstalled: () => {
                assertCleanupCurrent()
                if (registrations.get(backend) !== watches || watches!.get(request.requestId) !== registration || !registration.cleanup) throw new ComputerUseAgentProtocolError('source-unverified')
              } }
          } catch { /* A replacement owner/session receives no cleanup receipt. */ }
        }
        if (!registration.cleanup) watches!.delete(request.requestId)
        this.scheduleCapabilityApplications()
      })
      return admission
    }
    return resolveAdmission()
  }

  private recordComputerUseScreenshotEntry(backend: BackendRecord, event: unknown): void {
    const entry = (event as { entry?: { message?: { toolCallId?: unknown } } }).entry
    const toolCallId = entry?.message?.toolCallId
    const receipt = typeof toolCallId === 'string' && backend.nativeToolReceipts?.get(toolCallId)
    const source = receipt && receipt.computerUseSource
    const identity = this.computerUseSessionIdentities?.get(backend)
    if (!identity || this.backendPool.get(backend.key) !== backend || identity.client !== backend.client || identity.runtimeId !== backend.computerUseRuntimeId
      || identity.sessionPath !== backend.sessionPath || !receipt || !source || receipt.parentId || receipt.rootId !== toolCallId || receipt.name !== COMPUTER_USE_OBSERVE_TOOL
      || receipt.backendId !== backend.usageBackendId || source.runtimeId !== identity.runtimeId || source.runtimeNonce !== backend.computerUseAgentNonce
      || source.toolCallId !== toolCallId) return
    this.computerUseAgent?.recordScreenshotEntry(identity.identity, { backendId: receipt.backendId, runtimeId: source.runtimeId, runId: receipt.runId, toolCallId }, entry)
  }

  private requestComputerUseApproval(admission: ComputerUseAgentAdmission, operation: 'observe' | 'act' | 'egress'): Promise<boolean> {
    admission.assertCurrent()
    const backend = this.getActiveBackend()
    if (!backend) return Promise.resolve(false)
    const scope = this.capturePendingScope(backend)
    const id = randomUUID()
    const createdAt = Date.now()
    const policyCategories = computerUsePolicyCategories(operation)
    if (policyCategories.some(category => this.toolPermissionStore.getPolicySnapshot(admission.cwd).rules[category] === 'deny')) return Promise.resolve(false)
    return new Promise<boolean>(resolveApproval => {
      const request: ToolPermissionRequest = { id, cwd: admission.cwd, sessionPath: admission.sessionPath,
        toolName: operation === 'act' ? COMPUTER_USE_ACT_TOOL : COMPUTER_USE_OBSERVE_TOOL,
        category: 'external', policyCategories, canRemember: false, risks: ['outside-workspace', 'sensitive-path'],
        summary: operation === 'act' ? 'ComputerUse · 单次真实桌面输入' : operation === 'egress' ? 'ComputerUse · 再次上传会话截图' : 'ComputerUse · 捕获并上传所选窗口',
        detail: (operation === 'act'
          ? '仅允许本次键鼠动作；必须已有独立屏幕/控制许可与可信目标/人工接管检查，不是窗口沙箱。'
          : operation === 'egress'
            ? '允许本轮将 SDK 会话中已有的桌面截图再次上传；这不是新捕获许可。'
            : '允许本次通过 Portal 选择窗口并捕获截图、上传原图的有界模型投影，并在 SDK 会话中保留截图。窗口图像可能包含敏感信息。')
          + `\n精确目标：${admission.provider}/${admission.modelId}。`
          + '\n只限当前主会话、运行与活文档；撤权阻止后续外发并停止本 scope，但不删除 SDK 历史，也不保证已发远端请求或收费停止。',
        createdAt, timeoutAt: createdAt + TOOL_PERMISSION_TIMEOUT_MS }
      const timeout = setTimeout(() => { this.clearToolPermissionRequest(id) }, TOOL_PERMISSION_TIMEOUT_MS)
      this.pendingRequests.addToolPermission(id, { request, backendKey: backend.key, extensionRequestId: '', scope, timeout, resolveApproval })
      this.notifyToolPermissionRequested(request)
      this.pushToolPermissionRequests()
    })
  }

  private handleComputerUseAgentRequest(backend: BackendRecord, client: RpcClient, event: unknown): boolean {
    if (!isComputerUseAgentTitle((event as { title?: unknown }).title)) return false
    if (this.computerUseAgent) return this.computerUseAgent.handle(event,
      request => this.admitComputerUseRequest(backend, client, request),
      (id, value) => this.respondToExtensionUi(client, id, { value }),
      request => {
        const watch = this.computerUseWatchAdmissions?.get(backend)?.get(request.requestId)
        if (!watch || watch.client !== client || watch.request !== request || !watch.cleanup?.assertWatchNotInstalled) return
        watch.cleanup.assertWatchNotInstalled()
        watch.cleanup.releaseWatch?.()
      })
    const id = (event as { id?: unknown }).id
    if (typeof id === 'string' && id.length <= 256) {
      try { this.respondToExtensionUi(client, id, { cancelled: true }) } catch { /* Reserved input stays private. */ }
    }
    return true
  }

  /** Synchronous service guard; reservations/actual pending slots cover awaited work. */
  assertWorktreeMutationAvailable(): void {
    this.assertHistoryAvailable()
  }

  /** Native Git admission reads only the already-loaded policy and owned runtime
   * state. Composition supplies Verification/Workflow/PTY gates separately. */
  assertNativeGitMutationReady(cwd: string): void {
    if (!isAbsolute(cwd) || resolve(cwd) !== cwd || cwd.includes('\0')) throw new Error('Exact native Git cwd required')
    const { rules } = this.toolPermissionStore.getPolicySnapshot(cwd)
    if (rules.write === 'deny' || rules.shell === 'deny' || rules.external === 'deny') throw new Error('Native Git mutation denied by current policy')
    if (this.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Native Git project is untrusted')
    this.assertWorktreeMutationAvailable()
    if (this.stopping || this.providerMutationInFlight || this.providerReloading || this.newSessionInFlight
      || this.sessionOperationsInFlight > 0 || this.backendPool.pendingStartCount > 0
      || this.unconfirmedStoppedWorktreeCwds?.size || this.quarantinedSessionPaths?.size
      || this.getPendingToolPermissionRequests().length || this.getPendingExtensionUiRequests().length) {
      throw new Error('Native Git requires actual Agent lifecycle idle')
    }
    const nativeLease = this.nativeGitMutationScope.getStore()
    for (const backend of this.backendPool.values()) {
      const ownDeletion = nativeLease && nativeLease === this.nativeGitMutationLease && this.branchDeletionInFlight
        && this.nativeGitReservedBackends.get(nativeLease)?.has(backend)
      const idleFacts = ownDeletion ? { ...backend, busy: false, historyMutation: false } : backend
      if (!capabilityBackendIdle(idleFacts) || backend.capability?.quarantined || backend.capability?.applyPromise
        || (backend.capability && capabilityNeedsApplication(backend))
        || backend.pendingRunIds.length || backend.localFollowUps?.length || backend.companionRunIds?.length
        || backend.directSteering?.length || this.runStore.hasUnsettledCwdRuns(backend.cwd)
        || (backend.sessionPath && this.runStore.hasUnsettledSessionRuns(backend.sessionPath))) {
        throw new Error('Native Git requires all backends, queues and checkpoints idle')
      }
    }
    if (this.runStore.hasUnsettledCwdRuns(cwd)) throw new Error('Native Git run ledger is unsettled')
  }

  private assertHistoryAvailable(allowCapabilityInteraction = false): void {
    if (this.hostServicesClosing) throw new Error('Agent 宿主正在关闭')
    if (!allowCapabilityInteraction && this.capabilitySettings && [...this.backendPool.values()].some(backend => backend.capability?.applyPromise)) throw new Error('能力开关正在应用，请稍后重试')
    if (this.sessionCommandExportInFlight) throw new Error('正在导出会话，请稍后重试')
    if (this.sessionMigrationInFlight) throw new Error('正在迁移会话，请稍后重试')
    const ownNativeMutation = this.nativeGitMutationLease !== undefined
      && this.nativeGitMutationScope.getStore() === this.nativeGitMutationLease
    if (this.nativeGitMutationLease && !ownNativeMutation) throw new Error('Native Git mutation pending')
    if (this.branchDeletionInFlight && !ownNativeMutation) throw new Error('正在删除分支，请稍后重试')
    if (this.messageRevertInFlight) throw new Error('正在撤销消息，请稍后重试')
  }

  private assertSessionNotQuarantined(sessionPath?: string): void {
    if (sessionPath && this.quarantinedSessionPaths?.has(resolve(sessionPath))) {
      throw new Error('无法确认旧 Agent 已退出，请重启 Pion 后再使用此会话')
    }
  }

  private assertSessionLoadAllowed(sessionPath?: string): void {
    this.assertSessionNotQuarantined(sessionPath)
    if (sessionPath && this.sessionRemovalPaths?.has(resolve(sessionPath))) {
      throw new Error('正在归档并删除会话，请稍后重试')
    }
  }

  /** IPC reservation covers even the pre-dispatch awaits before backend.busy is set. */
  async withSessionOperation<T>(operation: () => T | Promise<T>, allowCapabilityInteraction = false): Promise<T> {
    // Main IPC may opt in ONLY for resolving an already-owned permission/UI
    // receipt raised by a replacement hook; this does not authorize mutations.
    this.assertHistoryAvailable(allowCapabilityInteraction)
    this.sessionOperationsInFlight += 1
    try {
      return await operation()
    } finally {
      this.sessionOperationsInFlight -= 1
      this.scheduleCapabilityApplications()
    }
  }

  /** Compatibility accessor for methods that operate on the selected session. */
  private get client(): RpcClient | null {
    const backend = this.getActiveBackend()
    this.assertSessionNotQuarantined(this.activeSessionPath ?? backend?.sessionPath)
    if (backend?.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Pion 后再使用此会话')
    if (backend?.capability?.applyPromise || backend?.capability?.quarantined) throw new Error('能力开关应用中或实际收尾未知，后端保持隔离')
    return backend?.client ?? null
  }

  bind(win: AgentHostWindow): void {
    this.sessionListWindowEpoch = {}
    this.win = win
    // bring a late-bound window up to date
    this.win.webContents.send(STATUS_CHANNEL, this.status)
    this.pushRunCheckpoint()
    this.pushToolPermissionRequests()
    this.pushExtensionUiRequests()
    this.pushModelProviderAuthState()
    this.pushRunningSessionPaths()
    this.pushUnreadSessions()
    const activeBackend = this.getActiveBackend()
    if (activeBackend) this.pushQueueSnapshot(activeBackend)
    this.scheduleCapabilityApplications()
  }

  unbind(win: AgentHostWindow): void {
    if (this.win === win) {
      this.revokeComputerUseAgent()
      this.sessionListWindowEpoch = {}
      this.win = null
    }
  }

  getStatus(): AgentStatus {
    return this.status
  }

  /** Main-owned cache only: never initialize a backend or ask the SDK for state. */
  getMcpStatus(target: McpStatusTarget = {}, ownerId: number): McpStatusSnapshot {
    const win = this.win
    if (!win || win.webContents.id !== ownerId) throw new Error('只允许所属主窗口读取 MCP 状态')
    const request = projectMcpStatusTarget(target)
    if (!request) return unknownMcpStatus('scope-mismatch')
    const key = this.activeKey
    const cwd = this.activeCwd
    const sessionPath = this.activeSessionPath
    // Capture only the selected record; target fields must not index the pool.
    const backend = key ? this.backendPool.get(key) : undefined
    const backendId = backend?.liveState?.backendId
    if ((request.cwd !== undefined && request.cwd !== cwd)
      || (request.sessionPath !== undefined && request.sessionPath !== sessionPath)
      || (request.backendId !== undefined && backend && request.backendId !== backendId)) {
      return unknownMcpStatus('scope-mismatch', request)
    }
    const selectedScope: McpStatusTarget = {
      ...(cwd !== undefined ? { cwd } : {}), ...(sessionPath !== undefined ? { sessionPath } : {})
    }
    if (!backend) return unknownMcpStatus(this.stopping || this.providerReloading ? 'backend-stopped' : 'no-backend', selectedScope)
    if (backend.key !== key || backend.cwd !== cwd || backend.sessionPath !== sessionPath) {
      return unknownMcpStatus('scope-mismatch', request)
    }
    const scope = mcpBackendScope(backend)
    const cache = backend.mcpStatus?.snapshot
    if (this.stopping || this.providerReloading || backend.historyMutation || backend.historyStopFailed
      || backend.capability?.quarantined || (sessionPath && this.quarantinedSessionPaths?.has(sessionPath)) || backend.phase === 'error') {
      return unknownMcpStatus('backend-stopped', scope, cache?.revision, cache?.receivedAt)
    }
    if (backend.phase !== 'running' || backend.capability?.applyPromise) return waitingMcpStatus(scope, cache?.revision, cache?.receivedAt)
    return readCachedMcpStatus(backend)
  }

  private pushMcpStatus(backend: BackendRecord): void {
    const win = this.win
    if (!win || this.stopping || this.providerReloading || backend.historyMutation || backend.historyStopFailed
      || (backend.sessionPath && this.quarantinedSessionPaths?.has(backend.sessionPath))
      || backend.phase !== 'running' || this.activeKey !== backend.key
      || this.activeCwd !== backend.cwd || this.activeSessionPath !== backend.sessionPath
      || this.backendPool.get(backend.key) !== backend) return
    win.webContents.send(IPC_EVENTS.AgentMcpStatus, this.getMcpStatus(mcpBackendScope(backend), win.webContents.id))
  }

  getRunningSessionPaths(): string[] {
    return [...new Set(
      [...this.backendPool.values()]
        .filter((backend) => (backend.busy || backend.runCompletionPromise || backend.controlDispatchPromises?.size) && backend.sessionPath)
        .map((backend) => resolve(backend.sessionPath as string))
    )]
  }

  getUnreadSessionPaths(): string[] {
    return [...this.unreadSessionPaths.keys()]
  }

  getRunTelemetry(query: RunTelemetryQuery = {}): RunOperation[] {
    return this.runStore.list(query)
  }

  private scheduleRunTelemetry(run: RunOperation): void {
    this.pendingTelemetryPushes.set(run.id, run)
    if (this.telemetryPushTimer) return
    this.telemetryPushTimer = setTimeout(() => {
      this.telemetryPushTimer = null
      const update: RunTelemetryUpdate = { runs: [...this.pendingTelemetryPushes.values()] }
      this.pendingTelemetryPushes.clear()
      this.win?.webContents.send(RUN_TELEMETRY_CHANNEL, update)
    }, 160)
  }

  private pushRunningSessionPaths(): void {
    this.win?.webContents.send(RUNNING_SESSIONS_CHANNEL, this.getRunningSessionPaths())
  }

  onSessionCompleted(listener: SessionCompletedListener): () => void {
    this.sessionCompletedListeners.add(listener)
    return () => this.sessionCompletedListeners.delete(listener)
  }

  onToolPermissionRequested(listener: ToolPermissionRequestedListener): () => void {
    this.toolPermissionRequestedListeners.add(listener)
    return () => this.toolPermissionRequestedListeners.delete(listener)
  }

  private notificationSessionContext(backend: BackendRecord): NotificationSessionContext | undefined {
    const cached = this.sessionInfoSnapshots?.get(backend)
    if (!cached || !this.sessionInfoScopeOwned(backend, cached) || cached.revision !== this.historyRevision
      || cached.sessionPath !== backend.sessionPath || cached.info.sessionFile !== backend.sessionPath
      || backend.capability?.applyPromise || backend.capability?.quarantined || !cached.info.sessionId) return undefined
    const nameEpoch = this.notificationNameEpochs?.get(backend)
    return { sessionId: cached.info.sessionId,
      ...(cached.notificationNameEpoch === nameEpoch && !nameEpoch?.pending && cached.info.sessionName
        ? { sessionName: cached.info.sessionName } : {}) }
  }

  private invalidateNotificationName(backend: BackendRecord, pending = false): void {
    ;(this.notificationNameEpochs ??= new WeakMap()).set(backend, { pending })
  }

  private notificationRun(backend: BackendRecord, sessionId?: string): RunOperation | undefined {
    const run = backend.activeRunId ? this.runStore.get(backend.activeRunId) : undefined
    if (!run || run.id !== backend.activeRunId || !backend.usageBackendId || run.usageBackendId !== backend.usageBackendId
      || !['dispatching', 'running', 'ending'].includes(run.state)
      || run.cwd !== backend.cwd || run.sessionPath !== backend.sessionPath
      || (sessionId && run.sessionId !== sessionId)) return undefined
    return run
  }

  private sessionCompletionNotice(backend: BackendRecord): SessionCompletionNotice {
    const context = this.notificationSessionContext(backend)
    const notice: SessionCompletionNotice = { cwd: backend.cwd, sessionPath: backend.sessionPath, ...context }
    const run = this.notificationRun(backend, context?.sessionId)
    if (!run) return notice
    notice.sessionId ??= run.sessionId
    notice.summary = this.notificationTurns?.get(backend)?.summary(backend)
    const now = Date.now()
    if (typeof run.agentStartedAt === 'number' && Number.isFinite(run.agentStartedAt) && run.agentStartedAt > 0) {
      if (now >= run.agentStartedAt) notice.durationMs = now - run.agentStartedAt
      // Run telemetry retains at most 80 tools; a full window is not a total.
      if (run.tools.length < 80) notice.toolCount = run.tools.length
    }
    return notice
  }

  private captureNativeUnreadCompletion(backend: BackendRecord, turn?: SessionNotificationTurn) {
    const { cwd, sessionPath, client } = backend
    if (!sessionPath || !isAbsolute(sessionPath) || !isAbsolute(cwd) || cwd.includes('\0') || sessionPath.includes('\0')) return
    const run = this.notificationRun(backend)
    if (!run) return
    const context = this.notificationSessionContext(backend)
    const sdkIdentity = this.nativeStderrSources?.get(backend)
    const knownId = context?.sessionId ?? (sdkIdentity?.client === client && sdkIdentity.path === sessionPath ? sdkIdentity.id : undefined)
    if (knownId && run.sessionId && knownId !== run.sessionId) return
    const text = run.sessionId && backend.completionState === 'completed' && turn?.settled ? turn.summary(backend) : undefined
    return { cwd, sessionPath, runId: run.id, sessionId: run.sessionId ?? knownId, title: context?.sessionName,
      completionPreview: text ? { runId: run.id, text } : undefined }
  }

  /** Native helper dispatch retains the original pending object, never a UI ID alone. */
  assertNativeNotificationRequest(request: ToolPermissionRequest, context: NotificationSessionContext): void {
    const pending = this.pendingRequests.getToolPermission(request.id)
    const backend = pending?.scope?.backend
    if (pending?.request !== request || !backend || pending.backendKey !== backend.key
      || !this.pendingScopeOwned(pending.scope, backend) || request.timeoutAt <= Date.now()
      || context.origin?.cwd !== backend.cwd || context.origin?.sessionPath !== backend.sessionPath
      || (context.sessionName && context.sessionName !== this.notificationSessionContext(backend)?.sessionName)
      || (context.sessionId && context.sessionId !== this.notificationSessionContext(backend)?.sessionId)) {
      throw new Error('Native notification request retired')
    }
  }

  private notifyToolPermissionRequested(request: ToolPermissionRequest): void {
    const pending = this.pendingRequests.getToolPermission(request.id)
    const backend = pending?.scope?.backend
    const context = pending?.request === request && backend && pending.backendKey === backend.key
      && this.pendingScopeOwned(pending.scope, backend) ? {
        ...this.notificationSessionContext(backend), origin: { cwd: backend.cwd, sessionPath: backend.sessionPath }
      } : undefined
    for (const listener of this.toolPermissionRequestedListeners) {
      try {
        listener(request, context)
      } catch (error) {
        console.error('[pion] tool permission notification listener failed:', error)
      }
    }
  }

  onRunCompleted(listener: RunCompletedListener): () => void {
    this.runCompletedListeners.add(listener)
    return () => this.runCompletedListeners.delete(listener)
  }

  private setStatus(patch: Partial<AgentStatus>): void {
    this.status = { ...this.status, ...patch }
    this.win?.webContents.send(STATUS_CHANNEL, this.status)
  }

  private pushRunCheckpoint(): void {
    const checkpoint = this.getActiveBackend()?.checkpointStatus ?? null
    this.win?.webContents.send(CHECKPOINT_CHANNEL, checkpoint)
  }

  private pushUnreadSessions(): void {
    this.win?.webContents.send(UNREAD_SESSIONS_CHANNEL, this.host?.nativeScopedEvents === true
      ? { entries: [...this.unreadSessionPaths].map(([sessionPath, entry]) => ({ sessionPath, ...entry })) }
      : this.getUnreadSessionPaths())
  }

  private pushToolPermissionRequests(): void {
    this.win?.webContents.send(TOOL_PERMISSION_CHANNEL, this.getPendingToolPermissionRequests())
  }

  private pushExtensionUiRequests(): void {
    this.win?.webContents.send(EXTENSION_UI_CHANNEL, this.getPendingExtensionUiRequests())
  }

  private pushModelProviderAuthState(): void {
    this.win?.webContents.send(MODEL_PROVIDER_AUTH_CHANNEL, this.providerAuthUi.getLegacyDisplayState())
  }

  getModelProviderAuthState(): ModelProviderAuthState | null {
    return this.providerAuthUi.getLegacyDisplayState()
  }

  private setModelProviderAuthState(state: ModelProviderAuthState | null): void {
    this.providerAuthUi.setState(state)
  }

  async loadToolPermissions({ prepareExtension = true } = {}): Promise<void> {
    const results = await Promise.allSettled([this.toolPermissionStore.load(), this.runStore.load()])
    const errors = results.flatMap(result => result.status === 'rejected' ? [result.reason] : [])
    if (errors.length) throw new AggregateError(errors, 'Agent 存储初始化失败')
    // Native startup only reads. backendArgs materializes the generated
    // extension when a real runtime is requested.
    if (prepareExtension) await this.toolPermissionStore.ensureExtension()
  }

  getToolPermissionExtensionPath(): Promise<string> {
    return this.toolPermissionStore.ensureExtension()
  }

  /** Permanently retire host admission; ordinary workspace stop remains reusable. */
  retire(): void {
    this.hostServicesClosing = true
    this.historyMembership = undefined
    this.cancelModelProviderAuth()
  }

  /** Composition root first stops SDK producers and drains ingress, then closes these stores. */
  shutdownServices(): Promise<void> {
    this.retire()
    return this.hostServicesShutdown ??= Promise.resolve().then(async () => {
      const outcomes = await Promise.allSettled([
        this.toolPermissionStore.shutdown(), this.providerAuthService?.shutdown()
      ])
      const errors = outcomes.flatMap(result => result.status === 'rejected' ? [result.reason] : [])
      const closeUnknown = !!this.unconfirmedStoppedWorktreeCwds?.size
        || errors.some(error => (error as { closeUnknown?: boolean } | null)?.closeUnknown === true)
      if (this.unconfirmedStoppedWorktreeCwds?.size) errors.push(new Error('Agent 存在尚未收口的进程收据'))
      if (errors.length) throw Object.assign(new AggregateError(errors, 'Agent 宿主服务关闭未核验'), { closeUnknown })
    })
  }

  getPendingToolPermissionRequests(): ToolPermissionRequest[] {
    return this.pendingRequests.getToolPermissionRequests().map((request) => {
      // UI ownership follows the captured backend, not a canonical policy path
      // or extension metadata. Keep the private request unchanged for deny/grant.
      const backend = this.pendingRequests.getToolPermission(request.id)?.scope?.backend
      return backend ? { ...request, cwd: backend.cwd, sessionPath: backend.sessionPath } : request
    })
  }

  getPendingExtensionUiRequests(): ExtensionUiRequest[] {
    return this.pendingRequests.getExtensionUiRequests()
  }

  getToolPermissionPolicy(cwd: string): Promise<ProjectToolPermissionPolicy> {
    return this.toolPermissionStore.getPolicy(cwd)
  }

  readNativeToolPermissionPolicy(cwd: string, assertCurrent: () => void) {
    return this.toolPermissionStore.readPolicySource(cwd, assertCurrent)
  }

  setNativeToolPermissionPolicy(cwd: string, updates: Partial<ToolPermissionRules> | null, expectedRevision: string, assertCurrent: () => void) {
    return this.toolPermissionStore.setNativePolicy(cwd, updates, expectedRevision, assertCurrent)
  }

  setToolPermissionPolicy(
    cwd: string,
    updates: Partial<ToolPermissionRules> | null,
    assertCurrent: () => void = () => {}
  ): Promise<ProjectToolPermissionPolicy> {
    return this.toolPermissionStore.setPolicy(cwd, updates, assertCurrent)
  }

  private clearToolPermissionRequest(id: string, approved = false): PendingToolPermission | null {
    const pending = this.pendingRequests.clearToolPermissionRequest(id)
    this.policyPendingScopes.delete(id)
    pending?.resolveApproval?.(false)
    // A rejected/cancelled/timed-out ordinary ComputerUse gate withdraws the
    // existing screenshot permit too. Never let a background/old dialog revoke
    // a different run's or backend's desktop lease.
    if (pending && !approved && !pending.resolveApproval
      && (pending.request.toolName === COMPUTER_USE_OBSERVE_TOOL || pending.request.toolName === COMPUTER_USE_ACT_TOOL)
      && pending.scope && this.pendingScopeOwned(pending.scope, pending.scope.backend) && pending.scope.backend.usageBackendId) {
      this.computerUseAgent?.revokeBackend(pending.scope.backend.usageBackendId)
    }
    this.scheduleCapabilityApplications()
    return pending
  }

  private clearBackendToolPermissionRequests(backendKey: string): void {
    for (const request of this.pendingRequests.getToolPermissionRequests()) {
      const pending = this.pendingRequests.getToolPermission(request.id)
      if (pending?.backendKey === backendKey) {
        this.policyPendingScopes.delete(request.id)
        pending.resolveApproval?.(false)
      }
    }
    this.pendingRequests.clearBackendToolPermissionRequests(backendKey)
  }

  private clearExtensionUiRequest(id: string): PendingExtensionUi | null {
    const pending = this.pendingRequests.clearExtensionUiRequest(id)
    this.scheduleCapabilityApplications()
    return pending
  }

  private clearBackendExtensionUiRequests(backendKey: string): void {
    this.pendingRequests.clearBackendExtensionUiRequests(backendKey)
  }

  private clearProviderAuthUiRequest(id: string): PendingProviderAuthUi | null {
    return this.pendingRequests.clearProviderAuthUiRequest(id)
  }

  private clearProviderAuthUiRequests(operationId: string): void {
    this.pendingRequests.clearProviderAuthUiRequests(operationId)
  }

  private respondToExtensionUi(client: RpcClient, id: string, response: ExtensionUiResponse): void {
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

  private async authorizeRuntimeExecution(backend: BackendRecord, client: RpcClient, input: PolicyExecutionRequest, assertPipe: () => void): Promise<() => void> {
    const scope = this.capturePendingScope(backend)
    const permission = input.permission
    const assertScope = () => {
      assertPipe()
      if (this.hostServicesClosing || client !== backend.client || !this.pendingScopeOwned(scope, backend)) {
        throw new Error('工具执行所属 Agent 已退休')
      }
    }
    assertScope()
    // These native coordination tools have no permission categories; their
    // separate admission checks still apply and the inherited pipe stays live.
    if (!permission && input.categories.length === 0
      && ['pion_task', 'pion_ask_user', 'pion_subagents'].includes(input.toolName)
      && resolve(input.cwd) === resolve(backend.cwd)) {
      const epoch = this.policyEpoch
      return () => { assertScope(); if (this.policyEpoch !== epoch) throw new Error('工具执行授权已过期') }
    }
    if (!permission || permission.toolName !== input.toolName || resolve(input.cwd) !== resolve(backend.cwd)
      || permission.policyCategories.length !== input.categories.length
      || permission.policyCategories.some(category => !input.categories.includes(category))) {
      throw new Error('工具执行权限元数据缺失或归属不匹配')
    }
    await this.toolPermissionStore.load()
    assertScope()
    const rules = this.toolPermissionStore.getPolicySnapshot(backend.cwd).rules
    if (input.categories.some(category => rules[category] === 'deny')) throw new Error('工具权限策略已拒绝执行')
    const forced = !permission.canRemember || permission.risks.length > 0
      || input.toolName === 'codemode' || input.toolName === COMPUTER_USE_ACT_TOOL || input.toolName === COMPUTER_USE_OBSERVE_TOOL
    const computerUse = input.toolName === COMPUTER_USE_ACT_TOOL || input.toolName === COMPUTER_USE_OBSERVE_TOOL
    const yolo = this.yoloSessions.has(backend.key)
    if (yolo && computerUse) throw new Error('YOLO 模式拒绝 ComputerUse')
    const memo = this.policySessionGrants.get(client)
    const combination = JSON.stringify([...input.categories].sort())
    const granted = memo?.epoch === this.policyEpoch && memo.combinations.has(combination)
    const requiresApproval = !yolo && (forced || (input.categories.some(category => rules[category] !== 'allow') && !granted))
    let epoch = this.policyEpoch
    if (requiresApproval) {
      const id = randomUUID(), createdAt = Date.now()
      const request: ToolPermissionRequest = {
        id, cwd: backend.cwd, sessionPath: backend.sessionPath, toolName: permission.toolName,
        category: permission.category, policyCategories: [...permission.policyCategories],
        summary: permission.subagent ? `子代理 · ${permission.summary}` : permission.summary,
        detail: permission.detail, risks: [...permission.risks], canRemember: !forced,
        ...(permission.subagent ? { subagent: true } : {}),
        createdAt, timeoutAt: createdAt + TOOL_PERMISSION_TIMEOUT_MS
      }
      const result = await new Promise<{ allowed: boolean; epoch: object }>(resolveApproval => {
        const timeout = setTimeout(() => {
          if (this.pendingScopeOwned(scope, backend)) this.interruptOwnedTurn(backend, scope.runId)
          this.clearToolPermissionRequest(id)
        }, TOOL_PERMISSION_TIMEOUT_MS)
        this.pendingRequests.addToolPermission(id, {
          request, backendKey: backend.key, extensionRequestId: '', scope, timeout,
          resolveApproval: allowed => resolveApproval({ allowed, epoch: this.policyEpoch })
        })
        this.policyPendingScopes.set(id, assertScope)
        this.notifyToolPermissionRequested(request)
        this.pushToolPermissionRequests()
      })
      if (!result.allowed) throw new Error('工具执行未获授权')
      epoch = result.epoch
    }
    return () => {
      assertScope()
      if (this.policyEpoch !== epoch || input.categories.some(category => this.toolPermissionStore.getPolicySnapshot(backend.cwd).rules[category] === 'deny')) {
        throw new Error('工具执行授权已过期')
      }
    }
  }

  async resolveToolPermission(
    requestId: string,
    resolution: ToolPermissionResolution
  ): Promise<ProjectToolPermissionPolicy | null> {
    if (!['allow-once', 'allow-session', 'allow-project', 'deny'].includes(resolution)) {
      throw new Error('无效的工具权限决定')
    }
    const pending = this.pendingRequests.getToolPermission(requestId)
    if (!pending) throw new Error('工具权限请求已结束')
    if (
      (resolution === 'allow-session' || resolution === 'allow-project')
      && (!pending.request.canRemember || pending.request.risks.length > 0)
    ) {
      throw new Error('目录外、敏感路径和高风险操作只能单次允许')
    }

    const backend = this.backendPool.get(pending.backendKey)
    const assertPending = () => {
      if (this.hostServicesClosing || Date.now() >= pending.request.timeoutAt
        || this.pendingRequests.getToolPermission(requestId) !== pending
        || !backend || !this.pendingScopeOwned(pending.scope, backend)) {
        throw new Error('工具权限请求已结束或所属会话已关闭')
      }
      this.policyPendingScopes.get(requestId)?.()
    }
    try { assertPending() } catch (error) { this.clearToolPermissionRequest(requestId); throw error }
    if (!backend) throw new Error('发起请求的 Agent 会话已关闭')
    let policy: ProjectToolPermissionPolicy | null = null
    let effectiveResolution = resolution
    if (resolution === 'allow-project') {
      policy = await this.toolPermissionStore.allowProjectCategories(
        pending.request.cwd,
        pending.request.policyCategories,
        assertPending
      )
      if (pending.request.policyCategories.some((category) => policy?.rules[category] === 'deny')) {
        effectiveResolution = 'deny'
      }
      if (this.pendingRequests.getToolPermission(requestId) !== pending) {
        throw new Error('工具权限请求已结束')
      }
      if (!this.pendingScopeOwned(pending.scope, backend)) {
        this.clearToolPermissionRequest(requestId)
        throw new Error('发起请求的 Agent 会话已关闭')
      }
    }
    // A denial still blocks execution; only a resulting tool error (or timeout)
    // latches the queue. It is not, by itself, an interrupted assistant turn.
    assertPending()
    if (pending.resolveApproval) {
      const denied = pending.request.policyCategories.some(category => this.toolPermissionStore.getPolicySnapshot(pending.request.cwd).rules[category] === 'deny')
      const approved = effectiveResolution !== 'deny' && !denied
      if (approved && effectiveResolution === 'allow-session') {
        let memo = this.policySessionGrants.get(pending.scope!.client)
        if (!memo || memo.epoch !== this.policyEpoch) {
          memo = { epoch: this.policyEpoch, combinations: new Set() }
          this.policySessionGrants.set(pending.scope!.client, memo)
        }
        memo.combinations.add(JSON.stringify([...pending.request.policyCategories].sort()))
      }
      pending.resolveApproval(approved)
    } else this.respondToExtensionUi(pending.scope!.client, pending.extensionRequestId, { value: effectiveResolution })
    this.clearToolPermissionRequest(requestId, effectiveResolution !== 'deny')
    return policy
  }

  async resolveExtensionUiRequest(requestId: string, response: ExtensionUiResponse): Promise<void> {
    const extensionPending = this.pendingRequests.getExtensionUi(requestId)
    const providerPending = this.pendingRequests.getProviderAuthUi(requestId)
    const request = extensionPending?.request ?? providerPending?.request
    if (!request) throw new Error('交互请求已结束')
    if (!response || typeof response !== 'object') throw new Error('无效的交互响应')
    let resolvedResponse = response
    if ('customAnswer' in response) {
      if (Array.isArray(response) || Object.keys(response).length !== 1
        || !extensionPending || providerPending || request.source === 'provider-auth'
        || !supportsCustomQuestionAnswer(request) || typeof response.customAnswer !== 'string'
        || !response.customAnswer.trim() || response.customAnswer.length > 256_000) {
        throw new Error('无效的交互响应')
      }
      resolvedResponse = { value: encodeQuestionCustomAnswer(response.customAnswer) }
    } else {
      const cancelled = 'cancelled' in response && response.cancelled === true
      const hasValue = 'value' in response
        && typeof response.value === 'string'
        && response.value.length <= 256_000
      const valid = cancelled || (request.method === 'confirm'
        ? 'confirmed' in response && typeof response.confirmed === 'boolean'
        : request.method === 'select'
          ? hasValue && Boolean(request.options?.includes(response.value))
          : hasValue)
      if (!valid) throw new Error('无效的交互响应')
    }

    if (providerPending) {
      this.clearProviderAuthUiRequest(requestId)
      providerPending.resolve(response)
      return
    }

    const pending = extensionPending as PendingExtensionUi
    const backend = this.backendPool.get(pending.backendKey)
    if (!backend || !this.pendingScopeOwned(pending.scope, backend)) {
      this.clearExtensionUiRequest(requestId)
      throw new Error('发起请求的 Agent 会话已关闭')
    }
    // Ordinary cancellation/negative answers do not establish or clear a pause.
    // Timeout callbacks latch independently, before sending their cancellation.
    this.respondToExtensionUi(pending.scope!.client, pending.extensionRequestId, resolvedResponse)
    this.clearExtensionUiRequest(requestId)
  }

  private handleToolPermissionExtensionRequest(backend: BackendRecord, event: unknown): boolean {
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

    const scope = this.capturePendingScope(backend)
    // Silent checkpoint gate: create the run checkpoint before the first
    // write-capable tool executes, then release the tool immediately.
    if (request.title === RUN_CHECKPOINT_MARKER) {
      void this.ensureRunCheckpoint(backend)
        .catch((error: unknown) => {
          console.error('[pion] lazy checkpoint failed:', error)
        })
        .finally(() => {
          if (this.pendingScopeOwned(scope, backend)) {
            this.respondToExtensionUi(scope.client, request.id as string, { value: 'ready' })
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
      if (this.yoloSessions.has(backend.key)) {
        const computerUse = parsed.toolName === COMPUTER_USE_OBSERVE_TOOL || parsed.toolName === COMPUTER_USE_ACT_TOOL
        this.respondToExtensionUi(backend.client, request.id, { value: computerUse ? 'deny' : 'allow-once' })
        return true
      }
      const id = randomUUID()
      const createdAt = Date.now()
      const timeoutMs = Math.min(
        Math.max(typeof request.timeout === 'number' ? request.timeout : TOOL_PERMISSION_TIMEOUT_MS, 1_000),
        TOOL_PERMISSION_TIMEOUT_MS
      )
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
        timeoutAt: createdAt + timeoutMs
      }
      const timeout = setTimeout(() => {
        if (this.pendingRequests.getToolPermission(id)?.scope === scope && this.pendingScopeOwned(scope, backend)) {
          this.interruptOwnedTurn(backend, scope.runId)
        }
        this.clearToolPermissionRequest(id)
      }, timeoutMs + 250)
      this.pendingRequests.addToolPermission(id, {
        request: permissionRequest,
        backendKey: backend.key,
        extensionRequestId: request.id,
        scope,
        timeout
      })
      this.notifyToolPermissionRequested(permissionRequest)
      this.pushToolPermissionRequests()
    } catch (error) {
      console.error('[pion] invalid tool permission request:', error)
      this.interruptOwnedTurn(backend, scope.runId)
      this.respondToExtensionUi(backend.client, request.id, { value: 'deny' })
    }
    return true
  }

  private handleExtensionUiRequest(backend: BackendRecord, event: unknown): boolean {
    if (this.handleToolPermissionExtensionRequest(backend, event)) return true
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

    const scope = this.capturePendingScope(backend)
    const cancelInvalidRequest = (message: string): true => {
      this.interruptOwnedTurn(backend, scope.runId)
      console.error(`[pion] invalid extension UI request: ${message}`)
      try {
        this.respondToExtensionUi(backend.client, source.id as string, { cancelled: true })
      } catch (error) {
        console.error('[pion] failed to cancel invalid extension UI request:', error)
      }
      return true
    }
    if (typeof source.title !== 'string' || !source.title.trim()) {
      return cancelInvalidRequest('missing title')
    }

    const method = source.method as ExtensionUiRequest['method']
    const options = method === 'select' && Array.isArray(source.options)
      ? source.options.filter((option): option is string => typeof option === 'string' && option.trim().length > 0).slice(0, 20)
      : undefined
    if (method === 'select' && (!options || options.length === 0)) {
      return cancelInvalidRequest('select request has no options')
    }
    if (method === 'confirm' && typeof source.message !== 'string') {
      return cancelInvalidRequest('confirm request has no message')
    }

    const id = randomUUID()
    const createdAt = Date.now()
    const requestedTimeout = typeof source.timeout === 'number' && Number.isFinite(source.timeout)
      ? source.timeout
      : EXTENSION_UI_TIMEOUT_MS
    const questionStage = this.questionWaitStages?.get(backend)
    const question = questionStage && (method === 'select' || method === 'input')
      && this.pendingScopeOwned(questionStage.scope, backend) ? questionStage : undefined
    if (questionStage) this.questionWaitStages?.delete(backend)
    const timeoutMs = question ? question.timeoutMs
      : Math.min(Math.max(requestedTimeout, 1_000), EXTENSION_UI_TIMEOUT_MS)
    const request: ExtensionUiRequest = {
      id,
      cwd: backend.cwd,
      sessionPath: backend.sessionPath,
      method,
      title: source.title.trim().slice(0, 4_000),
      options,
      message: typeof source.message === 'string' ? source.message.slice(0, 8_000) : undefined,
      placeholder: typeof source.placeholder === 'string' ? source.placeholder.slice(0, 500) : undefined,
      prefill: typeof source.prefill === 'string' ? source.prefill.slice(0, 8_000) : undefined,
      createdAt,
      timeoutAt: timeoutMs === null ? null : createdAt + timeoutMs,
      ...(question ? { question: true } : {})
    }
    const timeout = timeoutMs === null ? undefined : setTimeout(() => {
      const pending = this.pendingRequests.getExtensionUi(id)
      if (!pending) return
      if (!this.pendingScopeOwned(pending.scope, backend)) {
        this.clearExtensionUiRequest(id)
        return
      }
      this.interruptOwnedTurn(backend, pending.scope?.runId)
      try {
        this.respondToExtensionUi(pending.scope!.client, pending.extensionRequestId, { cancelled: true })
      } catch (error) {
        console.error('[pion] failed to time out extension UI request:', error)
      }
      this.clearExtensionUiRequest(id)
    }, timeoutMs)
    this.pendingRequests.addExtensionUi(id, {
      request,
      backendKey: backend.key,
      extensionRequestId: source.id,
      scope,
      timeout
    })
    this.pushExtensionUiRequests()
    return true
  }

  async openModelProviderAuthUrl(value: string): Promise<void> {
    await this.providerAuthUi.openUrl(value)
  }

  cancelModelProviderAuth(): void {
    this.providerAuthUi.cancel(this.providerAuthOperation)
  }

  /** Reset checkpoint state at dispatch; the real checkpoint is created lazily
      when the first write-capable tool call fires (gated by the extension). */
  private resetRunCheckpoint(backend: BackendRecord): void {
    backend.checkpoint = undefined
    backend.checkpointStatus = undefined
    backend.checkpointRunId = undefined
    if (this.activeKey === backend.key) this.pushRunCheckpoint()
  }

  /** Create the run checkpoint on first write, at most once per run. */
  private ensureRunCheckpoint(backend: BackendRecord): Promise<void> {
    const runId = backend.activeRunId ?? backend.pendingRunIds.at(-1)
    if (backend.checkpoint && backend.checkpointRunId === runId) return Promise.resolve()
    if (backend.checkpointCreatePromise) return backend.checkpointCreatePromise
    const promise = (async (): Promise<void> => {
      await this.prepareRunCheckpoint(backend)
      backend.checkpointRunId = runId
      if (runId && backend.checkpoint) {
        const checkpoint = { ...backend.checkpoint, state: 'ready' as const }
        this.runStore.update(runId, (run) => {
          run.checkpoint = checkpoint
        })
      }
    })()
    backend.checkpointCreatePromise = promise
    const release = () => {
      if (backend.checkpointCreatePromise === promise) backend.checkpointCreatePromise = undefined
      this.scheduleCapabilityApplications()
    }
    void promise.then(release, release)
    return promise
  }

  private async prepareRunCheckpoint(backend: BackendRecord): Promise<void> {
    if (backend.checkpointRefreshPromise) await backend.checkpointRefreshPromise.catch(() => null)
    backend.checkpointRunId = undefined
    try {
      const checkpoint = await createGitRunCheckpoint(backend.cwd)
      backend.checkpoint = checkpoint
      backend.checkpointStatus = {
        id: checkpoint.id,
        cwd: checkpoint.cwd,
        createdAt: checkpoint.createdAt,
        state: 'ready',
        hasChanges: false,
        changedFileCount: 0
      }
    } catch (error) {
      backend.checkpoint = undefined
      backend.checkpointStatus = {
        id: randomUUID(),
        cwd: backend.cwd,
        createdAt: Date.now(),
        state: 'unavailable',
        hasChanges: false,
        changedFileCount: 0,
        error: error instanceof Error ? error.message : String(error)
      }
    }
    if (this.activeKey === backend.key) this.pushRunCheckpoint()
  }

  private refreshRunCheckpoint(backend: BackendRecord): Promise<RunCheckpointStatus | null> {
    if (backend.checkpointRefreshPromise) return backend.checkpointRefreshPromise
    const promise = (async (): Promise<RunCheckpointStatus | null> => {
      const checkpoint = backend.checkpoint
      const status = backend.checkpointStatus
      if (!checkpoint || !status || status.state !== 'ready') return status ?? null
      try {
        const inspection = await inspectGitRunCheckpoint(checkpoint)
        backend.checkpointStatus = { ...status, ...inspection, error: undefined }
      } catch (error) {
        backend.checkpointStatus = {
          ...status,
          state: 'unavailable',
          hasChanges: false,
          changedFileCount: 0,
          error: error instanceof Error ? error.message : String(error)
        }
      }
      if (this.activeKey === backend.key) this.pushRunCheckpoint()
      return backend.checkpointStatus
    })()
    backend.checkpointRefreshPromise = promise
    void promise.then(
      () => {
        if (backend.checkpointRefreshPromise === promise) backend.checkpointRefreshPromise = undefined
        this.scheduleCapabilityApplications()
      },
      () => {
        if (backend.checkpointRefreshPromise === promise) backend.checkpointRefreshPromise = undefined
        this.scheduleCapabilityApplications()
      }
    )
    return promise
  }

  async getRunCheckpoint(): Promise<RunCheckpointStatus | null> {
    const backend = this.getActiveBackend()
    if (!backend) return null
    const state = await backend.client.getState().catch(() => null)
    if (backend.checkpoint && !state?.isStreaming) return this.refreshRunCheckpoint(backend)
    return backend.checkpointStatus ?? null
  }

  async rollbackRunCheckpoint(): Promise<RunCheckpointStatus> {
    const backend = this.getActiveBackend()
    const checkpoint = backend?.checkpoint
    const status = backend?.checkpointStatus
    if (!backend || !checkpoint || !status) throw new Error('当前会话没有可恢复的运行检查点')
    if (status.state !== 'ready') {
      throw new Error(status.error || '当前运行检查点不可用')
    }
    const state = await backend.client.getState()
    if (state.isStreaming) throw new Error('Agent 运行期间不能恢复检查点，请先等待完成或中止运行')

    await rollbackGitRunCheckpoint(checkpoint)
    backend.checkpointStatus = {
      ...status,
      state: 'rolled-back',
      hasChanges: false,
      changedFileCount: 0,
      error: undefined
    }
    if (backend.checkpointRunId) {
      this.runStore.update(backend.checkpointRunId, (run) => {
        if (run.checkpoint) run.checkpoint.state = 'rolled-back'
      })
    }
    this.pushRunCheckpoint()
    return backend.checkpointStatus
  }

  getProjectTrust(cwd: string): ProjectTrustInfo {
    const normalizedCwd = resolve(cwd)
    try {
      const requiresTrust = hasTrustRequiringProjectResources(normalizedCwd)
      if (!requiresTrust) {
        return {
          cwd: normalizedCwd,
          requiresTrust: false,
          decision: 'trusted',
          source: 'not-required'
        }
      }

      const entry = this.trustStore().getEntry(normalizedCwd)
      if (entry) {
        return {
          cwd: normalizedCwd,
          requiresTrust: true,
          decision: entry.decision ? 'trusted' : 'untrusted',
          source: resolve(entry.path) === normalizedCwd ? 'saved' : 'inherited',
          decisionPath: entry.path
        }
      }

      const settings = SettingsManager.create(normalizedCwd, this.sdkPaths().agentDir, {
        projectTrusted: false
      })
      const fallback = settings.getDefaultProjectTrust()
      return {
        cwd: normalizedCwd,
        requiresTrust: true,
        decision: fallback === 'always'
          ? 'trusted'
          : fallback === 'never'
            ? 'untrusted'
            : 'ask',
        source: 'default'
      }
    } catch (error) {
      return {
        cwd: normalizedCwd,
        requiresTrust: true,
        decision: 'ask',
        source: 'default',
        error: error instanceof Error ? error.message : String(error)
      }
    }
  }

  async setProjectTrust(cwd: string, decision: boolean | null): Promise<ProjectTrustInfo> {
    this.assertHistoryAvailable()
    if (decision !== true && decision !== false && decision !== null) {
      throw new Error('无效的项目信任设置')
    }
    const normalizedCwd = resolve(cwd)
    const affected = [...this.backendPool.values()]
      .filter((backend) => resolve(backend.cwd) === normalizedCwd)
    for (const backend of affected) {
      if (backend.capability?.quarantined) throw new Error('能力应用收尾未知，未重建项目信任后端')
      const state = await backend.client.getState()
      if (state.isStreaming) throw new Error('项目中仍有 Agent 正在运行，请先等待完成或中止运行')
    }

    const active = this.activeCwd ? resolve(this.activeCwd) === normalizedCwd : false
    const activeSessionPath = active ? this.activeSessionPath : undefined
    const activeBackend = active ? this.getActiveBackend() : null
    const desiredMode = activeBackend ? this.desiredModes.get(activeBackend.key) : undefined

    this.trustStore().set(normalizedCwd, decision)
    for (const backend of affected) await this.stopBackend(backend.key)

    const trust = this.getProjectTrust(normalizedCwd)
    if (active) {
      this.activeCwd = normalizedCwd
      this.activeSessionPath = activeSessionPath
      this.activeKey = activeSessionPath ?? this.newSessionKey(normalizedCwd)
      if (desiredMode) this.desiredModes.set(this.activeKey, desiredMode)
      this.setStatus({ phase: 'ready', error: undefined, cwd: normalizedCwd })
      this.pushRunCheckpoint()
      if (trust.decision !== 'ask') {
        void this.ensureActiveBackend()
          .then(() => this.pushSessionInfo())
          .catch(() => {
            // ensureActiveBackend already publishes the active startup error
          })
      } else {
        void this.pushSessionInfo()
      }
    }
    return trust
  }

  private createRun(
    backend: BackendRecord,
    state: {
      sessionId?: string
      model?: { provider?: string; id?: string; contextWindow?: number }
    } | null,
    message: string,
    images: ImageContent[],
    kind: RunOperation['kind'],
    initialState: Extract<RunOperationState, 'queued' | 'dispatching'>
  ): RunOperation {
    const run = this.runStore.create({
      id: randomUUID(),
      cwd: resolve(backend.cwd),
      sessionPath: backend.sessionPath ? resolve(backend.sessionPath) : undefined,
      sessionId: state?.sessionId,
      usageBackendId: backend.usageBackendId ??= randomUUID(),
      kind,
      state: initialState,
      createdAt: Date.now(),
      provider: state?.model?.provider,
      modelId: state?.model?.id,
      contextWindow: state?.model?.contextWindow,
      prompt: { message, images },
      promptPreview: promptPreview(message),
      // Checkpoints are created lazily at the first write-capable tool call
      // and bound to the run by ensureRunCheckpoint.
      checkpoint: undefined,
      usage: { ...EMPTY_TOKEN_USAGE },
      tools: [],
      compactions: [],
      revision: 0
    })
    if (initialState === 'dispatching') {
      // RpcClient.prompt resolves on acceptance, which may precede
      // agent_start. Reserve the backend during that dispatch gap so
      // a second Enter cannot start a concurrent prompt.
      backend.busy = true
    }
    if (initialState === 'queued') backend.pendingRunIds.push(run.id)
    else backend.activeRunId = run.id
    return run
  }

  /** Reset stale checkpoint state when a queued run is dispatched; the real
      checkpoint is created lazily at the first write-capable tool call. */
  private prepareQueuedRunForDispatch(backend: BackendRecord, runId: string): void {
    const queued = this.runStore.get(runId)
    if (!queued || queued.state !== 'queued' || this.hasRunDispatchEvidence(queued)) {
      throw new Error('该消息已开始派发，不能作为未发送消息重发')
    }
    this.resetRunCheckpoint(backend)
    this.runStore.update(runId, (run) => {
      run.state = 'dispatching'
      run.usageBackendId = backend.usageBackendId ??= randomUUID()
      run.dispatchedAt = undefined
      run.agentStartedAt = undefined
      run.agentEndedAt = undefined
      run.settledAt = undefined
      run.interruptedAt = undefined
      run.stopReason = undefined
      run.error = undefined
      run.checkpoint = undefined
    })
  }

  private updateRunSession(backend: BackendRecord, sessionPath: string, sessionId?: string): void {
    const ids = [
      backend.activeRunId,
      ...backend.pendingRunIds,
      ...(backend.companionRunIds ?? []),
      ...(backend.localFollowUps ?? []).map((item) => item.runId)
    ]
    for (const id of ids) {
      if (!id) continue
      this.runStore.update(id, (run) => {
        run.sessionPath = resolve(sessionPath)
        if (sessionId) run.sessionId = sessionId
      })
    }
  }

  private trackNestedToolUsage(backend: BackendRecord, event: unknown, type: string, parentId: string): void {
    if (this.backendPool.get(backend.key) !== backend) return
    const tool = event as { toolCallId?: unknown; toolName?: unknown; isError?: unknown; result?: { usage?: unknown; isError?: unknown } }
    if (typeof tool.toolCallId !== 'string' || !tool.toolCallId
      || typeof tool.toolName !== 'string') return
    const receipts = backend.nativeToolReceipts
    if (!receipts) return
    if (type === 'tool_execution_start') {
      if (receipts.has(tool.toolCallId) || !this.prepareToolReceipt(backend, tool.toolCallId) || receipts.size >= 512) return
      const parent = receipts.get(parentId)
      const root = parent && receipts.get(parent.rootId)
      if (!parent || !root || parent.state !== 'running' || root.state !== 'running') return
      const source = this.runStore.get(parent.runId)
      if (!backend.usageBackendId || parent.backendId !== backend.usageBackendId
        || root.backendId !== backend.usageBackendId || source?.usageBackendId !== backend.usageBackendId) return
      receipts.set(tool.toolCallId, { runId: parent.runId, backendId: parent.backendId, parentId,
        rootId: parent.rootId, name: tool.toolName, state: 'running', usageConsumed: false })
      return
    }
    if (type !== 'tool_execution_end') return
    const receipt = receipts.get(tool.toolCallId)
    if (!receipt || receipt.parentId !== parentId || receipt.name !== tool.toolName
      || receipt.state === 'ended' || receipt.usageConsumed) return
    receipt.state = 'ended'
    receipt.usageConsumed = true
    const source = this.runStore.get(receipt.runId)
    if (!backend.usageBackendId || receipt.backendId !== backend.usageBackendId
      || source?.usageBackendId !== backend.usageBackendId) return
    if (backend.activeRunId === receipt.runId && (tool.isError === true || tool.result?.isError === true)) {
      this.interruptOwnedTurn(backend, receipt.runId)
    }
    // SDK 1.0.4 codemode only aggregates models.* usage, not executeTool's
    // child sessions. Only known independent child/codemode usage is charged.
    // This finite run window is neither context occupancy nor a full bill.
    if (receipt.name !== 'pion_subagents' && receipt.name !== 'codemode') return
    const usage = normalizeTokenUsage(tool.result?.usage)
    if (usage) this.runStore.update(receipt.runId, (run) => {
      if (run.usageBackendId === backend.usageBackendId) run.usage = addTokenUsage(run.usage, usage)
    })
  }

  private trackBackendEvent(backend: BackendRecord, event: unknown, type: string | undefined): void {
    if (!type) return
    const parentToolCallId = (event as { parentToolCallId?: unknown }).parentToolCallId
    if (typeof parentToolCallId === 'string' && parentToolCallId.length > 0) {
      this.trackNestedToolUsage(backend, event, type, parentToolCallId)
      return
    }
    if (type === 'entry_appended') {
      this.recordComputerUseScreenshotEntry(backend, event)
      this.runStore.recordUsageEntry({ cwd: backend.cwd, sessionPath: backend.sessionPath, backendId: backend.usageBackendId }, event)
      return
    }
    if (type === 'agent_start') {
      // Local queued messages are not dispatched by Pi. dispatchPrompt reserves
      // the precise ledger ID before writing the RPC command.
      if (!backend.activeRunId) return
      this.runStore.update(backend.activeRunId, (run) => {
        run.state = 'running'
        run.agentStartedAt ??= Date.now()
        run.interruptedAt = undefined
        run.error = undefined
      })
      return
    }

    // Manual compaction can happen after the run has settled. Invalidate the
    // displayed session's latest usage, never another project's latest run.
    // A root final belongs only to its captured start, even after settlement.
    // Timing rows are a prunable display window, not proof of once-only billing.
    const finalTool = type === 'tool_execution_end'
      ? event as { toolCallId?: unknown; toolName?: unknown }
      : undefined
    const finalReceipt = typeof finalTool?.toolCallId === 'string'
      ? backend.nativeToolReceipts?.get(finalTool.toolCallId)
      : undefined
    if (finalTool && (this.backendPool.get(backend.key) !== backend || !finalReceipt
      || finalReceipt.parentId || finalReceipt.name !== finalTool.toolName
      || finalReceipt.state !== 'running' || finalReceipt.usageConsumed
      || finalReceipt.backendId !== backend.usageBackendId)) return
    const runId = finalTool ? finalReceipt?.runId : backend.activeRunId ?? (type === 'compaction_end' && backend.sessionPath
      ? this.runStore.list({ sessionPath: backend.sessionPath, cwd: backend.cwd, limit: 1 })[0]?.id
      : undefined)
    if (!runId) return
    const now = Date.now()

    if (type === 'message_update') {
      const usage = normalizeTokenUsage((event as { usage?: unknown }).usage)
      if (!usage) return
      this.runStore.update(runId, (run) => {
        run.liveUsage = usage
        const contextTokens = usage.input + usage.cacheRead + usage.cacheWrite
        if (contextTokens <= 0) return
        run.contextUsagePending = false
        run.contextTokens = contextTokens
        run.contextPressure = run.contextWindow && run.contextWindow > 0
          ? contextTokens / run.contextWindow
          : undefined
      })
      return
    }

    if (type === 'message_end') {
      const message = (event as { message?: Record<string, unknown> }).message
      if (message?.role !== 'assistant') return
      const usage = normalizeTokenUsage(message.usage)
      if (!usage) return
      this.runStore.update(runId, (run) => {
        run.usage = addTokenUsage(run.usage, usage)
        run.liveUsage = undefined
        const contextTokens = usage.input + usage.cacheRead + usage.cacheWrite
        if (contextTokens <= 0) return
        run.contextUsagePending = false
        run.contextTokens = contextTokens
        run.contextPressure = run.contextWindow && run.contextWindow > 0
          ? contextTokens / run.contextWindow
          : undefined
      })
      return
    }

    if (type === 'tool_execution_start') {
      const tool = event as { toolCallId?: unknown; toolName?: unknown }
      if (typeof tool.toolCallId !== 'string' || !tool.toolCallId || typeof tool.toolName !== 'string'
        || this.backendPool.get(backend.key) !== backend) return
      // Completed objects may be reclaimed only after their IDs are archived.
      // Replay/late input stays rejected even after timing rows are evicted.
      const receipts = backend.nativeToolReceipts ??= new Map()
      const previous = receipts.get(tool.toolCallId)
      if (previous && (previous.runId !== runId || previous.backendId !== backend.usageBackendId
        || previous.name !== tool.toolName || previous.parentId || previous.state === 'ended')) return
      if (!previous && !this.prepareToolReceipt(backend, tool.toolCallId)) return
      this.runStore.update(runId, (run) => {
        if (tool.toolCallId && !receipts.has(tool.toolCallId as string) && receipts.size < 512
          && backend.usageBackendId && run.usageBackendId === backend.usageBackendId) {
          const computerUseSource = (tool.toolName === COMPUTER_USE_OBSERVE_TOOL || tool.toolName === COMPUTER_USE_ACT_TOOL)
            ? this.computerUseSource(backend, event, tool.toolCallId as string) : undefined
          receipts.set(tool.toolCallId as string, { runId, backendId: backend.usageBackendId, rootId: tool.toolCallId as string,
            name: tool.toolName as string, state: 'running', usageConsumed: false, ...(computerUseSource ? { computerUseSource } : {}) })
        }
        const existing = run.tools.find((candidate) => candidate.toolCallId === tool.toolCallId)
        if (existing) {
          existing.name = tool.toolName as string
          existing.state = 'running'
          existing.startedAt = now
          existing.endedAt = undefined
          existing.durationMs = undefined
          return
        }
        run.tools.push({
          toolCallId: tool.toolCallId as string,
          name: tool.toolName as string,
          state: 'running',
          startedAt: now
        })
        if (run.tools.length > 80) run.tools.splice(0, run.tools.length - 80)
      })
      return
    }

    if (type === 'tool_execution_end') {
      const tool = event as { toolCallId?: unknown; toolName?: unknown; isError?: unknown; result?: { usage?: unknown } }
      if (typeof tool.toolCallId !== 'string') return
      // Missing/pruned source runs must never be reconstructed or reassigned.
      if (!finalReceipt) return
      finalReceipt.state = 'ended'
      finalReceipt.usageConsumed = true
      if (backend.activeRunId === runId && this.runStore.get(runId)?.usageBackendId === finalReceipt.backendId
        && (tool.isError === true || (tool.result as { isError?: unknown } | undefined)?.isError === true)) {
        this.interruptOwnedTurn(backend, runId)
      }
      if (!backend.usageBackendId
        || this.runStore.get(runId)?.usageBackendId !== finalReceipt.backendId) return
      this.runStore.update(runId, (run) => {
        if (run.usageBackendId !== finalReceipt.backendId) return
        let timing = run.tools.find((candidate) => candidate.toolCallId === tool.toolCallId)
        if (!timing) {
          timing = {
            toolCallId: tool.toolCallId as string,
            name: typeof tool.toolName === 'string' ? tool.toolName : 'unknown',
            state: 'running',
            startedAt: now
          }
          run.tools.push(timing)
          if (run.tools.length > 80) run.tools.splice(0, run.tools.length - 80)
        }
        // Codemode's SDK final usage aggregates its models.* calls; subagents
        // reports child usage. Charged failures count too, not progress/nested rows.
        // This finite run window is not the complete SDK session usage ledger.
        if (tool.toolName === 'pion_subagents' || tool.toolName === 'codemode') {
          const usage = normalizeTokenUsage(tool.result?.usage)
          if (usage) run.usage = addTokenUsage(run.usage, usage)
        }
        timing.state = tool.isError ? 'failed' : 'completed'
        timing.isError = Boolean(tool.isError)
        timing.endedAt = now
        timing.durationMs = Math.max(0, now - timing.startedAt)
      })
      return
    }

    if (type === 'compaction_end') {
      const compaction = event as {
        reason?: unknown
        aborted?: unknown
        willRetry?: unknown
        errorMessage?: unknown
      }
      this.runStore.update(runId, (run) => {
        const error = typeof compaction.errorMessage === 'string' ? compaction.errorMessage : undefined
        if (!compaction.aborted && !error) {
          // RPC supplies no post-compaction token count. Do not reuse the
          // pre-compaction request usage or present an invented 0% value.
          run.contextTokens = undefined
          run.contextPressure = undefined
          run.contextUsagePending = true
          run.liveUsage = undefined
        }
        run.compactions.push({
          id: randomUUID(),
          reason: typeof compaction.reason === 'string' ? compaction.reason : 'unknown',
          state: compaction.aborted ? 'aborted' : error ? 'failed' : 'completed',
          endedAt: now,
          willRetry: Boolean(compaction.willRetry),
          error
        })
        if (compaction.reason !== 'manual' && (compaction.aborted || error)) {
          run.error = error ?? '自动上下文压缩已中止，运行未继续。'
        }
      })
      return
    }

    if (type === 'agent_end') {
      const end = event as { messages?: Array<Record<string, unknown>>; willRetry?: boolean }
      if (end.willRetry) return
      const assistant = [...(end.messages ?? [])].reverse().find((message) => message.role === 'assistant')
      const stopReason = typeof assistant?.stopReason === 'string' ? assistant.stopReason : undefined
      this.runStore.update(runId, (run) => {
        run.state = 'ending'
        run.agentEndedAt = now
        run.stopReason = stopReason
        if (typeof assistant?.errorMessage === 'string') run.error = assistant.errorMessage
      })
      return
    }

    if (type === 'agent_settled') {
      const terminal = backend.completionState ?? 'interrupted'
      const completed = this.runStore.update(runId, (run) => {
        run.state = terminal
        if (terminal === 'interrupted') run.interruptedAt = now
        run.settledAt = now
        run.liveUsage = undefined
        run.tools = run.tools.map((tool) => tool.state === 'running'
          ? { ...tool, state: 'interrupted', endedAt: now, durationMs: Math.max(0, now - tool.startedAt) }
          : tool)
      })
      backend.activeRunId = undefined
      if (terminal === 'completed' && completed) {
        const refreshPromise = this.refreshRunCheckpoint(backend)
        const previousCompletion = backend.runCompletionPromise
        const ownCompletion = refreshPromise.then(
          () => undefined,
          (error) => {
            console.error('[pion] run checkpoint refresh failed:', error)
          }
        ).then(async () => {
          for (const listener of this.runCompletedListeners) {
            try {
              await listener(completed)
            } catch (error) {
              console.error('[pion] run completion listener failed:', error)
            }
          }
        })
        const completionPromise = previousCompletion
          ? Promise.allSettled([previousCompletion, ownCompletion]).then(() => undefined)
          : ownCompletion
        backend.runCompletionPromise = completionPromise
        this.pushRunningSessionPaths()
      }
    }
  }

  private queuedPromptWasPersisted(run: RunOperation): boolean {
    if (!run.sessionPath || run.prompt.message.trim() === '') return false
    try {
      const manager = this.openSessionManager(run.sessionPath)
      return manager.getEntries().some((entry) => {
        if (entry.type !== 'message' || entry.message.role !== 'user') return false
        const timestamp = Date.parse(entry.timestamp)
        return messageText(entry.message as unknown as WireMessage) === run.prompt.message
          && (!Number.isFinite(timestamp) || timestamp >= run.createdAt - 2_000)
      })
    } catch {
      return false
    }
  }

  async getRunRecoveryCandidates(query: RunTelemetryQuery = {}): Promise<RunRecoveryCandidate[]> {
    const runs = this.runStore.list({ ...query, limit: Math.max(query.limit ?? 50, 50) })
    const candidates: RunRecoveryCandidate[] = []
    for (let run of runs) {
      if (run.state === 'queued' && this.queuedPromptWasPersisted(run)) {
        run = this.runStore.update(run.id, (current) => {
          current.state = 'interrupted'
          current.interruptedAt = Date.now()
          current.error = '排队消息已出现在会话记录中；为避免重复执行，只能作为安全续接运行继续。'
        }) ?? run
      }
      // Queued runs restore into the live queue on session activation; they
      // are not recovery candidates.
      if (run.state !== 'interrupted' && run.state !== 'failed' && run.state !== 'aborted') continue
      candidates.push({
        run,
        reason: 'interrupted-run',
        canResume: true,
        canRestoreCheckpoint: run.checkpoint?.state === 'ready',
        note: '上一轮可能已执行部分工具。续接会先要求 Agent 检查当前工作区，且不会重放旧工具调用。'
      })
    }
    return candidates
  }

  async discardRunRecovery(runId: string): Promise<RunOperation> {
    const run = this.runStore.get(runId)
    if (!run || (run.state !== 'interrupted' && !(run.state === 'queued' && run.interruptedAt !== undefined))) {
      throw new Error('这条运行记录已不再等待恢复')
    }
    const updated = this.runStore.update(runId, (current) => {
      current.state = 'discarded'
      current.settledAt ??= Date.now()
      current.stopReason = 'recovery-discarded'
    })
    if (!updated) throw new Error('运行记录不存在')
    for (const backend of this.backendPool.values()) {
      backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== runId)
      backend.localFollowUps = backend.localFollowUps?.filter((item) => item.runId !== runId)
      backend.companionRunIds = backend.companionRunIds?.filter((id) => id !== runId)
      if (backend.activeRunId === runId) backend.activeRunId = undefined
      this.pushQueueSnapshot(backend)
    }
    return updated
  }

  async resumeRun(runId: string): Promise<RunOperation> {
    let source = this.runStore.get(runId)
    if (!source || (source.state !== 'interrupted' && !(source.state === 'queued' && source.interruptedAt !== undefined)
      && source.state !== 'failed' && source.state !== 'aborted')) {
      throw new Error('这条运行记录已不再等待恢复')
    }
    if (source.state === 'queued' && this.queuedPromptWasPersisted(source)) {
      source = this.runStore.update(runId, (current) => {
        current.state = 'interrupted'
        current.interruptedAt = Date.now()
      }) ?? source
    }

    if (source.sessionPath) {
      const target = resolve(source.sessionPath)
      if (this.activeSessionPath !== target) {
        const result = await this.switchSession(target)
        if (result.cancelled) throw new Error('无法切换到待恢复的会话')
      }
    } else if (resolve(this.activeCwd ?? '') !== resolve(source.cwd)) {
      await this.start(source.cwd)
    }

    const backend = await this.ensureActiveBackend()
    if (resolve(backend.cwd) !== resolve(source.cwd)) throw new Error('待恢复运行不属于当前工作区')
    const lease = this.reserveDispatch(backend)
    const state = await backend.client.getState()
    this.assertDispatchLease(lease)
    this.assertHistoryAvailable()
    if (state.isStreaming || state.isCompacting || backend.busy || backend.compacting) {
      throw new Error('当前会话仍在运行，请完成或中止后再恢复')
    }

    backend.busy = true
    let run: RunOperation | undefined
    try {
      this.resetRunCheckpoint(backend)
      await this.applyDesiredMode(backend, lease)
      this.assertDispatchLease(lease)
      const interrupted = source.state !== 'queued'
      const message = interrupted
        ? [
            '请安全地续接一轮被中断的任务。',
            `原始任务：${source.prompt.message || '（仅包含图像附件）'}`,
            '上一轮可能已经修改文件或执行工具。请先检查会话记录、git status 和当前文件，不要重复不可逆或外部副作用操作；然后从尚未完成的部分继续，并在结束前验证结果。'
          ].join('\n\n')
        : source.prompt.message
      run = this.createRun(
        backend,
        state,
        message,
        source.prompt.images,
        'recovery',
        'dispatching'
      )
      this.runStore.update(run.id, (current) => {
        current.recoveredFromRunId = source.id
      })
      const client = backend.client
      await this.dispatchPrompt(backend, run.id, message, source.prompt.images, lease)
      const accepted = this.runStore.get(run.id)
      if (!this.backendStillOwned(backend) || backend.client !== client || !accepted
        || accepted.state === 'discarded' || accepted.state === 'failed' || accepted.state === 'aborted'
        || accepted.state === 'interrupted') throw new Error('续接未被当前 Agent 接受')
      this.runStore.update(source.id, (current) => {
        current.state = 'discarded'
        current.settledAt ??= Date.now()
        current.stopReason = 'resumed-as-new-run'
      })
      await this.syncBackendSession(backend)
      return this.runStore.get(run.id) ?? run
    } catch (error) {
      this.recoverPromptFailure(backend, lease, run, error)
      throw error
    }
  }

  async restoreRecoveredCheckpoint(runId: string): Promise<RunCheckpointStatus> {
    const run = this.runStore.get(runId)
    const checkpoint = run?.checkpoint
    if (!run || !checkpoint || checkpoint.state !== 'ready') {
      throw new Error('这条运行没有可恢复的持久化检查点')
    }
    const busy = [...this.backendPool.values()].some((backend) => (
      resolve(backend.cwd) === resolve(checkpoint.cwd) && backend.busy
    ))
    if (busy) throw new Error('项目中仍有 Agent 正在运行，请先等待完成或中止运行')
    try {
      await rollbackGitRunCheckpoint(checkpoint)
      this.runStore.update(runId, (current) => {
        if (current.checkpoint) current.checkpoint.state = 'rolled-back'
      })
      return {
        id: checkpoint.id,
        cwd: checkpoint.cwd,
        createdAt: checkpoint.createdAt,
        state: 'rolled-back',
        hasChanges: false,
        changedFileCount: 0
      }
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error)
      this.runStore.update(runId, (current) => {
        if (current.checkpoint) {
          current.checkpoint.state = 'unavailable'
          current.checkpoint.error = message
        }
      })
      throw error
    }
  }

  // ---------------------------------------------------------------- lifecycle

  /** Select a workspace; an individual session backend loads when selected. */
  async start(cwd: string): Promise<void> {
    this.assertHistoryAvailable()
    this.stopping = false
    this.revokeComputerUseAgent()
    this.sessionSelectionGeneration += 1
    const normalizedCwd = resolve(cwd)
    if (this.activeCwd === normalizedCwd && this.activeKey) {
      this.setActiveBackendStatus()
      await this.pushSessionInfo()
      return
    }
    this.activeCwd = normalizedCwd
    this.activeSessionPath = undefined
    this.activeKey = this.newSessionKey(normalizedCwd)
    this.setStatus({ phase: 'ready', error: undefined, cwd: normalizedCwd })
    this.pushRunCheckpoint()
    void this.pushSessionInfo()
  }

  /** pi derives the session bucket from the cwd the same way; keep in sync. */
  private sessionDirFor(cwd: string): string {
    const safePath = `--${resolve(cwd).replace(/^[/\\]/, '').replace(/[/\\:]/g, '-')}--`
    return join(this.sdkPaths().sessions, safePath)
  }

  /**
   * Migrate the active session to another project: move the session file into
   * the target project's bucket, rewrite its header cwd, then activate it.
   * Unsaved sessions have no file to move and just switch the project.
   */
  async migrateSessionToProject(targetCwd: string,
    nativeIntent?: import('../../shared/desktop-protocol/native-p4-sessions').NativeP4SessionCoreHooks
  ): Promise<string | null> {
    if (nativeIntent) return this.mutateNativeSessionFile('migrate', nativeIntent, targetCwd)
    this.assertHistoryAvailable()
    if (this.backendPool.pendingStartCount > 0 || this.sessionOperationsInFlight > 1
      || this.providerMutationInFlight || this.newSessionInFlight) {
      throw new Error('会话仍在初始化或处理操作，请稍后迁移')
    }
    const target = resolve(targetCwd)
    const fromCwd = this.activeCwd
    const backend = this.getActiveBackend()
    this.assertSessionNotQuarantined(this.activeSessionPath ?? backend?.sessionPath)
    if (backend?.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Pion 后再使用此会话')
    if (!fromCwd || resolve(fromCwd) === target) return this.activeSessionPath ?? null
    const generation = this.sessionSelectionGeneration
    const key = this.activeKey
    const client = backend?.client
    const originalPath = this.activeSessionPath ?? backend?.sessionPath
    const assertOwner = () => {
      if (this.stopping || generation !== this.sessionSelectionGeneration || key !== this.activeKey
        || this.activeCwd !== fromCwd || (backend && backend.client !== client)) {
        throw new Error('会话已切换，未继续迁移')
      }
    }
    this.sessionMigrationInFlight = true
    let holdsGate = true
    let migrationSourcePath = originalPath
    let stopped = false
    let stopAttempted = false
    let published: string | undefined
    let staged: string | undefined
    let sourceRemoved = false
    try {
      const state = backend ? (await backend.startPromise, await backend.client.getState()) : null
      assertOwner()
      if (backend && (state?.isStreaming || state?.isCompacting || state?.pendingMessageCount
        || backend.busy || backend.compacting || backend.localQueueDispatching
        || (backend.localFollowUps?.length ?? 0) > 0 || backend.runCompletionPromise
        || backend.controlDispatchPromises?.size
        || this.dispatchLifecycle(backend).token || backend.historyMutation)) {
        throw new Error('当前会话正在运行，请等待完成或中止后再迁移项目')
      }
      const sessionPath = originalPath ?? state?.sessionFile
      migrationSourcePath = sessionPath
      let content: string | undefined
      if (sessionPath) {
        this.assertSessionNotQuarantined(sessionPath)
        try { content = await readFile(sessionPath, 'utf8') }
        catch (error) {
          if ((error as NodeJS.ErrnoException).code !== 'ENOENT' || !state || state.messageCount !== 0
            || state.pendingMessageCount !== 0) throw error
        }
        assertOwner()
      } else if (state && state.messageCount !== 0) {
        throw new Error('会话尚未保存，不能丢弃已有消息进行迁移')
      }
      if (content === undefined) {
        // SDK allocates sessionFile before an empty session has a disk file.
        // Explicit migration must prepare the target, unlike lazy workspace selection.
        this.sessionMigrationInFlight = false
        holdsGate = false
        await this.start(target)
        if (this.activeCwd !== target || this.sessionSelectionGeneration !== generation + 1) {
          throw new Error('会话已切换，未启动迁移目标')
        }
        const targetGeneration = this.sessionSelectionGeneration
        const targetKey = this.activeKey
        const targetBackend = await this.ensureActiveBackend()
        const assertTarget = () => {
          if (targetGeneration !== this.sessionSelectionGeneration || targetKey !== this.activeKey
            || this.activeCwd !== target || this.getActiveBackend() !== targetBackend) {
            throw new Error('会话已切换，未更新迁移目标')
          }
        }
        assertTarget()
        if (state?.model) {
          await targetBackend.client.setModel(state.model.provider, state.model.id)
          assertTarget()
        }
        await this.syncBackendSession(targetBackend)
        assertTarget()
        await this.pushSessionInfo()
        return null
      }
      const source = resolve(sessionPath!)
      const targetDir = this.sessionDirFor(target)
      const targetPath = join(targetDir, basename(source))
      if (targetPath === source) throw new Error('项目会话目录编码冲突，未迁移')
      this.assertSessionNotQuarantined(targetPath)
      if ([...this.backendPool.values()].some((other) => other !== backend
        && other.sessionPath && [source, targetPath].includes(resolve(other.sessionPath)))) {
        throw new Error('会话路径仍由其他后端占用，未迁移')
      }
      if (await pathExists(targetPath)) throw new Error('目标已存在同名会话，未覆盖')
      assertOwner()
      if (backend) {
        backend.historyMutation = true
        this.computerUseAgent?.recheck()
        backend.busy = true
        stopAttempted = true
        this.markSubagentBackendGone(backend, false)
        await this.stopHistoryWriter(backend)
        stopped = true
        assertOwner()
        this.clearBackendToolPermissionRequests(backend.key)
        this.clearBackendExtensionUiRequests(backend.key)
        this.backendPool.delete(backend.key)
        this.backendKeysBySessionPath.delete(source)
        // Read the final history only after the old writer's real exit.
        content = await readFile(source, 'utf8')
        assertOwner()
      }
      // Preserve the source alias and receipts before migration can remove it.
      await this.usageLedger?.captureSession(source)
      assertOwner()
      const lines = content.split('\n')
      const header = JSON.parse(lines[0]) as { type?: string; cwd?: string }
      if (header.type !== 'session' || !header.cwd || resolve(header.cwd) !== resolve(fromCwd)) {
        throw new Error('会话归属已变化，未迁移')
      }
      header.cwd = target
      lines[0] = JSON.stringify(header)
      await mkdir(targetDir, { recursive: true })
      assertOwner()
      staged = join(targetDir, `.${basename(source)}.${randomUUID()}.tmp`)
      await writeFile(staged, lines.join('\n'), { encoding: 'utf8', flag: 'wx' })
      assertOwner()
      await link(staged, targetPath) // Atomic no-replace publication; never overwrite a target.
      published = targetPath
      await this.usageLedger?.captureSession(targetPath)
      assertOwner()
      await unlink(staged)
      staged = undefined
      assertOwner()
      const preference = this.sessionModelPreferences?.getSessionModel(source)
      if (preference) await this.sessionModelPreferences!.setSessionModel(targetPath, preference)
      assertOwner()
      await unlink(source)
      sourceRemoved = true
      this.forgetRemovedSessionSource(source)
      this.sessionListCache?.invalidate(fromCwd)
      this.sessionListCache?.invalidate(target)
      this.sessionManagers.delete(targetPath)
      this.sessionManagerSignatures.delete(targetPath)
      assertOwner()
      this.sessionMigrationInFlight = false
      holdsGate = false
      const activated = await this.switchSession(targetPath)
      if (activated.cancelled) throw new Error('迁移后选择已变化')
      await this.refreshSidebarSessions()
      return targetPath
    } catch (error) {
      if (backend && stopAttempted && !stopped) {
        this.quarantineBackendStop(backend, [migrationSourcePath])
        throw new Error('无法确认旧 Agent 已退出，未迁移；请重启 Pion 后再试。')
      }
      if (stopped && generation === this.sessionSelectionGeneration && key === this.activeKey) {
        this.setStatus({ phase: 'error', cwd: fromCwd, error: '迁移未完成，原 Agent 已退出；请重新选择可用会话。' })
      }
      if (published) throw new Error(`会话已保存到 ${published}；${sourceRemoved ? '源文件已移除' : '源文件仍保留'}${staged ? `，临时文件：${staged}` : ''}，迁移后续步骤未完成：${String(error)}`)
      if (staged) throw new Error(`迁移未发布目标，源文件仍保留；临时文件可能保留在 ${staged}：${String(error)}`)
      throw error
    } finally {
      if (holdsGate) this.sessionMigrationInFlight = false
      if (backend && stopAttempted) {
        backend.historyMutation = false
        backend.busy = false
      }
    }
  }

  private newSessionKey(cwd: string): string {
    return `new:${resolve(cwd)}:${randomUUID()}`
  }

  private async backendArgs(cwd: string, sessionPath?: string): Promise<string[]> {
    const [nativePlanModeExtensionPath, nativeTaskExtensionPath, permissionExtensionPath] = await Promise.all([
      ensureNativePlanModeExtension(this.hostUserData()),
      ensureNativeTaskExtension(this.hostUserData()),
      this.toolPermissionStore.ensureExtension()
    ])
    const trust = this.getProjectTrust(cwd)
    if (trust.decision === 'ask') {
      throw new Error('此项目包含本地 Pi 配置或扩展，请先选择是否信任项目')
    }
    return [
      trust.decision === 'trusted' ? '--approve' : '--no-approve',
      '--extension', nativePlanModeExtensionPath,
      '--extension', nativeTaskExtensionPath,
      '--extension', permissionExtensionPath,
      ...(sessionPath ? ['--session', sessionPath] : [])
    ]
  }

  private setActiveBackendStatus(): void {
    const backend = this.getActiveBackend()
    if (!backend) {
      this.setStatus({ phase: 'ready', error: undefined, cwd: this.activeCwd })
      return
    }
    this.setStatus({
      phase: backend.phase,
      error: backend.phase === 'error' ? this.status.error : backend.capability?.error,
      cwd: backend.cwd
    })
  }

  private rememberQueueAdmissionError(backend: BackendRecord, runId: string): void {
    const run = this.runStore.get(runId)
    if (!this.backendStillOwned(backend) || !run || run.state !== 'queued' || this.hasRunDispatchEvidence(run)
      || run.cwd !== backend.cwd || run.sessionPath !== backend.sessionPath) return
    this.queueAdmissionErrors ??= new WeakMap()
    const errors = this.queueAdmissionErrors.get(backend) ?? new Map()
    errors.set(runId, { client: backend.client, cwd: backend.cwd, sessionPath: backend.sessionPath })
    this.queueAdmissionErrors.set(backend, errors)
  }

  private projectedQueueSnapshot(backend: BackendRecord): import('../../shared/types').QueuedMessagesSnapshot {
    const runIds = (backend.localFollowUps ?? []).map((item) => {
      const run = this.runStore.get(item.runId)
      return run?.state === 'queued' && run.cwd === backend.cwd && run.sessionPath === backend.sessionPath
        && !this.hasRunDispatchEvidence(run) ? item.runId : null
    })
    const localIds = new Set(runIds)
    const errors = this.queueAdmissionErrors?.get(backend)
    for (const [runId, receipt] of errors ?? []) {
      if (!localIds.has(runId) || receipt.client !== backend.client || receipt.cwd !== backend.cwd
        || receipt.sessionPath !== backend.sessionPath) errors?.delete(runId)
    }
    const projection = projectQueueSnapshot(
      backend.rawQueue ?? { steering: [], followUp: [] },
      backend.directSteering ?? [],
      (backend.localFollowUps ?? []).map((item) => (
        item.text || (item.images.length > 0 ? '（图像消息）' : '')
      )),
      runIds,
      [...(errors?.keys() ?? [])].map(runId => ({ runId, code: 'admission-failed' }))
    )
    backend.directSteering = projection.directSteering
    // Queue events can consume a marker before its RPC response arrives.
    // Preserve newest same-text markers, so a late handled response cannot
    // remove a newer insertion after the original was consumed.
    const counts = new Map<string, number>()
    for (const text of projection.directSteering) counts.set(text, (counts.get(text) ?? 0) + 1)
    const retained = [...(this.steeringMarkers?.get(backend) ?? [])].reverse().filter((marker) => {
      const count = counts.get(marker.message) ?? 0
      if (count === 0) return false
      counts.set(marker.message, count - 1)
      return true
    }).reverse()
    this.steeringMarkers?.set(backend, retained)
    return {
      ...projection.queue,
      nativeFollowUpCount: projection.queue.nativeFollowUpCount ?? 0,
      admissionErrors: projection.queue.admissionErrors ?? [],
      queueScope: { ...(backend.liveState ??= new LiveSessionProjection()).metadata(backend.cwd, backend.sessionPath),
        revision: backend.queueRevision = (backend.queueRevision ?? 0) + 1 }
    }
  }

  private canPublishNativeScopedEvent(
    backend: BackendRecord, client: RpcClient, capability: BackendRecord['capability'], capabilityEpoch: object | undefined
  ): boolean {
    return this.host?.nativeScopedEvents === true && !this.hostServicesClosing
      && this.backendStillOwned(backend) && backend.client === client
      && backend.capability === capability && backend.capability?.epoch === capabilityEpoch
  }

  private publishNativeModelMetadataHint(
    backend: BackendRecord, client: RpcClient, capability: BackendRecord['capability'], epoch: object | undefined,
    live: LiveSessionProjection, type: 'model_change' | 'thinking_level_change', advanceRevision = false
  ): void {
    if (backend.liveState !== live || !this.canPublishNativeScopedEvent(backend, client, capability, epoch)) return
    // SDK events already advance live revision in record(). A verified setter
    // can be silent and still needs a new revision for Rust to accept its hint.
    if (advanceRevision) live.revision++
    this.win?.webContents.send(EVENT_CHANNEL, {
      type: 'entry_appended', entry: { type }, _pionLive: live.metadata(backend.cwd, backend.sessionPath)
    })
  }

  private pushQueueSnapshot(backend: BackendRecord): void {
    if (this.activeKey === backend.key) {
      if (!this.backendStillOwned(backend)) return
      this.win?.webContents.send(EVENT_CHANNEL, { type: 'queue_update', ...this.projectedQueueSnapshot(backend) })
      return
    }
    // Local changes can complete while another session is active. Use the
    // registered SDK source and the backend's own queue scope, not selection.
    const source = this.backendEventSources?.get(backend)
    const { capability, sessionPath, liveState } = backend
    const capabilityEpoch = capability?.epoch
    const win = this.win
    const ownsScope = () => source && source.cwd === backend.cwd && backend.phase === 'running'
      && backend.sessionPath === sessionPath && backend.liveState === liveState
      && this.canPublishNativeScopedEvent(backend, source.client, capability, capabilityEpoch)
      && win && this.win === win && !win.isDestroyed?.() && !win.webContents.isDestroyed?.()
      && !win.webContents.mainFrame?.detached
    if (!sessionPath || !liveState || !win || !ownsScope()) return
    const queue = this.projectedQueueSnapshot(backend)
    if (ownsScope()) win.webContents.send(EVENT_CHANNEL, { type: 'queue_update', ...queue })
  }

  private markDirectSteering(backend: BackendRecord, message: string, publish = true): symbol {
    const token = Symbol('steering insertion')
    this.steeringMarkers ??= new WeakMap()
    const markers = this.steeringMarkers.get(backend) ?? []
    markers.push({ token, message })
    this.steeringMarkers.set(backend, markers)
    backend.directSteering ??= []
    backend.directSteering.push(message)
    const raw = backend.rawQueue ?? { steering: [], followUp: [] }
    backend.rawQueue = {
      steering: [...raw.steering, message],
      followUp: [...raw.followUp]
    }
    if (publish) this.pushQueueSnapshot(backend)
    return token
  }

  private unmarkDirectSteering(backend: BackendRecord, message: string, token: symbol): void {
    const markers = this.steeringMarkers?.get(backend)
    const markerIndex = markers?.findIndex((marker) => marker.token === token) ?? -1
    if (markerIndex < 0 || !this.backendStillOwned(backend)) return
    markers?.splice(markerIndex, 1)
    const directIndex = backend.directSteering?.lastIndexOf(message) ?? -1
    if (directIndex >= 0) backend.directSteering?.splice(directIndex, 1)
    const raw = backend.rawQueue
    if (raw) {
      const rawIndex = raw.steering.lastIndexOf(message)
      if (rawIndex >= 0) raw.steering.splice(rawIndex, 1)
    }
    this.pushQueueSnapshot(backend)
  }

  private completeCompanionRuns(backend: BackendRecord, terminal: 'completed' | 'aborted' | 'failed' | 'interrupted', settledAt: number): void {
    const ids = backend.companionRunIds?.splice(0) ?? []
    for (const id of ids) {
      this.runStore.update(id, (run) => {
        run.state = terminal
        run.settledAt = settledAt
        run.liveUsage = undefined
      })
    }
  }

  private dispatchNextLocalFollowUp(backend: BackendRecord): void {
    if (capabilityNeedsApplication(backend)) {
      this.scheduleCapabilityApplications()
      return // Settings application has priority over the next FIFO item.
    }
    if (
      !this.backendStillOwned(backend)
      || this.messageRevertInFlight
      || backend.sessionExportPending
      || backend.compacting
      || backend.busy
      || backend.localQueueDispatchPromise
      || backend.promptDispatch
      || backend.steeringDispatchPromises?.size
      || backend.controlDispatchPromises?.size
      || backend.localQueueDispatching
      || backend.queueAutoReady !== true
      || (backend.queueSettledGeneration !== undefined
        && backend.queueSettledGeneration !== this.dispatchLifecycle(backend).generation)
      || backend.runCompletionPromise
      || backend.checkpointCreatePromise
      || backend.checkpointRefreshPromise
      || (backend.localFollowUps?.length ?? 0) === 0
    ) return
    const lease = this.reserveDispatch(backend)
    let invoked = false
    backend.localQueueDispatching = true
    backend.busy = true
    const promise = (async (): Promise<void> => {
      const localFollowUps = backend.localFollowUps ?? []
      const item = localFollowUps.shift()
      if (!item) {
        backend.busy = false
        backend.localQueueDispatching = false
        return
      }
      this.pushQueueSnapshot(backend)
      let stateError: unknown
      const state = await backend.client.getState().catch((error: unknown) => { stateError = error; return null })
      if (!lease.owns() || backend.compacting || backend.controlDispatchPromises?.size
        || backend.queueAutoReady !== true || !state || state.isStreaming || state.isCompacting) {
        if (!lease.ownsReservation()) return
        if (!localFollowUps.some((queued) => queued.runId === item.runId)) localFollowUps.unshift(item)
        if (lease.owns() && state && !state.isStreaming && !state.isCompacting && !backend.compacting
          && !backend.controlDispatchPromises?.size) {
          backend.busy = false
        }
        if (!state && lease.owns()) {
          backend.busy = Boolean(backend.controlDispatchPromises?.size)
          // A failed state read must not spin the dispatcher indefinitely.
          backend.queueAutoReady = false
          this.runStore.update(item.runId, (run) => {
            if (run.state === 'queued' && !this.hasRunDispatchEvidence(run)) {
              run.error = stateError instanceof Error ? stateError.message : '读取 Agent 状态失败，排队消息保持未发送'
            }
          })
          this.rememberQueueAdmissionError(backend, item.runId)
        }
        backend.localQueueDispatching = false
        this.pushQueueSnapshot(backend)
        return
      }
      this.pushQueueSnapshot(backend)
      try {
        await this.applyDesiredMode(backend, lease)
        this.assertDispatchLease(lease)
        this.prepareQueuedRunForDispatch(backend, item.runId)
        this.assertDispatchLease(lease)
        if (backend.queueAutoReady !== true) throw new Error('运行状态已改变，消息未发送')
        await this.dispatchPrompt(backend, item.runId, item.text, item.images, lease, () => { invoked = true })
      } catch (error) {
        if (invoked) {
          this.recoverPromptFailure(backend, lease, this.runStore.get(item.runId), error)
          return
        }
        if (!lease.ownsReservation()) return
        const current = this.runStore.get(item.runId)
        if (!current || (current.state !== 'queued' && current.state !== 'dispatching')
          || this.hasRunDispatchEvidence(current)) return
        if (!lease.owns()) {
          if (!localFollowUps.some((queued) => queued.runId === item.runId)) localFollowUps.unshift(item)
          this.runStore.update(item.runId, (run) => {
            // Preparation can yield before prompt is invoked. No event was
            // allowed to adopt this still-local item, so undo only its ledger.
            if ((run.state === 'dispatching' || run.state === 'queued') && !this.hasRunDispatchEvidence(run)) {
              run.state = 'queued'
              run.error = error instanceof Error ? error.message : String(error)
            }
          })
          this.pushQueueSnapshot(backend)
          return
        }
        backend.activeRunId = undefined
        backend.busy = Boolean(backend.controlDispatchPromises?.size)
        // Only a local preparation failure, before the RPC call, is unsent.
        backend.pendingRunIds = [item.runId, ...backend.pendingRunIds.filter((id) => id !== item.runId)]
        localFollowUps.unshift(item)
        backend.localQueueDispatching = false
        backend.queueAutoReady = false
        this.runStore.update(item.runId, (run) => {
          if ((run.state !== 'dispatching' && run.state !== 'queued') || this.hasRunDispatchEvidence(run)) return
          run.state = 'queued'
          run.error = error instanceof Error ? error.message : String(error)
        })
        this.rememberQueueAdmissionError(backend, item.runId)
        this.pushQueueSnapshot(backend)
      }
    })().finally(() => {
      if (backend.localQueueDispatchPromise !== promise || !this.backendStillOwned(backend)) return
      backend.localQueueDispatchPromise = undefined
      backend.localQueueDispatching = false
      if (
        this.backendStillOwned(backend)
        && !backend.localQueueDispatching
        && backend.queueAutoReady === true
        && !backend.runCompletionPromise
        && !backend.busy
        && !backend.compacting
        && (backend.localFollowUps?.length ?? 0) > 0
      ) {
        this.dispatchNextLocalFollowUp(backend)
      }
    })
    backend.localQueueDispatchPromise = promise
  }

  private async promoteLocalFollowUp(
    backend: BackendRecord, index: number, ownsTarget: (ownControl?: Promise<unknown>) => boolean = () => this.backendStillOwned(backend),
    nativeGuard?: { sessionId: string; assertCurrent(): void }
  ): Promise<void> {
    const client = backend.client
    const path = backend.sessionPath
    const assertTarget = (ownControl?: Promise<unknown>) => {
      if (!ownsTarget(ownControl)) throw new QueuedMessageTargetError('排队消息所属后端已退休')
      if (!nativeGuard) return
      nativeGuard.assertCurrent()
      this.assertHistoryAvailable()
      this.assertSessionLoadAllowed(path)
      if (this.providerMutationInFlight || backend.sessionExportPending || capabilityNeedsApplication(backend)) {
        throw new Error('Native queued send conflicts with a session operation')
      }
      if (this.getProjectTrust(backend.cwd).decision !== 'trusted') throw new Error('Native queued send requires project trust')
    }
    assertTarget()
    if (capabilityNeedsApplication(backend)) { this.scheduleCapabilityApplications(); throw new Error('能力开关尚未应用，排队消息未发送') }
    const localFollowUps = backend.localFollowUps ?? []
    const item = localFollowUps[index]
    if (!item) throw new Error('排队消息已被发送或移除')
    const queued = this.runStore.get(item.runId)
    if (!queued || queued.state !== 'queued' || this.hasRunDispatchEvidence(queued)) {
      throw new Error('该消息已开始派发，不能作为未发送消息重发')
    }
    const reservation = this.reserveDispatch(backend)
    const lease = { ...reservation, owns: () => reservation.owns() && ownsTarget() }
    // Leave the captured row in FIFO until actual admission. A different
    // dispatch, removal or append can win while the state read is pending.
    const currentIndex = () => backend.localFollowUps === localFollowUps ? localFollowUps.indexOf(item) : -1
    const assertLocal = () => {
      const run = this.runStore.get(item.runId)
      if (currentIndex() < 0 || !run || run.cwd !== backend.cwd || run.sessionPath !== backend.sessionPath
        || (run.state !== 'queued' && run.state !== 'dispatching') || this.hasRunDispatchEvidence(run)) {
        throw new QueuedMessageTargetError('排队消息已被发送或移除')
      }
    }
    const assertState = (state: Awaited<ReturnType<RpcClient['getState']>>, idle: boolean) => {
      if (!nativeGuard) return
      if (state.sessionId !== nativeGuard.sessionId || state.sessionFile !== path) {
        throw new QueuedMessageTargetError('Native queued send session identity changed')
      }
      if (idle && (!state.model?.id || !state.model.provider || state.isStreaming || state.isCompacting)) {
        throw new Error('Native queued send requires an idle runtime with a live model')
      }
    }
    const state = await client.getState().catch(() => null)
    assertTarget()
    assertLocal()
    if (
      !lease.owns()
      || !state
      || state.isCompacting
      || backend.compacting
      || backend.runCompletionPromise
      || backend.localQueueDispatchPromise
      || backend.promptDispatch
      || (nativeGuard && backend.localQueueDispatching)
      || (backend.busy && !state.isStreaming)
    ) {
      if (!state && lease.owns()) {
        this.runStore.update(item.runId, run => {
          if (run.state === 'queued' && !this.hasRunDispatchEvidence(run)) run.error = '读取 Agent 状态失败，排队消息保持未发送'
        })
        this.rememberQueueAdmissionError(backend, item.runId)
        this.pushQueueSnapshot(backend)
      }
      throw new Error('当前 Agent 正在切换运行状态，请稍后再次发送该消息')
    }
    assertState(state, !state.isStreaming)
    if (state.isStreaming) {
      if (backend.capability?.applyPromise || backend.capability?.quarantined) throw new Error('能力开关应用中或收尾未知，未插入消息')
      localFollowUps.splice(currentIndex(), 1)
      backend.busy = true
      backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== item.runId)
      backend.companionRunIds ??= []
      backend.companionRunIds.push(item.runId)
      this.runStore.update(item.runId, (run) => {
        run.state = 'running'
        run.dispatchedAt ??= Date.now()
        run.agentStartedAt ??= Date.now()
        run.error = undefined
      })
      const marker = this.markDirectSteering(backend, item.text, false)
      const activeRunId = backend.activeRunId
      try {
        const steering = this.dispatchSteering(backend, item.text, item.images, marker, item.runId)
        this.pushQueueSnapshot(backend)
        await steering
      } catch (error) {
        if (!reservation.ownsReservation() || backend.activeRunId !== activeRunId || !backend.companionRunIds?.includes(item.runId)
          || !this.steeringMarkers?.get(backend)?.some((entry) => entry.token === marker)) throw error
        // steer was invoked; a transport error cannot make this input local
        // again. Retain the companion ledger for actual lifecycle settlement.
        // Keep this direct-insertion marker: an uncertain RPC response does
        // not turn its native steering entry into a visible unsent message.
        this.runStore.update(item.runId, (run) => {
          if (run.state !== 'running' && run.state !== 'dispatching') return
          run.state = 'interrupted'
          run.interruptedAt = Date.now()
          run.error = error instanceof Error ? error.message : String(error)
        })
        this.interruptOwnedTurn(backend)
        throw error
      }
      return
    }

    const assertIdleAdmission = (ownControl?: Promise<unknown>) => {
      assertTarget(ownControl)
      this.assertDispatchLease(reservation)
      assertLocal()
      if (nativeGuard && (backend.activeRunId || backend.compacting || backend.promptDispatch
        || backend.runCompletionPromise || backend.checkpointCreatePromise || backend.checkpointRefreshPromise)) {
        throw new Error('Native queued send runtime is no longer idle')
      }
    }
    assertIdleAdmission()
    backend.localQueueDispatching = true
    backend.busy = true
    let invoked = false
    try {
      const needsMode = backend.modePrimed !== (this.desiredModes.get(backend.key) ?? 'build')
      const readIdleState = nativeGuard ? async () => {
        assertIdleAdmission()
        const current = await client.getState()
        assertIdleAdmission()
        assertState(current, true)
      } : undefined
      await this.applyDesiredMode(backend, lease, undefined, assertIdleAdmission, readIdleState)
      assertIdleAdmission()
      if (needsMode) await readIdleState?.()
      this.prepareQueuedRunForDispatch(backend, item.runId)
      const prompt = this.dispatchPrompt(backend, item.runId, item.text, item.images, lease, () => { invoked = true }, () => {
        assertIdleAdmission()
        localFollowUps.splice(currentIndex(), 1)
      })
      if (invoked) this.pushQueueSnapshot(backend)
      await prompt
    } catch (error) {
      if (invoked) {
        this.recoverPromptFailure(backend, lease, this.runStore.get(item.runId), error)
        throw error
      }
      if (!reservation.ownsReservation()) throw error
      backend.localQueueDispatching = false
      if (reservation.owns()) {
        backend.busy = Boolean(backend.controlDispatchPromises?.size || backend.steeringDispatchPromises?.size)
        backend.queueAutoReady = false
      }
      if (currentIndex() < 0 || backend.sessionPath !== path) throw error
      this.runStore.update(item.runId, (run) => {
        if (run.state !== 'dispatching' && run.state !== 'queued') return
        if (this.hasRunDispatchEvidence(run)) return
        run.state = 'queued'
        run.error = error instanceof Error ? error.message : String(error)
      })
      if (reservation.owns()) this.rememberQueueAdmissionError(backend, item.runId)
      this.pushQueueSnapshot(backend)
      throw error
    }
  }

  private queuedMessageTarget(
    request: import('../../shared/types').QueuedMessageEditRequest, ownerId: number, allowRetainedEdit = false
  ) {
    if (!this.win || this.win.webContents.id !== ownerId || this.win.isDestroyed?.()
      || this.win.webContents.isDestroyed?.()) throw new QueuedMessageTargetError('只允许所属主窗口操作排队消息')
    if (!request || typeof request.runId !== 'string' || !request.runId || request.runId.length > 256
      || typeof request.cwd !== 'string' || !request.cwd || request.cwd.length > 16_000
      || (request.sessionFile !== undefined && (typeof request.sessionFile !== 'string'
        || !request.sessionFile || request.sessionFile.length > 16_000))) throw new QueuedMessageTargetError('无效的排队消息编辑参数')
    const nativeFence = request.backendId !== undefined || request.queueRevision !== undefined
    if (nativeFence && (typeof request.backendId !== 'string' || !request.backendId || request.backendId.length > 512
      || request.backendId.includes('\0') || typeof request.queueRevision !== 'number'
      || !Number.isSafeInteger(request.queueRevision) || request.queueRevision < 0)) {
      throw new QueuedMessageTargetError('无效的排队消息来源凭据')
    }
    // A native card carries its exact existing runtime receipt. Electron's
    // legacy requests remain tied to the active selection.
    const candidates = nativeFence
      ? [...this.backendPool.values()].filter(candidate => candidate.liveState?.backendId === request.backendId)
      : []
    const backend = nativeFence ? (candidates.length === 1 ? candidates[0] : null) : this.getActiveBackend()
    const target = request.sessionFile === undefined ? undefined : resolve(request.sessionFile)
    if (!backend || !this.backendStillOwned(backend) || backend.phase !== 'running'
      || this.stopping || this.newSessionInFlight || this.messageRevertInFlight
      || backend.historyMutation || backend.historyStopFailed
      || (nativeFence && (!this.nativeBackendAvailable(backend) || !target))
      || resolve(request.cwd) !== backend.cwd || (!nativeFence && this.activeCwd !== backend.cwd)
      || target !== backend.sessionPath || (!nativeFence && this.activeSessionPath !== backend.sessionPath)) {
      throw new QueuedMessageTargetError('会话已切换，请刷新排队消息后重试')
    }
    const items = backend.localFollowUps ?? []
    const index = items.findIndex((item) => item.runId === request.runId)
    const run = this.runStore.get(request.runId)
    const retainedEdit = allowRetainedEdit && index < 0 && run?.state === 'discarded' && run.stopReason === 'queue-edited'
    if (!run || (!retainedEdit && (index < 0 || run.state !== 'queued')) || this.hasRunDispatchEvidence(run)
      || run.cwd !== backend.cwd || run.sessionPath !== backend.sessionPath
      || backend.activeRunId === run.id || backend.promptDispatch?.runId === run.id) {
      throw new QueuedMessageTargetError('排队消息已被发送或移除')
    }
    if (nativeFence && (request.backendId !== backend.liveState?.backendId || backend.queueRevision === undefined
      || request.queueRevision! > backend.queueRevision || (!retainedEdit && request.queueRevision !== backend.queueRevision))) {
      throw new QueuedMessageTargetError('排队消息修订已变化，请使用当前快照')
    }
    return { backend, items, index, run, retainedEdit }
  }

  /** No await or SDK call: take the original payload under its real run identity. */
  editQueuedMessage(
    request: import('../../shared/types').QueuedMessageEditRequest, ownerId: number
  ): import('../../shared/types').QueuedMessageEditResult {
    const { backend, items, index, run, retainedEdit } = this.queuedMessageTarget(request, ownerId, true)
    // Reject unsupported media before removing the original queue item.
    if (request.backendId !== undefined && run.prompt.images.some(image => image.mimeType !== 'image/png' && image.mimeType !== 'image/jpeg')) {
      throw new QueuedMessageTargetError('原生附件编辑暂支持 PNG/JPEG；原排队消息保持不变')
    }
    // Reject before removing: retained editor drafts have a bounded footprint.
    if (run.prompt.images.length > 32
      || run.prompt.images.reduce((bytes, image) => bytes + image.data.length, 0) > 24 * 1024 * 1024) {
      throw new QueuedMessageTargetError('图片附件过大，暂不支持取回编辑；原排队消息保持不变')
    }
    // The root payload is authoritative; never reconstruct attachments from a
    // display placeholder, body text, or the SDK's native queue.
    const result = { runId: run.id, text: run.prompt.message,
      images: run.prompt.images.map((image) => ({ ...image })) }
    if (retainedEdit) return result
    this.runStore.update(run.id, (current) => {
      current.state = 'discarded'
      current.stopReason = 'queue-edited'
      current.error = undefined
      current.settledAt = Date.now()
    })
    items.splice(index, 1)
    backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== run.id)
    this.pushQueueSnapshot(backend)
    return result
  }

  /** Local queue mutations never start a backend or interpret a stale row index. */
  async removeQueuedMessage(
    request: import('../../shared/types').QueuedMessageEditRequest, ownerId: number
  ): Promise<void> {
    const { backend, items, index, run } = this.queuedMessageTarget(request, ownerId)
    items.splice(index, 1)
    backend.pendingRunIds = backend.pendingRunIds.filter(id => id !== run.id)
    this.runStore.update(run.id, current => {
      current.state = 'discarded'
      current.error = undefined
      current.settledAt = Date.now()
    })
    this.pushQueueSnapshot(backend)
  }

  async sendQueuedMessage(
    request: import('../../shared/types').QueuedMessageEditRequest, ownerId: number,
    nativeGuard?: { sessionId: string; assertCurrent: () => void }
  ): Promise<void> {
    if (nativeGuard && (request?.backendId === undefined || !nativeGuard.sessionId)) {
      throw new QueuedMessageTargetError('Native queued send requires a session and backend identity')
    }
    const { backend, index } = this.queuedMessageTarget(request, ownerId)
    const scope = this.captureSessionInfoScope(backend)
    const path = backend.sessionPath
    const win = this.win
    const backendId = backend.liveState?.backendId
    const ownsTarget = (ownControl?: Promise<unknown>) => request.backendId === undefined || (this.win === win
      && !win?.isDestroyed?.() && !win?.webContents.isDestroyed?.()
      && !win?.webContents.mainFrame?.detached && !backend.historyMutation && !backend.historyStopFailed
      && this.nativeBackendAvailable(backend) && this.sessionInfoScopeOwned(backend, scope)
      && (!backend.controlDispatchPromises?.size || (ownControl !== undefined
        && backend.controlDispatchPromises.size === 1 && backend.controlDispatchPromises.has(ownControl)))
      && !backend.steeringDispatchPromises?.size && backend.sessionPath === path && backend.liveState?.backendId === backendId)
    await this.promoteLocalFollowUp(backend, index, ownsTarget, nativeGuard)
    if (this.backendStillOwned(backend) && ownsTarget()) {
      // A late selection retirement suppresses publication, not the fact that
      // this input was already admitted on the captured client.
      try { nativeGuard?.assertCurrent() } catch { return }
      await this.syncBackendSession(backend)
    }
  }

  private getSubagentSourceReceipt(backend: BackendRecord, parentToolCallId: string) {
    const receipt = backend.nativeToolReceipts?.get(parentToolCallId)
    const run = receipt && this.runStore.get(receipt.runId)
    if (receipt?.name === 'pion_subagents' && !receipt.parentId && receipt.rootId === parentToolCallId
      && receipt.runId === backend.activeRunId && receipt.state === 'running'
      && !!backend.usageBackendId && receipt.backendId === backend.usageBackendId
      && run?.usageBackendId === backend.usageBackendId && run.cwd === backend.cwd
      && (run.state === 'dispatching' || run.state === 'running' || run.state === 'ending')
      && (!backend.sessionPath || run.sessionPath === backend.sessionPath)) return receipt
  }

  private attachBackendEvents(backend: BackendRecord): void {
    const client = backend.client
    ;(this.backendEventSources ??= new WeakMap()).set(backend, { client, cwd: backend.cwd })
    client.onEvent((event) => {
      if (backend.client !== client || this.backendPool.get(backend.key) !== backend) return
      // Original unwatch cleanup survives run/history retirement. Its admission
      // still checks the captured client/runtime/session; new work is revoked.
      const capability = backend.capability
      const capabilityEpoch = capability?.epoch
      if (this.handleComputerUseAgentRequest(backend, client, event)) return
      if (this.stopping || backend.historyMutation || backend.historyStopFailed) return
      if ((event as { widgetKey?: unknown }).widgetKey === SUBAGENT_SESSION_WIDGET_KEY) {
        if (backend.phase === 'error') return
        const backendId = backend.liveState?.backendId
        if (backendId && backend.subagentViewNonce) this.subagentSessions().consume({
          backendId, nonce: backend.subagentViewNonce, cwd: backend.cwd, parentSessionPath: backend.sessionPath
        }, event, (parentToolCallId) => this.getSubagentSourceReceipt(backend, parentToolCallId), (runtimeId) => {
          const sources = this.subagentRuntimeSources ??= new WeakMap()
          let runtimes = sources.get(backend)
          if (!runtimes) sources.set(backend, runtimes = new Set())
          runtimes.add(runtimeId)
        })
        return // Reserved malformed/private input is swallowed even without a scope.
      }
      if ((event as { widgetKey?: unknown }).widgetKey === QUESTION_WAIT_WIDGET_KEY) {
        if (backend.phase === 'error') return
        const widget = event as { type?: unknown; method?: unknown; widgetLines?: unknown; parentToolCallId?: unknown }
        const metadata = parseQuestionWaitMetadata(widget.widgetLines)
        if (widget.type !== 'extension_ui_request' || widget.method !== 'setWidget'
          || widget.parentToolCallId !== undefined || !metadata || metadata.nonce !== backend.questionUiNonce) return
        if (metadata.phase === 'end') {
          if (this.questionWaitStages?.get(backend)?.toolCallId === metadata.toolCallId) this.questionWaitStages?.delete(backend)
          return
        }
        const receipt = backend.nativeToolReceipts?.get(metadata.toolCallId)
        const run = receipt && this.runStore.get(receipt.runId)
        if (receipt?.name === 'pion_ask_user' && receipt.state === 'running' && !receipt.parentId
          && !!backend.usageBackendId && receipt.runId === backend.activeRunId && receipt.backendId === backend.usageBackendId
          && run?.usageBackendId === backend.usageBackendId && run.cwd === backend.cwd
          && (run.state === 'dispatching' || run.state === 'running' || run.state === 'ending')
          && (!backend.sessionPath || run.sessionPath === backend.sessionPath)) {
          ;(this.questionWaitStages ??= new WeakMap()).set(backend, { ...metadata, scope: this.capturePendingScope(backend) })
        }
        return // Consume even malformed private records before billing/history/UI.
      }
      // Private notices (including malformed/nested ones) never reach root
      // lifecycle, chat/live revision, billing, tasks or generic extension UI.
      if (isMcpStatusWidget(event)) {
        if (backend.phase === 'error') return
        backend.liveState ??= new LiveSessionProjection()
        if (cacheMcpStatusWidget(backend, event)) this.pushMcpStatus(backend)
        return
      }
      const type = (event as { type?: string }).type
      const packet = event as unknown as Record<string, unknown>
      const nativeDisplay = this.host?.nativeScopedEvents === true
      if (Object.hasOwn(packet, '_pionSdkUserAppend')) {
        // This observer copy owns display only; the original message_end still
        // feeds accounting, notifications and the ordinary run lifecycle.
        if (!this.canPublishNativeScopedEvent(backend, client, capability, capabilityEpoch)) return
        const source = this.captureLiveMessageRuntime(backend, client)
        if (!source) return
        // Capability replacement can resume a background FIFO before any new
        // SessionInfo is read there. The verified runtime's own SDK append
        // attests the session ID; a current prepare/STATE cache can corroborate it.
        const cached = this.captureLiveMessageIdentityScope(backend, client, source)
        const start = nativeUserAppendStart(packet, { ...source, sessionId: cached?.sessionId })
        if (!start) return
        const live = backend.liveState ??= new LiveSessionProjection()
        live.record(start, undefined, true)
        const display = live.annotateEvent(start)
        if (!('_pionNativeEntryId' in display.message)
          || display.message._pionNativeEntryId !== start[NATIVE_USER_APPEND_ENTRY]) return // Unadmitted or repeated receipt.
        // Reuse the existing G1 body and refresh path. _pionNativeEntryId is
        // already understood by HistoryLive for both pushes and STATE.
        this.win?.webContents.send(EVENT_CHANNEL, {
          ...projectAgentDisplay({ type: 'message_end', message: display.message }),
          _pionLive: live.metadata(source.cwd, source.sessionPath)
        })
        return
      }
      // Nested billing has private receipts, never independent renderer rows
      // or root lifecycle events. SDK codemode usage covers models.*, not children.
      const parentToolCallId = packet.parentToolCallId
      if (typeof parentToolCallId === 'string' && parentToolCallId.length > 0) {
        this.trackBackendEvent(backend, event, type)
        return
      }
      const sdkUserLifecycle = nativeDisplay && packet._pionSdkUserAppendSource === true
        && (type === 'message_start' || type === 'message_end')
        && (packet.message as { role?: string } | undefined)?.role === 'user'
      // Only root persistence/completion notices dirty the ledger. Nested and
      // private UI packets above are never separate billable records.
      if (backend.sessionPath && (type === 'message_end' || type === 'agent_settled'
        || (type === 'entry_appended' && ['usage', 'compaction', 'branch_summary'].includes(
          (event as { entry?: { type?: string } }).entry?.type ?? '')))) {
        this.usageLedger?.scheduleSession(backend.sessionPath)
      }
      const liveState = backend.liveState ??= new LiveSessionProjection()
      const displayEvent = stripComputerUseAgentImages(event)
      // For this SDK observer, its actual append is the sole native user row
      // source. In particular a STATE sample before append has no temp row.
      if (!sdkUserLifecycle) liveState.record(displayEvent, this.captureLiveMessageIdentityScope(backend, client), nativeDisplay)
      // Observe only admitted root events, after all private/nested consumers.
      this.notificationTurns ??= new WeakMap()
      let notificationTurn = this.notificationTurns.get(backend)
      if (type === 'agent_start' && (!notificationTurn || notificationTurn.settled || !notificationTurn.owned(backend))) {
        notificationTurn = new SessionNotificationTurn(backend)
        this.notificationTurns.set(backend, notificationTurn)
      }
      if (notificationTurn?.owned(backend)) notificationTurn.record(event)
      else this.notificationTurns.delete(backend)
      if (type === 'session_info_changed') this.invalidateNotificationName(backend)
      if (type === 'agent_start' || type === 'agent_settled'
        || type === 'compaction_start' || type === 'compaction_end') {
        this.dispatchLifecycle(backend).generation += 1
        this.computerUseAgent?.recheck()
      }
      if (type === 'agent_start') {
        if (backend.capability) backend.capability.runPending = true
        backend.queueSettledRunId = undefined
        backend.queueSettledGeneration = undefined
        backend.queueAutoReady = false
      }
      if (type === 'extension_ui_request' && this.handleExtensionUiRequest(backend, event)) return

      if (type === 'tool_execution_end' && (event as { toolName?: string }).toolName === 'pion_subagents') {
        this.clearSubagentPermissions(backend)
      }
      let forwardedEvent = displayEvent
      if (type === 'queue_update') {
        const queue = event as { steering?: unknown; followUp?: unknown }
        const steering = Array.isArray(queue.steering)
          ? queue.steering.filter((message): message is string => typeof message === 'string')
          : []
        const followUp = Array.isArray(queue.followUp)
          ? queue.followUp.filter((message): message is string => typeof message === 'string')
          : []
        backend.rawQueue = { steering, followUp }
        forwardedEvent = { ...displayEvent, ...this.projectedQueueSnapshot(backend) }
      }

      const backendEffect = applyBackendEvent(
        backend,
        event,
        this.desiredModes
      )
      if (type === 'entry_appended' && (event as { entry?: { customType?: string } }).entry?.customType === 'plan-mode-state') this.computerUseAgent?.recheck()
      let { runningStateChanged, sessionCompleted } = backendEffect
      // Snapshot before callbacks and telemetry retire the run. Unread is independent
      // of OS notification preferences and local queue suppression.
      const nativeUnread = this.host?.nativeScopedEvents === true && type === 'agent_settled'
      const unread = nativeUnread && (backend.completionState === 'completed' || backend.completionState === 'failed')
        ? this.captureNativeUnreadCompletion(backend, notificationTurn) : undefined
      // A local follow-up is about to start another turn, so completion
      // notifications should wait until that local queue is empty.
      if (sessionCompleted && (backend.localFollowUps?.length ?? 0) > 0) {
        sessionCompleted = false
      }
      if (sessionCompleted) {
        const notice = this.sessionCompletionNotice(backend)
        const scope = this.capturePendingScope(backend)
        const nameEpoch = this.notificationNameEpochs?.get(backend)
        const assertSource = () => {
          const lifecycle = this.dispatchLifecycle(backend)
          // Normal settlement may clear activeRunId synchronously. A later
          // dispatch/steer still changes the original lifecycle reservation.
          if (!this.backendStillOwned(backend) || scope.client !== backend.client
            || (backend.activeRunId != null && backend.activeRunId !== scope.runId)
            || scope.generation !== lifecycle.generation || scope.token !== lifecycle.token
            || notice.cwd !== backend.cwd || notice.sessionPath !== backend.sessionPath
            || (notice.sessionName && nameEpoch !== this.notificationNameEpochs?.get(backend))
            || (backend.localFollowUps?.length ?? 0) > 0) {
            throw new Error('Native completion notification source retired')
          }
        }
        for (const listener of this.sessionCompletedListeners) {
          try {
            listener(notice, assertSource)
          } catch (error) {
            console.error('[pion] session completion listener failed:', error)
          }
        }
      }
      const settledRunId = type === 'agent_settled' ? backend.activeRunId : undefined
      this.trackBackendEvent(backend, event, type)
      if (type === 'agent_settled') {
        if (backend.capability) backend.capability.runPending = false
        const terminal = backend.completionState ?? 'interrupted'
        if (backend.promptDispatch && backend.promptDispatch.runId === settledRunId) {
          backend.promptDispatch.settledGeneration = this.dispatchLifecycle(backend).generation
          // Even a settled SDK run cannot release a still-pending RPC receipt.
          backend.busy = true
        }
        backend.queueSettledRunId = settledRunId
        backend.queueSettledGeneration = this.dispatchLifecycle(backend).generation
        const settledSessionPath = nativeUnread ? unread?.sessionPath : backend.sessionPath ? resolve(backend.sessionPath) : undefined
        // Mark sessions finished elsewhere as unread until the user opens them.
        if ((terminal === 'completed' || terminal === 'failed') && settledSessionPath && settledSessionPath !== this.activeSessionPath) {
          if (unread && unread.runId === settledRunId && backend.activeRunId == null
            && this.canPublishNativeScopedEvent(backend, client, capability, capabilityEpoch)
            && unread.cwd === backend.cwd && unread.sessionPath === backend.sessionPath) {
            const generation = ++this.unreadGeneration
            const previous = this.unreadSessionPaths.get(settledSessionPath)
            const { cwd, sessionId, title, completionPreview } = unread
            // The counter is cumulative only within a positively identified session incarnation.
            const prior = sessionId && previous?.cwd === cwd && previous.sessionId === sessionId ? previous : undefined
            this.unreadSessionPaths.set(settledSessionPath, { generation, cwd, sessionId, title,
              firstGeneration: prior?.firstGeneration ?? generation, completionCount: (prior?.completionCount ?? 0) + 1,
              completionPreview: terminal === 'completed' ? completionPreview : undefined })
            this.pushUnreadSessions()
          } else if (!nativeUnread && !this.unreadSessionPaths.has(settledSessionPath)) {
            const sdkIdentity = this.nativeStderrSources?.get(backend)
            const context = this.notificationSessionContext(backend)
            const sessionId = context?.sessionId ?? (sdkIdentity?.client === client && sdkIdentity.path === settledSessionPath ? sdkIdentity.id : undefined)
            this.unreadSessionPaths.set(settledSessionPath, { generation: ++this.unreadGeneration, cwd: backend.cwd,
              sessionId, title: context?.sessionName })
            this.pushUnreadSessions()
          }
        }
        this.completeCompanionRuns(backend, terminal, Date.now())
        backend.completionState = undefined
        backend.localQueueDispatching = false
        // Every truly settled owned turn releases one FIFO item, regardless of outcome.
        backend.queueAutoReady = !!settledRunId
        const completionGeneration = this.dispatchLifecycle(backend).generation
        // Failed/aborted runs may still own checkpoint work. Wait for its actual
        // receipt as well; rejecting a completed receipt does not reopen the turn.
        const pendingCompletion = [backend.runCompletionPromise,
          backend.checkpointCreatePromise, backend.checkpointRefreshPromise,
          ...(backend.steeringDispatchPromises ?? []), ...(backend.controlDispatchPromises ?? [])].filter(Boolean)
        if (backend.controlDispatchPromises?.size) backend.busy = true
        const completionPromise = pendingCompletion.length > 0
          ? Promise.allSettled(pendingCompletion).then(() => undefined) : undefined
        if (completionPromise) {
          backend.runCompletionPromise = completionPromise
          void completionPromise.then(() => {
            if (!this.backendStillOwned(backend) || backend.client !== client
              || backend.runCompletionPromise !== completionPromise) return
            backend.runCompletionPromise = undefined
            this.pushRunningSessionPaths()
            this.releaseSettledBackend(backend, client, completionGeneration, settledRunId)
          })
        } else {
          this.dispatchNextLocalFollowUp(backend)
        }
      }
      if (type === 'agent_settled') this.retryKnownCapabilityApplication(backend)
      else if (type === 'compaction_end') this.scheduleCapabilityApplications()
      if (runningStateChanged) this.pushRunningSessionPaths()
      // Completion means the JSONL is persisted; queue/token events do not.
      // Soft persistence dirtiness allows one reread of an earlier empty scan
      // without starving discovery during continuous background completions.
      if (type === 'message_end') this.sessionListCache?.invalidate(backend.cwd, { soft: true })
      // Name changes are hard mutations: an old scan must not restore old names.
      if (type === 'session_info_changed') this.sessionListCache?.invalidate(backend.cwd)
      if (type === 'agent_start' || type === 'message_start' || type === 'agent_settled'
        || (type === 'message_end' && (!backend.sidebarPublishedSessionPath || backend.sidebarPublishedSessionPath !== backend.sessionPath))) {
        // Keep persisted history fresh even when this backend finishes while a
        // different project or session is selected. A first prompt can also
        // create the session file needed by the sidebar running indicator.
        void this.syncBackendSession(backend).catch((error) => {
          console.warn('[pion] session publication failed:', error)
        })
      }
      if (sdkUserLifecycle) return
      if (nativeDisplay && (type === 'thinking_level_changed' || type === 'model_changed')) {
        this.publishNativeModelMetadataHint(backend, client, capability, capabilityEpoch, liveState,
          type === 'model_changed' ? 'model_change' : 'thinking_level_change')
        return
      }
      if (this.activeKey !== backend.key) {
        // Native selection is metadata-only: retain each already-owned source's
        // stream without changing the active backend or refreshing global state.
        // Reuse the admitted/projected event above, after private consumers.
        if (this.canPublishNativeScopedEvent(backend, client, capability, capabilityEpoch)) {
          this.win?.webContents.send(EVENT_CHANNEL, {
            ...projectAgentDisplay(liveState.annotateEvent(forwardedEvent)),
            _pionLive: liveState.metadata(backend.cwd, backend.sessionPath)
          })
        }
        return
      }
      if (type === 'agent_start') this.setActiveBackendStatus()
      this.win?.webContents.send(EVENT_CHANNEL, {
        ...projectAgentDisplay(liveState.annotateEvent(forwardedEvent)),
        _pionLive: liveState.metadata(backend.cwd, backend.sessionPath)
      })
      if (type === 'entry_appended' && (event as { entry?: { customType?: string } }).entry?.customType === 'pion-subagents-state') {
        void this.pushSessionInfo()
      }
      if (typeof type === 'string' && STATE_REFRESH_EVENTS.has(type)) {
        void this.pushSessionInfo()
        void this.refreshSidebarSessions(false)
      }
    })
  }

  private async createBackend(
    key: string,
    cwd: string,
    sessionPath?: string,
    assertRequested?: () => void,
    savedNativeResume = false
  ): Promise<BackendRecord> {
    const assertStartOwnership = () => {
      assertRequested?.()
      this.assertSessionLoadAllowed(sessionPath)
      if (this.startupQuarantinedCwds?.has(resolve(cwd)) || [...this.backendPool.values()].some(backend =>
        backend.key === key || (sessionPath && backend.sessionPath === sessionPath)
        || (backend.historyStopFailed && resolve(backend.cwd) === resolve(cwd)))) {
        throw new Error('所属会话或项目仍有 Agent writer 保留，未新建替代后端')
      }
      if (this.capabilityQuarantinedCwds?.has(resolve(cwd))) throw new Error('此项目仍有能力应用收尾未知的后端，未新建替代连接')
    }
    assertStartOwnership()
    const cliPath = this.runtimeFactory?.cliPath() ?? pionRuntimePath()
    const args = await this.backendArgs(cwd, sessionPath)
    // Read failure must reject BEFORE spawning, never silently use default switches.
    const capabilityStore = this.capabilitySettings
    const capabilityPreferences = await capabilityStore?.get()
    this.assertHistoryAvailable()
    assertStartOwnership()
    const subagentViewNonce = randomUUID()
    const questionUiNonce = randomUUID()
    const computerUseAgentNonce = randomUUID()
    let backend!: BackendRecord
    let client!: RpcClient
    const clientOptions = {
      cliPath,
      cwd,
      args,
      env: { PI_CODING_AGENT_DIR: this.sdkPaths().agentDir,
        PION_TOOL_PERMISSION_CONFIG: this.toolPermissionStore.filePath,
        PION_SUBAGENT_SETTINGS_FILE: subagentSettingsFilePath(this.hostUserData()),
        PION_SUBAGENT_VIEW_NONCE: subagentViewNonce,
        PION_QUESTION_SETTINGS_FILE: questionSettingsFilePath(this.hostUserData()),
        PION_QUESTION_UI_NONCE: questionUiNonce,
        [NATIVE_USER_APPEND_ENV]: this.host?.nativeScopedEvents === true ? '1' : '0',
        PION_COMPUTER_USE_AGENT_NONCE: computerUseAgentNonce,
        PION_COMPUTER_USE_AGENT_DEVELOPMENT: this.computerUseAgentHost?.enabled ? '1' : '0',
        ...(this.runtimeFactory ? { PION_POLICY_OWNER_REQUIRED: '1', PION_POLICY_CLIENT_ENTRY: join(dirname(cliPath), 'policy-client.mjs') } : {}),
        ...(capabilityStore ? { PION_CAPABILITY_SETTINGS_FILE: capabilityStore.filePath } : {}) },
      ...(this.runtimeFactory ? { onHostPipe: (stream: Duplex) => {
        backend.startupProcess = (client as unknown as { process: unknown }).process
        if (this.policyPipes.has(client)) throw new Error('Agent 策略管道重复')
        let pipeRetired = false
        // A transfer ID is meaningful only inside this captured FD3 connection.
        const retained = new Map<number, { source: Pick<ReturnType<typeof generatedImageBridgeReceipt>, 'append'>; owner(): void }>()
        const pipe = this.attachOwnedPolicyPipe(stream, {
          cwd,
          assertCurrent: () => {
            if (!backend || this.backendPool.get(key) !== backend || backend.client !== client || backend.historyStopFailed) {
              throw new Error('Agent 策略管道归属已改变')
            }
          },
          authorize: (request, assertPipe) => this.authorizeRuntimeExecution(backend, client, request, assertPipe),
          generatedImageConsumer: header => {
            const observer = this.nativeGeneratedImageObserver
            const tool = backend.nativeToolReceipts?.get(header.toolCallId)
            const runId = backend.activeRunId, backendId = backend.usageBackendId
            const capability = backend.capability, epoch = capability?.epoch
            const path = backend.sessionPath
            const run = runId ? this.runStore.get(runId) : undefined
            const win = this.win, frame = win?.webContents.mainFrame
            const live = backend.liveState, liveId = live?.backendId
            const sdkRoot = this.sdkPaths()
            const runtimeId = header.runtimeId, toolCallId = header.toolCallId
            const generation = this.generatedImageRuntimeGenerations?.get(backend)
            if (!observer || !path || !run?.sessionId || run.cwd !== cwd || run.sessionPath !== path || header.cwd !== cwd
              || run.usageBackendId !== backendId || !tool || tool.name !== IMAGE_GENERATION_TOOL_NAME || tool.parentId || tool.rootId !== toolCallId
              || tool.backendId !== backendId || tool.runId !== runId || !backendId || !liveId) throw new Error('Generated image execution unverified')
            const scope = Object.freeze({ cwd, sessionPath: path, sessionId: run.sessionId })
            const check = () => {
              if (pipeRetired || this.nativeGeneratedImageObserver !== observer || this.host?.nativeScopedEvents !== true
                || !this.nativeBackendAvailable(backend) || this.backendPool.get(key) !== backend || backend.client !== client
                || backend.usageBackendId !== backendId || backend.liveState !== live || live?.backendId !== liveId
                || this.generatedImageRuntimeGenerations?.get(backend) !== generation
                || backend.cwd !== cwd || backend.sessionPath !== path || this.sdkRoot !== sdkRoot
                || backend.capability !== capability || capability?.epoch !== epoch
                || (capability && (capability.noticeClient !== client || capability.notice?.runtimeId !== runtimeId || backend.capabilityNoticeEpoch !== epoch))
                || !win || this.win !== win || win.isDestroyed?.() || win.webContents.isDestroyed?.()
                || win.webContents.mainFrame !== frame || frame?.detached) throw new Error('Generated image source retired')
            }
            const execution = () => {
              check()
              const currentRun = this.runStore.get(tool.runId)
              if (tool.state !== 'running' || backend.activeRunId !== runId || backend.nativeToolReceipts?.get(toolCallId) !== tool
                || !currentRun || currentRun.usageBackendId !== backendId || currentRun.cwd !== cwd
                || currentRun.sessionPath !== path || currentRun.sessionId !== scope.sessionId) {
                throw new Error('Generated image execution retired')
              }
            }
            execution()
            // Close over original source ownership, separately from the short-lived run receipt and byte transfer.
            const source = generatedImageBridgeReceipt(scope, runtimeId, toolCallId, check,
              this.captureGeneratedImageBranch(backend, client, scope))
            let consumed = false
            return Object.assign(async (bytes: Uint8Array, transferId: number) => {
              if (consumed) throw new Error('Generated image source consumed')
              consumed = true
              execution()
              const receipt = Object.freeze({})
              let claimedOwner: (() => void) | undefined
              this.nativeGeneratedImageSources.set(receipt, { scope, bytes, details: header.details, source,
                claim: owner => { claimedOwner = owner } })
              try {
                await observer(receipt, scope)
                const owner = claimedOwner
                if (!owner) throw new Error('Generated image receipt unclaimed')
                owner()
                execution()
                if (retained.has(transferId)) throw new Error('Duplicate generated image transfer')
                source.retained(transferId)
                retained.set(transferId, { source, owner })
              } finally { this.nativeGeneratedImageSources.delete(receipt) }
            }, { assertCurrent: execution })
          },
          generatedImageBind: proof => {
            const pending = retained.get(proof.transferId)
            if (!pending) throw new Error('Generated image retained source missing')
            retained.delete(proof.transferId)
            // FD3 authenticates the append independently of stdout completion
            // order and the lifetime of the original usage/run receipt.
            pending.owner()
            pending.source.append(proof)
          },
          onRetire: () => {
            pipeRetired = true
            retained.clear()
            for (const request of this.pendingRequests.getToolPermissionRequests()) {
              const pending = this.pendingRequests.getToolPermission(request.id)
              if (pending?.scope?.client === client && this.policyPendingScopes.has(request.id)) this.clearToolPermissionRequest(request.id)
            }
          }
        })
        this.policyPipes.set(client, pipe)
      } } : {})
    }
    client = this.runtimeFactory ? this.runtimeFactory.createClient(clientOptions) : new RpcClient(clientOptions)
    backend = {
      key,
      cwd,
      sessionPath,
      client,
      ...(capabilityPreferences ? { capability: { ...newBackendCapabilityState(capabilityPreferences.revision),
        planCommandPath: args[args.indexOf('--extension') + 1] } } : {}),
      liveState: new LiveSessionProjection(),
      subagentViewNonce,
      questionUiNonce,
      computerUseAgentNonce,
      phase: 'starting' as BackendPhase,
      busy: false,
      compacting: false,
      pendingRunIds: [],
      localFollowUps: [],
      directSteering: [],
      subagentsEnabled: DEFAULT_SUBAGENTS_ENABLED,
      companionRunIds: [],
      rawQueue: { steering: [], followUp: [] },
      startPromise: Promise.resolve()
    }
    this.backendPool.add(backend)
    if (sessionPath) this.backendKeysBySessionPath.set(resolve(sessionPath), key)
    this.attachBackendEvents(backend)
    if (this.activeKey === key) this.setActiveBackendStatus()

    const assertInitializationOwned = () => {
      if (this.stopping || this.backendPool.get(key) !== backend || backend.client !== client
        || backend.cwd !== cwd || backend.historyStopFailed) throw new Error('Agent 初始化所属后端已改变')
    }
    let startSucceeded = false
    let noProcessCreated = false
    const startPromise = Promise.resolve().then(() => {
      if (assertRequested) {
        // Admission can retire between pool reservation and the spawn microtask.
        noProcessCreated = true
        assertRequested()
        noProcessCreated = false
      }
      const ownsHandle = Object.prototype.hasOwnProperty.call(client, 'process')
      const nativeStart = VERSION === '1.4.0' && client.start === PINNED_RPC_START
      const before = ownsHandle ? (client as unknown as { process: unknown }).process : undefined
      prepareProcessStart(this.processStopClient(backend))
      try { return client.start() }
      finally {
        backend.startupProcess = Object.prototype.hasOwnProperty.call(client, 'process')
          ? (client as unknown as { process: unknown }).process : undefined
        noProcessCreated = nativeStart && before === null && backend.startupProcess === null
      }
    }).then(async () => {
        startSucceeded = true
        assertInitializationOwned()
        if (this.runtimeFactory) {
          const pipe = this.policyPipes.get(client)
          if (!pipe) throw new Error('Agent 策略管道缺失')
          await pipe.ready
          assertInitializationOwned()
        }
        this.observeSubagentProcessExit(backend)
        // RpcClient.start() only waits 100 ms. The permission and plan
        // extensions can make cold startup longer, so require one successful
        // RPC round trip before exposing this backend as ready.
        const initialState = await client.getState()
        assertInitializationOwned()
        if (initialState.sessionFile && isAbsolute(initialState.sessionFile) && resolve(initialState.sessionFile) === initialState.sessionFile) {
          backend.sessionPath = initialState.sessionFile
          this.backendKeysBySessionPath.set(initialState.sessionFile, key)
          if (!sessionPath && this.activeKey === key) this.activeSessionPath = initialState.sessionFile
        }
        if (sessionPath && initialState.sessionFile !== sessionPath) throw new Error('Agent 初始化返回的会话路径与请求归属不匹配')
        await restoreSessionModelPreference(client, initialState, sessionPath, this.sessionModelPreferences)
        assertInitializationOwned()
        if (backend.capability) {
          const policy = backend.capability
          const latest = await capabilityStore!.get()
          assertInitializationOwned()
          policy.requestedRevision = latest.revision
          try {
            await this.readCapabilityCommands(backend)
            if (!policy.notice || policy.notice.revision > latest.revision) throw new Error('能力运行时初始回执未确认')
            policy.appliedRevision = policy.notice.revision
            policy.state = policy.appliedRevision === latest.revision ? 'applied' : 'pending'
          } catch {
            policy.state = 'failed'
            policy.quarantined = true
          }
        }
        assertInitializationOwned()
        if (this.host?.nativeScopedEvents === true && initialState.sessionFile === backend.sessionPath
          && initialState.sessionId && backend.startupProcess) {
          (this.nativeStderrSources ??= new WeakMap()).set(backend, {
            client, process: backend.startupProcess, path: initialState.sessionFile, id: initialState.sessionId
          })
        }
        backend.startupProcess = undefined
        backend.phase = 'running'
        console.log('[pion] agent subprocess running, session:', sessionPath ?? key)
        if (this.activeKey === key) this.setActiveBackendStatus()
        void this.pushSessionInfo()
        // The exact saved route was verified before native resume. Warming its
        // runtime alone does not change discovery; real persistence events do.
        if (!savedNativeResume) void this.refreshSidebarSessions(false)
      })
      .catch(async (error: unknown) => {
        backend.phase = 'error'
        backend.historyStopFailed = true
        this.markSubagentBackendGone(backend, false)
        this.clearBackendToolPermissionRequests(key)
        this.clearBackendExtensionUiRequests(key)
        let exitConfirmed = false
        try {
          // The SDK may clear its handle during stop. Keep the child captured
          // at invocation, including after a rejected start or a late timeout.
          const didNotSpawn = this.runtimeFactory?.didNotSpawn?.(client) === true
          await this.stopHistoryWriter(backend, startSucceeded || !(noProcessCreated || didNotSpawn))
          exitConfirmed = true
        } catch {
          this.startupQuarantinedCwds ??= new Set()
          this.startupQuarantinedCwds.add(resolve(cwd))
          this.quarantineBackendStop(backend, [sessionPath])
        }
        if (exitConfirmed) {
          this.markSubagentBackendGone(backend, true)
          if (this.backendPool.get(key) === backend) this.backendPool.delete(key)
          for (const path of [sessionPath, backend.sessionPath]) {
            if (path && this.backendKeysBySessionPath.get(resolve(path)) === key) this.backendKeysBySessionPath.delete(resolve(path))
          }
          backend.startupProcess = undefined
        }
        this.pushRunningSessionPaths()
        if (this.activeKey === key) {
          const message = error instanceof Error ? error.message : String(error)
          this.setStatus({ phase: 'error', error: message, cwd })
        }
        throw error
      })
    backend.startPromise = startPromise
    await startPromise
    this.scheduleCapabilityApplications()
    return backend
  }

  /** Serialize starts so concurrent session selections cannot exceed the pool limit. */
  private startBackendWithLimit(
    key: string,
    cwd: string,
    sessionPath?: string,
    assertRequested?: () => void,
    savedNativeResume = false
  ): Promise<BackendRecord> {
    this.assertHistoryAvailable()
    this.assertSessionNotQuarantined(sessionPath)
    const started = this.backendPool.startWithLimit(
      key,
      () => {
        this.assertHistoryAvailable()
        this.assertSessionNotQuarantined(sessionPath)
        return this.createBackend(key, cwd, sessionPath, assertRequested, savedNativeResume)
      },
      () => this.stopping,
      (victim) => { assertRequested?.(); return this.stopBackend(victim) }
    )
    void started.then(() => this.scheduleCapabilityApplications(), () => this.scheduleCapabilityApplications())
    return started
  }

  private async waitForActiveBackend(): Promise<BackendRecord | null> {
    const key = this.activeKey
    if (!key) return null
    const backend = this.backendPool.get(key)
    try {
      if (backend) {
        await backend.startPromise
        return this.activeKey === key ? backend : null
      }
      const pending = this.backendPool.getStart(key)
      if (!pending) return null
      await pending
      return this.activeKey === key ? this.backendPool.get(key) ?? null : null
    } catch {
      return null
    }
  }

  private async ensureActiveBackend(assertRequested?: () => void, savedNativeResume = false): Promise<BackendRecord> {
    assertRequested?.()
    this.assertHistoryAvailable()
    this.assertSessionNotQuarantined(this.activeSessionPath)
    if (this.stopping) throw new Error('agent 正在停止')
    if (this.providerMutationInFlight && !this.providerReloading) {
      throw new Error('提供商配置或认证正在进行，请完成或取消后再启动 Agent')
    }
    const cwd = this.activeCwd ?? this.status.cwd
    if (!cwd) throw new Error('没有活动工作目录')
    if (!this.activeKey) {
      this.activeCwd = resolve(cwd)
      this.activeKey = this.newSessionKey(this.activeCwd)
    }
    const activeCwd = this.activeCwd ?? resolve(cwd)
    this.activeCwd = activeCwd
    let backend = this.backendPool.get(this.activeKey)
    if (!backend) {
      const key = this.activeKey
      const inFlight = this.backendPool.getStart(key)
      if (inFlight) {
        backend = await inFlight
      } else {
        this.setStatus({ phase: 'starting', error: undefined, cwd: activeCwd })
        const start = this.startBackendWithLimit(key, activeCwd, this.activeSessionPath, assertRequested, savedNativeResume)
        backend = await start
      }
    } else {
      await backend.startPromise
      if (this.activeKey === backend.key) this.setActiveBackendStatus()
    }
    this.assertHistoryAvailable()
    this.assertSessionNotQuarantined(backend.sessionPath)
    if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Pion 后再使用此会话')
    if (backend.capability?.quarantined) throw new Error('能力运行时应用收尾未知，后端保持隔离；未自动重启')
    return backend
  }

  private async syncBackendSession(backend: BackendRecord): Promise<void> {
    if (backend.historyMutation || backend.historyStopFailed || backend.capability?.applyPromise || backend.capability?.quarantined) return
    const revision = this.historyRevision
    const client = backend.client
    const state = await client.getState().catch(() => null)
    if (backend.client !== client || revision !== this.historyRevision || backend.historyMutation || backend.historyStopFailed
      || backend.capability?.applyPromise || backend.capability?.quarantined || this.backendPool.get(backend.key) !== backend) return
    if (!state?.sessionFile) return
    const normalizedPath = resolve(state.sessionFile)
    this.bindBackendSession(backend, normalizedPath, state)
    if (backend.sidebarPublishedSessionPath !== normalizedPath) {
      let sessions: SessionMeta[]
      try {
        sessions = await this.listSessions(backend.cwd)
      } catch (error) {
        // Discovery is a secondary projection: an SDK append can invalidate its
        // snapshot after prompt acceptance. Keep the last published rows and
        // retry only on a later event, without changing the dispatch receipt.
        console.warn('[pion] session publication failed:', error)
        return
      }
      // Pi can allocate a path before it writes the JSONL. Retry on subsequent
      // message events until listSessions actually sees the persisted session.
      if (revision === this.historyRevision && this.backendPool.get(backend.key) === backend
        && !backend.historyMutation && !backend.historyStopFailed
        && backend.sessionPath === normalizedPath && sessions.some((session) => resolve(session.path) === normalizedPath)) {
        backend.sidebarPublishedSessionPath = normalizedPath
        this.win?.webContents.send(SESSIONS_CHANNEL, sessions)
      }
    }
  }

  private bindBackendSession(backend: BackendRecord, path: string, state: Pick<SessionInfo, 'sessionId' | 'messageCount'>): void {
    backend.sessionPath = path
    if (state.messageCount > 0) this.usageLedger?.scheduleSession(path)
    if (backend.liveState) this.subagentSessionStore?.bindParent(backend.liveState.backendId, path)
    this.updateRunSession(backend, path, state.sessionId)
    // History reopens only on a changed source signature or explicit mutation.
    this.backendKeysBySessionPath.set(path, backend.key)
    if (this.activeKey === backend.key) this.activeSessionPath = path
    this.pushRunningSessionPaths()
    this.restoreQueuedRuns(backend)
  }

  private hasRunDispatchEvidence(run: RunOperation): boolean {
    return run.dispatchedAt !== undefined || run.agentStartedAt !== undefined || run.tools.length > 0
  }

  /** Only genuinely unsent queued runs return to the live queue on activation.
      Dispatch attempts remain recovery records, never automatic replays. */
  private restoreQueuedRuns(backend: BackendRecord): void {
    if (backend.queueRestored) return
    backend.queueRestored = true
    const sessionPath = backend.sessionPath ? resolve(backend.sessionPath) : undefined
    const queued = this.runStore
      .list({ sessionPath, cwd: sessionPath ? undefined : backend.cwd, limit: 50 })
      .filter((run) => run.state === 'queued')
      .sort((left, right) => left.createdAt - right.createdAt)
    if (queued.length === 0) {
      this.pushQueueSnapshot(backend)
      return
    }
    // Restoring a snapshot supplies no evidence that its previous writer settled.
    backend.queueAutoReady = false
    backend.localFollowUps ??= []
    const existing = new Set(backend.localFollowUps.map((item) => item.runId))
    for (const run of queued) {
      if (this.hasRunDispatchEvidence(run)) {
        this.runStore.update(run.id, (current) => {
          if (current.state !== 'queued') return
          current.state = 'interrupted'
          current.interruptedAt ??= Date.now()
        })
        backend.localFollowUps = backend.localFollowUps.filter((item) => item.runId !== run.id)
        backend.pendingRunIds = backend.pendingRunIds.filter((id) => id !== run.id)
        continue
      }
      if (existing.has(run.id)) continue
      backend.localFollowUps.push({ runId: run.id, text: run.prompt.message, images: run.prompt.images })
    }
    this.pushQueueSnapshot(backend)
  }

  stop(): Promise<void> {
    if (this.stopInFlight) return this.stopInFlight
    this.sessionSelectionGeneration += 1
    const operation = this.stopBackends()
    this.stopInFlight = operation.then(() => { this.stopInFlight = undefined }, error => {
      // A later app-quit retry must keep the same unknown-close receipt.
      if ((error as { closeUnknown?: boolean } | null)?.closeUnknown !== true) this.stopInFlight = undefined
      throw error
    })
    return this.stopInFlight
  }

  private processStopClient(backend: BackendRecord): RpcClient {
    const clients = this.processStopClients ??= new WeakMap()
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

  private quarantineBackendStop(backend: BackendRecord, paths: readonly (string | undefined)[] = []): void {
    if (this.confirmedStoppedBackends?.has(backend)) return
    backend.historyStopFailed = true
    backend.phase = 'error'
    const reservations = this.stoppedBackendReservations ??= new Map()
    let reservation = reservations.get(backend)
    if (!reservation) { reservation = { cwd: resolve(backend.cwd), paths: new Set() }; reservations.set(backend, reservation) }
    for (const path of [backend.sessionPath, ...paths]) if (path) reservation.paths.add(resolve(path))
    ;(this.unconfirmedStoppedWorktreeCwds ??= new Set()).add(reservation.cwd)
    for (const path of reservation.paths) (this.quarantinedSessionPaths ??= new Set()).add(path)
  }

  private detachStoppedBackend(backend: BackendRecord): void {
    const current = this.backendPool.get(backend.key)
    if (current && current !== backend) return
    for (const clear of [() => this.clearBackendToolPermissionRequests(backend.key), () => this.clearBackendExtensionUiRequests(backend.key)]) {
      try { clear() } catch (error) { console.warn('[pion] stopped backend display cleanup failed:', error) }
    }
    if (current === backend) this.backendPool.delete(backend.key)
    for (const [path, key] of this.backendKeysBySessionPath) {
      if (key === backend.key) this.backendKeysBySessionPath.delete(path)
    }
  }

  private releaseStoppedBackend(backend: BackendRecord): void {
    ;(this.confirmedStoppedBackends ??= new WeakSet()).add(backend)
    this.markSubagentBackendGone(backend, true)
    this.retireRuntimeSources(backend)
    const recovery = this.historyStopStatusErrors?.get(backend)
    this.historyStopStatusErrors?.delete(backend)
    const recoverStatus = recovery && !this.stopping && this.backendPool.get(backend.key) === backend
      && backend.client === recovery.client && this.activeKey === backend.key && this.activeCwd === recovery.cwd
      && this.activeSessionPath === recovery.path && this.sessionSelectionGeneration === recovery.generation
      && this.status === recovery.status
    const reservation = this.stoppedBackendReservations?.get(backend)
    this.stoppedBackendReservations?.delete(backend)
    const cwd = resolve(backend.cwd)
    const others = [...(this.stoppedBackendReservations?.values() ?? [])]
    if (!others.some(other => other.cwd === cwd)) {
      this.unconfirmedStoppedWorktreeCwds?.delete(cwd)
      this.startupQuarantinedCwds?.delete(cwd)
      if (![...this.backendPool.values()].some(other => other !== backend && resolve(other.cwd) === cwd && other.capability?.quarantined)) {
        this.capabilityQuarantinedCwds?.delete(cwd)
      }
    }
    for (const path of new Set([...(reservation?.paths ?? []), ...(backend.sessionPath ? [resolve(backend.sessionPath)] : [])])) {
      if (!others.some(other => other.paths.has(path))
        && ![...this.backendPool.values()].some(other => other !== backend && other.sessionPath && resolve(other.sessionPath) === path
          && (other.historyStopFailed || other.capability?.quarantined))) this.quarantinedSessionPaths?.delete(path)
    }
    if (backend.historyStopFailed || this.stopping) this.detachStoppedBackend(backend)
    backend.historyStopFailed = false
    backend.startupProcess = undefined
    try {
      if (recoverStatus) this.setStatus({ phase: 'ready', cwd: recovery.cwd, error: undefined })
      this.pushRunningSessionPaths()
    } catch (error) { console.warn('[pion] stopped backend status publication failed:', error) }
  }

  private pendingWriterOperations(backend: BackendRecord): Promise<unknown>[] {
    return [backend.promptDispatch?.promise, backend.localQueueDispatchPromise,
      ...(backend.steeringDispatchPromises ?? []), ...(backend.controlDispatchPromises ?? []),
      backend.runCompletionPromise, backend.checkpointCreatePromise, backend.checkpointRefreshPromise,
      backend.capability?.commandsPromise, backend.capability?.applyPromise, this.sessionInfoQueries?.get(backend)?.promise,
      ...(this.generatedImageBranchReads?.get(backend) ?? [])]
      .filter((pending): pending is NonNullable<typeof pending> => !!pending)
  }

  private stopBackendWriter(backend: BackendRecord, started = true): Promise<void> {
    const client = backend.client
    if (backend.historyStop) {
      if (backend.historyStop.client !== client) return Promise.reject(Object.assign(new Error('历史写入进程的所属 client 已改变'), { closeUnknown: true }))
      return backend.historyStop.promise
    }
    this.policyPipes?.get(client)?.retire()
    const process = stopWithProcessExitBarrier(this.processStopClient(backend), started)
      .then(() => this.policyPipes?.get(client)?.confirmProcessExit())
    const pending = this.pendingWriterOperations(backend)
    // allSettled keeps every actual owned RPC/checkpoint pending even if shutdown
    // reports an error first. Ordinary RPC rejection is expected after a stop.
    const promise = Promise.allSettled([process, ...pending]).then(results => {
      const unknown = results.find((result, index) => result.status === 'rejected' && (index === 0
        || (result.reason as { closeUnknown?: boolean } | null)?.closeUnknown))
      if (unknown?.status === 'rejected') throw Object.assign(new Error(unknown.reason instanceof Error
        ? unknown.reason.message : 'Agent process/RPC close remains unknown'), { closeUnknown: true, cause: unknown.reason })
      this.releaseStoppedBackend(backend)
    })
    backend.historyStop = { client, promise }
    void promise.catch(() => this.quarantineBackendStop(backend))
    return promise
  }

  private stopHistoryWriter(backend: BackendRecord, started = true): Promise<void> {
    const barrier = this.stopBackendWriter(backend, started)
    // This UI wait may expire. historyStop always retains the deadline-free
    // barrier, allowing a later close to release only this captured incarnation.
    return new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.quarantineBackendStop(backend)
        reject(Object.assign(new Error('Timed out waiting for Agent process/RPC exit and stdio close'), { closeUnknown: true }))
      }, HISTORY_STOP_WAIT_MS)
      void barrier.then(() => { clearTimeout(timer); resolve() }, error => {
        clearTimeout(timer)
        this.quarantineBackendStop(backend)
        reject(error)
      })
    })
  }

  private async stopBackends(): Promise<void> {
    this.revokeComputerUseAgent()
    for (const request of this.pendingRequests.getToolPermissionRequests()) this.pendingRequests.getToolPermission(request.id)?.resolveApproval?.(false)
    this.stopping = true
    // Retire native preflights before awaiting their original start promises.
    const preflightStops = new Map<BackendRecord, Promise<void>>()
    if (this.runtimeFactory) for (const backend of this.backendPool.values()) {
      const client = backend.client
      this.policyPipes?.get(client)?.retire()
      if ((client as unknown as { process?: unknown }).process) {
        void this.stopBackendWriter(backend).catch(() => {})
      } else if (this.runtimeFactory.didNotSpawn?.(client) === true) {
        try { preflightStops.set(backend, Promise.resolve(client.stop())) }
        catch (error) { preflightStops.set(backend, Promise.reject(error)) }
      }
    }
    this.cancelModelProviderAuth()
    const errors: unknown[] = []
    const collect = (results: PromiseSettledResult<unknown>[]): void => {
      errors.push(...results.flatMap(result => result.status === 'rejected' ? [result.reason] : []))
    }
    const stops = new Map<BackendRecord, Promise<void>>()
    const stopOwnedBackend = (backend: BackendRecord): Promise<void> => {
      const existing = stops.get(backend)
      if (existing) return existing
      backend.historyMutation = true
      this.markSubagentBackendGone(backend, false)
      // Persistence and process stop proceed together. Each backend waits only
      // for its own initialization/replacement, never another session's work.
      const interruption = Promise.resolve().then(() => this.interruptBackendRuns(
        backend, 'Pion 已退出；本轮及未发送的排队消息都未自动重放。'))
      const exit = (async () => {
        collect(await Promise.allSettled([preflightStops.get(backend), backend.startPromise, backend.capability?.applyPromise]))
        await this.stopBackendWriter(backend, this.runtimeFactory?.didNotSpawn?.(backend.client) !== true)
        this.detachStoppedBackend(backend)
      })()
      const operation = Promise.allSettled([interruption, exit]).then(collect)
      stops.set(backend, operation)
      return operation
    }
    const pendingStarts = this.backendPool.pendingStarts()
    const work = [...this.backendPool.values()].map(stopOwnedBackend)
    // Starts not yet published in the pool remain reserved and join shutdown
    // when their actual preparation settles; stopping prevents new admission.
    work.push(...pendingStarts.map(async start => { await stopOwnedBackend(await start) }))
    try { this.pendingRequests.clearAll() } catch (error) { errors.push(error) }
    this.activeKey = null
    this.activeCwd = undefined
    this.activeSessionPath = undefined
    // Keep pool/path reservations through the actual process/stdio/RPC close.
    collect(await Promise.allSettled(work))
    const closeUnknown = errors.some(error => (error as { closeUnknown?: boolean } | null)?.closeUnknown)
    this.pushRunningSessionPaths()
    if (!closeUnknown) this.setStatus({ phase: 'stopped', cwd: undefined })
    this.pushRunCheckpoint()
    try { await this.runStore.flush() } catch (error) { errors.push(error) }
    if (errors.length) {
      const unknown = errors.some(error => (error as { closeUnknown?: boolean } | null)?.closeUnknown)
      throw Object.assign(new AggregateError(errors, unknown
        ? 'Agent shutdown close remains unknown' : 'Agent shutdown storage/cleanup failed'), { closeUnknown: unknown })
    }
  }

  /** Prompt when idle, steer when mid-run. Starts only this session's backend. */
  async send(message: string, images: ImageContent[] = [], assertPrepared?: () => void,
    onAccepted?: () => void, onInvoked?: () => void): Promise<void> {
    assertPrepared?.()
    const backend = assertPrepared ? this.getActiveBackend() : await this.ensureActiveBackend()
    assertPrepared?.()
    if (!backend) throw new Error('Native prepared backend unavailable')
    if (capabilityNeedsApplication(backend)) {
      this.enqueueCapturedBackend(backend, null, message, images, onAccepted)
      this.retryKnownCapabilityApplication(backend)
      return
    }
    const lease = this.reserveDispatch(backend)
    const state = await backend.client.getState().catch(() => null)
    assertPrepared?.()
    this.assertDispatchLease(lease)
    this.assertHistoryAvailable()
    if (capabilityNeedsApplication(backend)) {
      this.enqueueCapturedBackend(backend, state, message, images, onAccepted)
      this.retryKnownCapabilityApplication(backend)
      return
    }
    if (state?.isStreaming && !state.isCompacting && !backend.compacting) {
      // Enter uses Pi's steering path, but it is an immediate insertion rather
      // than a user follow-up. Keep it out of the visible queue card.
      const marker = this.markDirectSteering(backend, message)
      const client = backend.client
      const activeRunId = backend.activeRunId
      try {
        await this.dispatchSteering(backend, message, images, marker, undefined, onAccepted, onInvoked)
      } catch (error) {
        // A missing steering receipt does not prove it was never inserted.
        // Keep it hidden as a direct input; do not expose it as a queued retry.
        if (lease.ownsReservation() && backend.client === client && backend.activeRunId === activeRunId) {
          this.interruptOwnedTurn(backend, activeRunId)
        }
        throw error
      }
    } else if (
      state?.isCompacting
      || backend.busy
      || backend.compacting
      || backend.localQueueDispatching
      || backend.localQueueDispatchPromise
      || backend.promptDispatch
      || backend.controlDispatchPromises?.size
      || backend.runCompletionPromise
    ) {
      // Protect the dispatch/compaction transition instead of racing a prompt
      // or trying to steer during compaction. Existing local follow-ups do not
      // force Enter into this branch; an idle backend sends Enter immediately.
      this.enqueueCapturedBackend(backend, state, message, images, onAccepted)
    } else {
      // Reserve the backend before checkpoint/mode preparation. Both calls are
      // asynchronous, and RpcClient.prompt itself returns before agent_start.
      backend.busy = true
      let run: RunOperation | undefined
      try {
        this.resetRunCheckpoint(backend)
        await this.applyDesiredMode(backend, lease)
        this.assertDispatchLease(lease)
        assertPrepared?.()
        run = this.createRun(backend, state, message, images, 'prompt', 'dispatching')
        await this.dispatchPrompt(backend, run.id, message, images, lease, onInvoked, assertPrepared, onAccepted)
      } catch (error) {
        this.recoverPromptFailure(backend, lease, run, error)
        throw error
      }
    }
    await this.syncBackendSession(backend)
    if (this.activeKey === backend.key) {
      await Promise.all([this.pushSessionInfo(), this.refreshSidebarSessions()])
    }
  }

  private enqueueCapturedBackend(backend: BackendRecord, state: Awaited<ReturnType<BackendRecord['client']['getState']>> | null,
    message: string, images: ImageContent[], onAccepted?: () => void): RunOperation {
    if (!this.backendStillOwned(backend)) throw new Error('Agent 会话已关闭')
    if (backend.capability?.quarantined) throw new Error('能力应用收尾未知，输入未发送')
    const idle = capabilityNeedsApplication(backend) && capabilityBackendIdle(backend)
      && !backend.localFollowUps?.length && !backend.pendingRunIds.length
    const run = this.createRun(backend, state, message, images, 'follow-up', 'queued')
    backend.localFollowUps ??= []
    backend.localFollowUps.push({ runId: run.id, text: message, images })
    if (idle) backend.capability!.idleInputRunId = run.id
    onAccepted?.()
    this.pushQueueSnapshot(backend)
    this.dispatchNextLocalFollowUp(backend)
    return run
  }

  private hasFollowUpWork(backend: BackendRecord): boolean {
    return Boolean(capabilityNeedsApplication(backend) || backend.busy || backend.compacting || backend.localQueueDispatching
      || backend.localQueueDispatchPromise || backend.promptDispatch || backend.runCompletionPromise
      || backend.steeringDispatchPromises?.size || backend.controlDispatchPromises?.size || backend.localFollowUps?.length)
  }

  /** Tab appends immediately during a reply; idle Tab starts one new reply. */
  async queue(message: string, images: ImageContent[] = [], assertPrepared?: () => void,
    onAccepted?: () => void, onInvoked?: () => void): Promise<void> {
    assertPrepared?.()
    const backend = assertPrepared ? this.getActiveBackend() : await this.ensureActiveBackend()
    assertPrepared?.()
    if (!backend) throw new Error('Native prepared backend unavailable')
    this.assertHistoryAvailable()
    if (capabilityNeedsApplication(backend)) {
      this.enqueueCapturedBackend(backend, null, message, images, onAccepted)
      this.retryKnownCapabilityApplication(backend)
      return
    }
    if (this.hasFollowUpWork(backend)) {
      // Pure enqueue does not need an SDK state receipt or a dispatch lease.
      // A normal start/settle during an RPC read must not reject a Tab draft,
      // and an occupied RPC must not delay taking its text and image payload.
      this.enqueueCapturedBackend(backend, null, message, images, onAccepted)
      return
    }
    const client = backend.client
    const state = await client.getState().catch(() => null)
    assertPrepared?.()
    if (!this.backendStillOwned(backend) || backend.client !== client) throw new Error('Agent 会话已关闭')
    this.assertHistoryAvailable()
    if (state?.isStreaming || state?.isCompacting || this.hasFollowUpWork(backend)) {
      this.enqueueCapturedBackend(backend, state, message, images, onAccepted)
      return
    }
    // Only actual idle execution reserves a fresh lease, after the state read.
    // Subsequent execution still rejects lifecycle changes; pure queueing does
    // not borrow that stricter execution-generation authority.
    const lease = this.reserveDispatch(backend)
    backend.busy = true
    let run: RunOperation | undefined
    try {
      this.resetRunCheckpoint(backend)
      await this.applyDesiredMode(backend, lease)
      this.assertDispatchLease(lease)
      assertPrepared?.()
      run = this.createRun(backend, state, message, images, 'follow-up', 'dispatching')
      await this.dispatchPrompt(backend, run.id, message, images, lease, onInvoked, assertPrepared, onAccepted)
    } catch (error) {
      this.recoverPromptFailure(backend, lease, run, error)
      throw error
    }
    await this.syncBackendSession(backend)
  }

  async startVerificationRepair(
    sessionPath: string | undefined,
    cwd: string,
    message: string,
    signal?: AbortSignal,
    assertCurrent?: () => void,
    register?: (run: RunOperation) => void,
    sourceRunId?: string
  ): Promise<RunOperation | null> {
    const assertNotCancelled = () => {
      if (signal?.aborted) {
        const error = new Error('验证修复已取消')
        error.name = 'AbortError'
        throw error
      }
      assertCurrent?.()
    }
    assertNotCancelled()
    this.assertHistoryAvailable()
    if (this.providerMutationInFlight || this.messageRevertInFlight) return null
    if (!sessionPath) return null
    const target = resolve(sessionPath)
    const root = resolve(cwd)
    this.assertSessionLoadAllowed(target)
    const key = this.backendKeysBySessionPath.get(target) ?? target
    let backend = this.backendPool.get(key)
    let assertSource: (() => void) | undefined
    if (sourceRunId !== undefined) {
      const source = backend
      if (!source || source.cwd !== root || source.sessionPath !== target || !this.backendStillOwned(source)
        || source.activeRunId || source.queueSettledRunId !== sourceRunId) return null
      const client = source.client
      const generation = source.queueSettledGeneration
      if (generation === undefined || this.dispatchLifecycle(source).generation !== generation) return null
      assertSource = () => {
        if (!this.backendStillOwned(source) || source.client !== client || source.cwd !== root || source.sessionPath !== target
          || source.queueSettledRunId !== sourceRunId || source.queueSettledGeneration !== generation
          || this.dispatchLifecycle(source).generation !== generation) throw new Error('验证修复所属轮次已改变')
      }
      const completion = source.runCompletionPromise
      const prompt = source.promptDispatch
      if (prompt && prompt.runId !== sourceRunId) return null
      // The completion listener only awaits verification admission. The owned
      // verification execution can join this barrier before dispatching repair.
      // FIFO and capability application retain their normal idle checks.
      if (completion || prompt) {
        await Promise.allSettled([completion, prompt?.promise, source.localQueueDispatchPromise])
      }
      assertNotCancelled()
      assertSource()
    }
    if (!backend) {
      const pending = this.backendPool.getStart(key)
      assertNotCancelled()
      backend = await (pending ?? this.startBackendWithLimit(key, root, target))
    } else {
      await backend.startPromise
    }
    assertNotCancelled()
    assertSource?.()
    this.assertHistoryAvailable()
    if (backend.cwd !== root || backend.sessionPath !== target || !this.backendStillOwned(backend)
      || !capabilityBackendIdle(backend) || backend.pendingRunIds.length || backend.localFollowUps?.length
      || this.capabilityHasPendingInteraction(backend) || this.providerMutationInFlight) return null
    const client = backend.client
    const lease = this.reserveDispatch(backend)
    const assertOwner = () => {
      assertNotCancelled()
      assertSource?.()
      this.assertHistoryAvailable()
      this.assertSessionLoadAllowed(target)
      this.assertDispatchLease(lease)
      if (backend.client !== client || backend.cwd !== root || backend.sessionPath !== target
        || this.providerMutationInFlight) throw new Error('验证修复所属后端已改变')
    }
    const state = await client.getState()
    assertOwner()
    if (!capabilityBackendIdle(backend) || backend.pendingRunIds.length || backend.localFollowUps?.length
      || this.capabilityHasPendingInteraction(backend) || state.sessionFile !== target
      || state.isStreaming !== false || state.isCompacting !== false || state.pendingMessageCount !== 0) return null
    // Reserve through preparation and the actual prompt Promise. Cancellation
    // stops admission; it never releases an invoked RPC's receipt early.
    backend.busy = true
    let run: RunOperation | undefined
    try {
      assertOwner()
      this.resetRunCheckpoint(backend)
      assertOwner()
      await this.applyDesiredMode(backend, lease, signal, assertOwner, async () => assertOwner())
      assertOwner()
      run = this.createRun(backend, state, message, [], 'verification-repair', 'dispatching')
      const repair = run
      await this.dispatchPrompt(backend, repair.id, message, [], lease, undefined, () => {
        assertOwner()
        register?.(repair)
      })
      // Preserve the real repair identity for VerificationService even when
      // cancellation arrived after invocation; its signal prevents re-verification.
      if (signal?.aborted) return this.runStore.get(run.id) ?? run
      if (!lease.ownsReservation() || backend.client !== client || backend.cwd !== root || backend.sessionPath !== target) {
        throw new Error('验证修复所属后端已改变')
      }
      await this.syncBackendSession(backend)
      if (signal?.aborted) return this.runStore.get(run.id) ?? run
      if (!lease.ownsReservation() || backend.client !== client || backend.cwd !== root || backend.sessionPath !== target) {
        throw new Error('验证修复所属后端已改变')
      }
      return this.runStore.get(run.id) ?? run
    } catch (error) {
      this.recoverPromptFailure(backend, lease, run, error)
      throw error
    }
  }

  private async applyDesiredMode(
    backend: BackendRecord, lease = this.reserveDispatch(backend), signal?: AbortSignal,
    beforeInvoke?: (ownControl?: Promise<unknown>) => void, recheckState?: () => Promise<void>
  ): Promise<void> {
    signal?.throwIfAborted()
    this.assertDispatchLease(lease)
    const desired = this.desiredModes.get(backend.key) ?? 'build'
    if (backend.modePrimed === desired) return
    if (backend.capability) {
      const commands = await this.readCapabilityCommands(backend)
      signal?.throwIfAborted()
      this.assertDispatchLease(lease)
      if (!backend.capability.planCommandPath || !capabilityCommandFrom(commands, 'plan', backend.capability.planCommandPath)) throw new Error('Pion 计划模式命令来源未确认，未发送命令')
      if (recheckState) await recheckState()
    }
    await this.capabilityControl(backend, () => backend.client.prompt(desired === 'plan' ? '/plan start' : '/plan exit'), undefined, signal, beforeInvoke)
    this.assertDispatchLease(lease)
    backend.modePrimed = desired
  }

  /** Release only an owned positive SDK settle, never an idle state/control response alone. */
  private releaseSettledBackend(backend: BackendRecord, client: BackendRecord['client'],
    generation: number, runId: string | undefined): void {
    if (!runId || !this.backendStillOwned(backend) || backend.client !== client
      || backend.queueSettledRunId !== runId || backend.queueSettledGeneration !== generation
      || this.dispatchLifecycle(backend).generation !== generation || backend.activeRunId
      || backend.compacting || backend.promptDispatch || backend.controlDispatchPromises?.size
      || backend.steeringDispatchPromises?.size || backend.runCompletionPromise
      || backend.checkpointCreatePromise || backend.checkpointRefreshPromise) return
    backend.busy = false
    this.pushRunningSessionPaths()
    this.dispatchNextLocalFollowUp(backend)
  }

  async abort(): Promise<void> {
    this.revokeComputerUseAgent()
    const client = this.client
    const backend = this.getActiveBackend()
    if (!client || !backend) return
    await this.abortBackend(backend, client)
  }

  /** Explicit native control never selects, opens or replaces a runtime. */
  async abortNativeConversation(
    target: { cwd: string; sessionPath: string | null; sessionId: string | null }, expectedBackendId: string
  ): Promise<void> {
    const backend = this.existingNativeBackend(target)
    if (!backend || typeof expectedBackendId !== 'string' || !expectedBackendId
      || backend.liveState?.backendId !== expectedBackendId) throw new Error('Native conversation backend changed')
    const client = backend.client
    const scope = this.captureSessionInfoScope(backend)
    const win = this.win
    const path = target.sessionPath
    const sessionId = target.sessionId
    const owned = () => this.win === win && !win?.isDestroyed?.() && !win?.webContents.isDestroyed?.()
      && this.nativeBackendAvailable(backend) && this.sessionInfoScopeOwned(backend, scope)
      && backend.sessionPath === path && backend.liveState?.backendId === expectedBackendId
    if (!owned()) throw new Error('Native conversation backend is retired')
    const info = await this.querySessionInfo(backend)
    if (!owned() || info?.sessionId !== sessionId || info?.sessionFile !== path) {
      throw new Error('Native conversation identity is unverified')
    }
    this.revokeComputerUseAgent()
    await this.abortBackend(backend, client)
  }

  private async abortBackend(backend: BackendRecord, client: BackendRecord['client']): Promise<void> {
    const lifecycle = this.dispatchLifecycle(backend)
    const generation = lifecycle.generation
    const token = lifecycle.token
    const runId = backend.activeRunId ?? backend.queueSettledRunId
    let accept!: () => void
    let reject!: (error: unknown) => void
    const receipt = new Promise<void>((resolve, fail) => { accept = resolve; reject = fail })
    const pending = backend.controlDispatchPromises ??= new Set()
    // Register before invoking: abort may synchronously emit agent_settled.
    pending.add(receipt)
    backend.busy = true
    try {
      try { void client.abort().then(accept, reject) } catch (error) { reject(error) }
      await receipt
    } finally {
      pending.delete(receipt)
      this.scheduleCapabilityApplications()
      const settledGeneration = backend.queueSettledGeneration
      if (lifecycle.token === token && settledGeneration !== undefined
        && (settledGeneration === generation || settledGeneration === generation + 1)) {
        this.releaseSettledBackend(backend, client, settledGeneration, runId)
      }
    }
  }

  getStderr(): string {
    return this.client?.getStderr() ?? ''
  }

  // ---------------------------------------------------------------- sessions

  async newSession(): Promise<void> {
    this.assertHistoryAvailable()
    if (this.getActiveBackend()?.capability?.quarantined) throw new Error('能力应用实际收尾未知，未创建替代会话')
    if (this.newSessionInFlight) return this.newSessionInFlight
    const operation = this.createNewSession()
    this.newSessionInFlight = operation
    try {
      await operation
    } finally {
      if (this.newSessionInFlight === operation) this.newSessionInFlight = null
      this.scheduleCapabilityApplications()
    }
  }

  private async createNewSession(): Promise<void> {
    this.revokeComputerUseAgent()
    this.sessionSelectionGeneration += 1
    const cwd = this.activeCwd ?? this.status.cwd
    if (!cwd) throw new Error('没有活动工作目录')

    // A fresh session is already usable once its empty backend exists. Do not
    // create another backend/session when the user clicks "new session" again.
    const existing = this.getActiveBackend()
    if (existing) {
      await existing.startPromise
      const currentState = await existing.client.getState().catch(() => null)
      const isEmpty = currentState
        && currentState.messageCount === 0
        && !currentState.isStreaming
        && currentState.pendingMessageCount === 0
      if (isEmpty) {
        await this.pushSessionInfo()
        return
      }
      await this.syncBackendSession(existing)
    }

    this.activeCwd = resolve(cwd)
    this.activeSessionPath = undefined
    this.activeKey = this.newSessionKey(this.activeCwd)
    this.setStatus({ phase: 'ready', error: undefined, cwd: this.activeCwd })
    this.pushRunCheckpoint()
    // A fresh session has no backend until its first prompt. Start it here so
    // model/thinking pickers are usable before the first message is sent.
    await this.ensureActiveBackend()
    await this.pushSessionInfo()
  }

  private openSessionManager(sessionPath: string): SessionManager {
    const target = resolve(sessionPath)
    // Even SDK open() can migrate/repair a file; do not treat it as read-only.
    this.assertSessionNotQuarantined(target)
    const cached = this.sessionManagers.get(target)
    if (cached) return cached
    const manager = SessionManager.open(target)
    this.sessionManagers.set(target, manager)
    this.sessionManagerSignatures.delete(target)
    return manager
  }

  /**
   * Reuse one parsed JSONL manager while the file signature is unchanged.
   * Session switching previously reparsed the same large file for validation,
   * the newest page, and the history index in immediate succession.
   */
  private readonly sessionSourceStats = new Map<string, {
    read: Promise<BigIntStats>
    waiters: number
    removed?: true
    opened?: { manager: SessionManager; signature: string }
  }>()

  private async openCurrentSessionSource(sessionPath: string, assertSourceCurrent?: () => void) {
    assertSourceCurrent?.()
    const target = resolve(sessionPath)
    this.assertSessionNotQuarantined(target)
    // Share the actual stat and keep its observation reachable until each
    // admitted waiter has consumed it, so deletion can retire the observation.
    let pending = this.sessionSourceStats.get(target)
    if (!pending) {
      pending = { read: stat(target, { bigint: true }), waiters: 0 }
      this.sessionSourceStats.set(target, pending)
    }
    pending.waiters++
    try {
      const file = await pending.read
      // SDK open can migrate/repair. Recheck owner and deletion immediately before it.
      this.assertSessionNotQuarantined(target)
      assertSourceCurrent?.()
      if (pending.removed) throw new Error('会话不存在')
      const cached = this.sessionManagers.get(target)
      const cachedSignature = this.sessionManagerSignatures.get(target)
      const opened = pending.opened
      // Reuse a live waiter's migration only for this exact pre-open observation.
      if (opened && cached === opened.manager && cachedSignature === opened.signature) return opened
      const signature = `${file.dev}:${file.ino}:${file.size}:${file.mtimeNs}:${file.ctimeNs}`
      if (cached && cachedSignature === signature) return { manager: cached, signature }
      const manager = SessionManager.open(target)
      this.assertSessionNotQuarantined(target)
      assertSourceCurrent?.()
      if (pending.removed) throw new Error('会话不存在')
      // Keep the pre-open stamp. SDK migration or an external writer may change
      // the file during parsing; the next independent read observes that change.
      this.sessionManagers.set(target, manager)
      this.sessionManagerSignatures.set(target, signature)
      pending.opened = { manager, signature }
      return pending.opened
    } finally {
      if (--pending.waiters === 0 && this.sessionSourceStats.get(target) === pending) this.sessionSourceStats.delete(target)
    }
  }

  private async openCurrentSessionManager(sessionPath: string, assertSourceCurrent?: () => void): Promise<SessionManager> {
    return (await this.openCurrentSessionSource(sessionPath, assertSourceCurrent)).manager
  }

  private activateLogicalSession(sessionPath: string, cwd?: string, selectedManager?: SessionManager): void {
    this.revokeComputerUseAgent()
    const target = resolve(sessionPath)
    this.assertSessionLoadAllowed(target)
    this.activeSessionPath = target
    this.activeKey = this.backendKeysBySessionPath.get(target) ?? target
    this.activeCwd = resolve(cwd ?? this.activeCwd ?? this.status.cwd ?? dirname(target))
    try {
      const manager = selectedManager ?? this.openSessionManager(target)
      const membership = this.captureSessionBranch(target, manager)
      this.desiredModes.set(this.activeKey, membership.mode ??= sessionMode(membership.branch))
    } catch {
      this.desiredModes.set(this.activeKey, 'build')
    }
    this.setActiveBackendStatus()
    this.pushRunCheckpoint()
    const activeBackend = this.getActiveBackend()
    if (activeBackend) this.pushQueueSnapshot(activeBackend)
  }

  private sessionPublicationFacts = new Set<SessionPublicationFact>()

  private createEmptyChildSession(manager: SessionManager, parentSession: string): SessionManager {
    const child = SessionManager.create(manager.getCwd(), manager.getSessionDir())
    child.newSession({ parentSession })
    return child
  }

  private async createPublishedSessionBranch(manager: SessionManager, leafId: string | null,
    nativeIntent?: import('../../shared/desktop-protocol/native-p4-sessions').NativeP4SessionCoreHooks,
    draft: { text: string; images: ImageContent[] } = { text: '', images: [] }
  ) {
    const sourcePath = manager.getSessionFile()
    if (!sourcePath) throw new Error('当前会话尚未持久化')
    const selection = this.sessionSelectionGeneration
    let fact: SessionPublicationFact | undefined
    try {
      const result = await publishSessionChild(manager, retained => {
        if (leafId === null) return this.createEmptyChildSession(manager, resolve(sourcePath))
        try {
          if (!manager.createBranchedSession(leafId)) throw new Error('无法创建分支会话')
          return manager
        } finally {
          if (manager.getSessionFile() !== sourcePath) {
            retained.child = manager
            retained.path = manager.getSessionFile() ? resolve(manager.getSessionFile()!) : undefined
          }
        }
      }, {
        assertCurrent: () => {
          this.assertUsageSelection(selection)
          this.assertSessionLoadAllowed(sourcePath)
          nativeIntent?.assertCurrent()
        },
        beforeMutation: () => { nativeIntent?.beforeMutation() },
        retain: retained => { fact = retained; (this.sessionPublicationFacts ??= new Set()).add(retained) },
        published: evidence => {
          // Journal the actual file before starting the single ledger operation.
          // Its rejection must leave verify/sync/close and committed facts intact.
          nativeIntent?.published?.(evidence)
          fact!.usageCapture = this.captureForkUsage(sourcePath, evidence.path)
          // Observe immediately while file publication continues; await the original
          // Promise below, preserving its failure and the original child fact.
          void fact!.usageCapture.catch(() => {})
        },
        committed: path => {
          nativeIntent?.committed(path)
          const header = fact!.evidence!.header
          nativeIntent?.realTarget({ cwd: resolve(header.cwd), sessionPath: path, sessionId: header.id }, draft.text, draft.images)
        }
      })
      this.sessionManagers.set(result.path, result.manager)
      this.sessionManagerSignatures.delete(result.path)
      const warning = await fact!.usageCapture
      if (warning) nativeIntent?.warning?.(warning)
      this.assertUsageSelection(selection, result.path)
      nativeIntent?.assertCurrent()
      return { ...result, publicationFact: fact!, warning }
    } catch (error) {
      // Failed publication still owns the actual ledger request until it settles.
      // Preserve the primary error; the observed Promise remains in the fact.
      if (fact?.usageCapture) { try { await fact.usageCapture } catch { /* retained original failure */ } }
      if (fact && (fact.child || fact.source || fact.target || fact.stage || fact.directory)) {
        this.quarantinedSessionPaths ??= new Set<string>()
        this.quarantinedSessionPaths.add(resolve(sourcePath))
        if (fact.path) this.quarantinedSessionPaths.add(fact.path)
      }
      throw error
    } finally {
      // SDK branching changes the original manager into the child. The source
      // cache key must never retain that mutated manager, including on failure.
      this.sessionManagers.delete(resolve(sourcePath))
      this.sessionManagerSignatures.delete(resolve(sourcePath))
    }
  }

  private async createForkedSession(manager: SessionManager, entryId: string,
    nativeIntent?: import('../../shared/desktop-protocol/native-p4-sessions').NativeP4SessionCoreHooks,
    images: ImageContent[] = []
  ) {
    const entry = manager.getEntry(entryId)
    if (!entry || entry.type !== 'message' || entry.message.role !== 'user') {
      throw new Error('无效的分叉消息')
    }
    const text = messageText(entry.message as unknown as WireMessage)
    const currentPath = manager.getSessionFile()
    if (!currentPath) throw new Error('当前会话尚未持久化')
    this.assertSessionLoadAllowed(currentPath)
    if (!sessionBranch(manager.getEntries(), manager.getLeafId()).some(candidate => candidate.id === entryId)) {
      throw new Error('分叉消息已离开当前分支')
    }
    const result = await this.createPublishedSessionBranch(manager, entry.parentId, nativeIntent, { text, images })
    this.sessionListCache?.invalidate(manager.getCwd())
    return { ...result, text }
  }

  private assertUsageSelection(generation: number, createdPath?: string): void {
    if (this.stopInFlight || generation !== this.sessionSelectionGeneration) {
      throw new Error(createdPath
        ? `会话副本已创建，但选择已变化，未自动切换。副本路径：${createdPath}`
        : '会话已切换，未继续复制或分叉')
    }
  }

  private async captureForkUsage(sourcePath: string, childPath: string): Promise<string | undefined> {
    if (!this.usageLedger) return
    try {
      // Copy/fork preserve the source; collect it once after SDK creation, then bind the child.
      await this.usageLedger.captureSession(sourcePath)
      const child = await stat(childPath).catch(error => {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
      })
      if (child) await this.usageLedger.captureSession(childPath)
    } catch {
      return `会话副本已创建，用量归档未完成；原会话与副本均已保留。副本路径：${childPath}`
    }
  }

  private async rememberTranscriptModel(sessionPath: string): Promise<void> {
    if (!this.sessionModelPreferences) return
    try {
      const target = resolve(sessionPath)
      this.assertSessionNotQuarantined(target)
      const context = SessionManager.open(target).buildSessionContext()
      if (!context.model) return
      await this.sessionModelPreferences.setSessionModel(target, {
        provider: context.model.provider,
        modelId: context.model.modelId
      })
    } catch (error) {
      // Fork/copy success must not depend on shell metadata persistence.
      console.warn('[pion] unable to remember forked session model:', error)
    }
  }

  /** Fork the selected session without starting or switching a backend. */
  async forkAt(entryId: string): Promise<{ text: string; cancelled: boolean; warning?: string }> {
    this.assertHistoryAvailable()
    if (!this.activeSessionPath) throw new Error('当前会话尚未持久化')
    const selection = this.sessionSelectionGeneration
    const target = resolve(this.activeSessionPath)
    this.sessionManagers.delete(target)
    this.sessionManagerSignatures.delete(target)
    const manager = this.openSessionManager(target)
    this.assertUsageSelection(selection)
    const result = await this.createForkedSession(manager, entryId)
    const usageError = result.warning
    await this.rememberTranscriptModel(result.path)
    this.assertUsageSelection(selection, result.path)
    this.activateLogicalSession(result.path, manager.getCwd())
    await this.pushSessionInfo()
    void this.refreshSidebarSessions()
    this.sessionPublicationFacts.delete(result.publicationFact)
    return { text: result.text, cancelled: false, ...(usageError ? { warning: usageError } : {}) }
  }

  /** Holds a global host-operation gate; not an OS sandbox for external writers. */
  async deleteBranch(
    request: BranchDeleteRequest, ownerId: number, assertExternalIdle: () => void | Promise<void>, nativeHooks?: NativeWorktreeHooks
  ): Promise<BranchDeleteResult> {
    this.assertHistoryAvailable()
    if (!request || typeof request.projectCwd !== 'string' || !request.projectCwd
      || typeof request.cwd !== 'string' || !request.cwd || typeof request.name !== 'string' || !request.name
      || request.projectCwd.length > 4096 || request.cwd.length > 4096 || request.name.length > 512
      || request.projectCwd.includes('\0') || request.cwd.includes('\0') || request.name.includes('\0')
      || typeof assertExternalIdle !== 'function') throw new Error('无效的分支删除参数')
    for (const cwd of [request.cwd, request.projectCwd]) {
      if (!isAbsolute(cwd) || resolve(cwd) !== cwd
        || cwd.split(/[\\/]/).some((part) => part.toLowerCase() === '.git')) {
        throw new Error('工作树路径无效')
      }
    }
    const target = request.cwd
    const project = request.projectCwd
    const generation = this.sessionSelectionGeneration
    const reserved = new Set<BackendRecord>()
    const assertOwner = (): void => {
      if (!this.win || this.win.webContents.id !== ownerId || this.stopping
        || (typeof this.win.isDestroyed === 'function' && this.win.isDestroyed())
        || (typeof this.win.webContents.isDestroyed === 'function' && this.win.webContents.isDestroyed())
        || generation !== this.sessionSelectionGeneration) throw new Error('窗口或会话已变化，未继续删除分支')
      if (target === project) throw new Error('不能删除主工作树')
      if (resolve(this.activeCwd ?? this.status.cwd ?? project) === target
        || (this.getActiveBackend() && resolve(this.getActiveBackend()!.cwd) === target)) {
        throw new Error('请先切换到主工作树再删除')
      }
    }
    const assertIdle = (): void => {
      assertOwner()
      if (this.unconfirmedStoppedWorktreeCwds?.has(target)) {
        throw new Error('旧Agent退出未确认，请重启Pion后再删除')
      }
      if (this.messageRevertInFlight || this.providerMutationInFlight || this.providerReloading
        || this.newSessionInFlight || this.sessionOperationsInFlight > 0 || this.backendPool.pendingStartCount > 0) {
        throw new Error('请等待会话操作完成后再删除分支')
      }
      // Reject other active backends too: this global gate must not invalidate a live dispatch lease.
      for (const backend of this.backendPool.values()) {
        if ((backend.historyStopFailed || backend.capability?.quarantined) && resolve(backend.cwd) === target) {
          throw new Error('旧Agent退出未确认，请重启Pion后再删除')
        }
        if (backend.phase === 'starting' || (backend.busy && !reserved.has(backend))
          || backend.compacting || backend.awaitingRetry || backend.activeRunId
          || backend.pendingRunIds.length > 0 || (backend.localFollowUps?.length ?? 0) > 0
          || (backend.companionRunIds?.length ?? 0) > 0 || (backend.directSteering?.length ?? 0) > 0
          || (backend.rawQueue?.steering.length ?? 0) > 0 || (backend.rawQueue?.followUp.length ?? 0) > 0
          || backend.localQueueDispatching || backend.localQueueDispatchPromise || backend.runCompletionPromise
          || backend.controlDispatchPromises?.size
          || backend.checkpointCreatePromise || backend.checkpointRefreshPromise || backend.subagentsModePending
          || (backend.sessionPath && this.runStore.hasUnsettledSessionRuns(backend.sessionPath))) {
          throw new Error('请等待所有运行、压缩及收尾完成，并清空排队消息后再删除分支')
        }
      }
      // Consult the full ledger, not the bounded UI/statistics list.
      if (this.runStore.hasUnsettledCwdRuns(target)
        || this.getPendingToolPermissionRequests().length > 0 || this.getPendingExtensionUiRequests().length > 0) {
        throw new Error('无法确认运行记录及待处理请求全部空闲，不能删除分支')
      }
    }
    const lifecycleCwds = (): string[] => [
      ...[...this.backendPool.values()].map((backend) => backend.cwd),
      ...(this.unconfirmedStoppedWorktreeCwds ?? []),
      ...[this.activeCwd, this.status.cwd].filter((cwd): cwd is string => typeof cwd === 'string'),
      process.cwd()
    ]
    const assertCanonicalIdle = async (): Promise<void> => {
      assertIdle()
      const paths = lifecycleCwds()
      for (const cwd of paths) {
        if (!isAbsolute(cwd) || resolve(cwd) !== cwd) throw new Error('Agent 工作目录不是规范路径，不能删除分支')
        let canonical: string
        try { canonical = await realpath(cwd) } catch {
          throw new Error('无法确认 Agent 工作目录，请重启Pion后再删除')
        }
        if (canonical !== cwd) throw new Error('Agent 工作目录包含别名或符号链接，不能删除分支')
        assertIdle()
        const current = lifecycleCwds()
        if (current.length !== paths.length || current.some((path, index) => path !== paths[index])) {
          throw new Error('Agent 工作目录已变化，不能删除分支')
        }
      }
      assertIdle()
    }
    const assertDeletionIdle = async (): Promise<void> => {
      await assertCanonicalIdle()
      await assertExternalIdle()
      await assertCanonicalIdle()
    }
    assertIdle()
    this.branchDeletionInFlight = true
    this.historyRevision += 1
    const nativeLease = this.nativeGitMutationScope.getStore()
    if (nativeHooks && nativeLease && nativeLease === this.nativeGitMutationLease) {
      // The actual original deletion transaction owns this exact reservation
      // set. Only its own markers are excluded; SDK/RPC/run facts stay visible.
      this.nativeGitReservedBackends.set(nativeLease, reserved)
    }
    try {
      await assertDeletionIdle()
      // Capture Git/filesystem identities before querying or stopping any backend.
      const commit = await prepareWorktreeBranchDeletion(project, target, request.name, assertDeletionIdle, nativeHooks)
      await assertDeletionIdle()
      const targets = [...this.backendPool.values()].filter((backend) => backend.cwd === target)
      for (const backend of targets) {
        if (backend.phase !== 'running') throw new Error('目标 Agent 未就绪，不能删除分支')
        this.assertSessionNotQuarantined(backend.sessionPath)
        reserved.add(backend)
        backend.historyMutation = true
        this.computerUseAgent?.recheck()
        backend.busy = true
      }
      for (const backend of targets) {
        await assertDeletionIdle()
        const state = await backend.client.getState()
        await assertDeletionIdle()
        if (state.isStreaming || state.isCompacting || state.pendingMessageCount > 0) {
          throw new Error('目标 Agent 仍在运行或有排队消息，不能删除分支')
        }
      }
      for (const backend of targets) {
        await assertDeletionIdle()
        try {
          if ((backend.client as unknown as { process?: unknown }).process === null) {
            throw new Error('旧Agent退出未确认，请重启Pion后再删除')
          }
          this.markSubagentBackendGone(backend, false)
          await this.stopHistoryWriter(backend)
          this.markSubagentBackendGone(backend, true) // guarded non-null real writer barrier above
        } catch (error) {
          this.quarantineBackendStop(backend)
          throw error
        }
        // Remove records only after real process exit, even if owner changed while waiting.
        this.clearBackendToolPermissionRequests(backend.key)
        this.clearBackendExtensionUiRequests(backend.key)
        if (this.backendPool.get(backend.key) === backend) this.backendPool.delete(backend.key)
        if (backend.sessionPath) {
          const path = resolve(backend.sessionPath)
          if (this.backendKeysBySessionPath.get(path) === backend.key) this.backendKeysBySessionPath.delete(path)
          this.sessionManagers.delete(path)
          this.sessionManagerSignatures.delete(path)
        }
        await assertDeletionIdle()
      }
      const result = await commit()
      // A partial Git result is authoritative; do not disguise a completed removal as a failed operation.
      return result
    } finally {
      for (const backend of reserved) {
        backend.historyMutation = false
        backend.busy = false
      }
      this.branchDeletionInFlight = false
      this.historyRevision += 1
    }
  }

  /** Host-only exact native lease. No backend creation, selection or fallback. */
  captureNativeSessionIntent(target: import('../../shared/desktop-protocol/native-conversation').NativeConversationTarget,
    ownerId: number, assertSelection: () => void) {
    const { forkPoints, mutate, rename } = this.captureNativeSessionLease(target, ownerId, assertSelection)
    return { forkPoints, mutate, rename }
  }

  captureNativeRewindIntent(target: import('../../shared/desktop-protocol/native-conversation').NativeConversationTarget,
    ownerId: number, assertSelection: () => void) {
    // Native conversation.select grants view authority without switching the
    // Bridge's legacy active session. Capture the exact existing writer.
    const { prepareRevert, commitRevert, assertRewindIdle } = this.captureNativeSessionLease(target, ownerId, assertSelection, true)
    return { prepareRevert, commitRevert, assertIdle: assertRewindIdle }
  }

  private captureNativeSessionLease(
    target: import('../../shared/desktop-protocol/native-conversation').NativeConversationTarget,
    ownerId: number,
    assertSelection: () => void,
    rewind = false
  ) {
    const backend = rewind ? this.existingNativeBackend(target) : this.getActiveBackend()
    const client = backend?.client
    const generation = this.sessionSelectionGeneration
    target = Object.freeze({ ...target })
    const sessionPath = target.sessionPath
    let mutationUsed = false
    let ownsMutation = false
    const guard = (): void => {
      assertSelection()
      if (!ownsMutation) {
        this.assertHistoryAvailable()
        this.assertSessionLoadAllowed(sessionPath ?? undefined)
      }
      if (this.providerMutationInFlight || this.newSessionInFlight || this.backendPool.pendingStartCount > 0
        || !sessionPath || !target.sessionId || resolve(sessionPath) !== sessionPath
        || !backend || !client || this.stopping || this.win?.webContents.id !== ownerId
        || (rewind ? this.existingNativeBackend(target) !== backend :
          (this.activeSessionPath !== sessionPath || (this.getActiveBackend() !== backend
            && (!ownsMutation || this.getActiveBackend() !== null || this.activeKey !== backend.key))))
        || backend.client !== client
        || this.sessionSelectionGeneration !== generation || backend.phase !== 'running'
        || backend.historyStopFailed || backend.capability?.quarantined || backend.capability?.applyPromise
        || backend.sessionPath !== sessionPath
        || resolve(backend.cwd) !== target.cwd) throw new Error('Native session source retired or unavailable')
    }
    const read = async () => {
      guard()
      const state = await client!.getState()
      guard()
      if (state.sessionId !== target.sessionId || !state.sessionFile || resolve(state.sessionFile) !== sessionPath) {
        throw new Error('Native session source identity changed')
      }
      return state
    }
    const idle = (ownControl?: Promise<unknown>): void => {
      guard()
      const otherControls = [...(backend!.controlDispatchPromises ?? [])].some(work => work !== ownControl)
      if (backend!.busy || backend!.compacting || backend!.awaitingRetry || backend!.activeRunId
        || backend!.pendingRunIds.length || otherControls
        || backend!.localQueueDispatchPromise || backend!.runCompletionPromise
        || backend!.checkpointCreatePromise || backend!.checkpointRefreshPromise || backend!.subagentsModePending
        || (backend!.localFollowUps?.length ?? 0) || (backend!.companionRunIds?.length ?? 0)
        || (backend!.directSteering?.length ?? 0) || (backend!.rawQueue?.steering.length ?? 0)
        || (backend!.rawQueue?.followUp.length ?? 0) || backend!.localQueueDispatching
        || this.runStore.hasUnsettledSessionRuns(sessionPath!)
        || this.getPendingToolPermissionRequests().some(item => item.sessionPath === sessionPath)
        || this.getPendingExtensionUiRequests().some(item => item.sessionPath === sessionPath)) throw new Error('Native session source pending')
    }
    guard()
    return {
      forkPoints: async (): Promise<import('../../shared/desktop-protocol/native-p4-sessions').NativeP4SessionForkPoints> => {
        await read()
        guard()
        const history = await client!.getEntries()
        guard()
        const branch = sessionBranch(history.entries, history.leafId)
        return { leafId: history.leafId, points: branch.flatMap(entry => {
          if (entry.type !== 'message' || entry.message.role !== 'user') return []
          return [{ entryId: entry.id, preview: messageText(entry.message as unknown as WireMessage).slice(0, 2000) }]
        }) }
      },
      assertRewindIdle: () => idle(),
      prepareRevert: async (entryId: string, expectedLeafId: string, assertCurrent: () => void) => {
        const state = await read()
        idle(); assertCurrent()
        if (state.isStreaming || state.isCompacting || state.pendingMessageCount > 0) throw new Error('Native rewind source pending')
        const history = await client!.getEntries()
        idle(); assertCurrent()
        const entry = sessionBranch(history.entries, history.leafId).find(candidate => candidate.id === entryId)
        if (history.leafId !== expectedLeafId || history.entries.filter(candidate => candidate.id === entryId).length !== 1
          || entry?.type !== 'message' || entry.message.role !== 'user') throw new Error('Native rewind entry or leaf changed')
        return readNativeMessageRevert({ cwd: target.cwd, sessionPath: sessionPath!, sessionId: target.sessionId!, entryId, expectedLeafId }, entry)
      },
      commitRevert: async (entryId: string, expectedLeafId: string, proof: NativeMessageRevertProof, assertCurrent: () => void) => {
        if (mutationUsed || proof.cwd !== target.cwd) throw new Error('Native rewind lease unavailable')
        mutationUsed = true
        idle(); assertCurrent()
        return this.revertMessage({ sessionPath: sessionPath!, sessionId: target.sessionId!, entryId, expectedLeafId }, ownerId,
          { proof, assertCurrent, backend: backend!, client: client! })
      },
      mutate: async (operation: 'copy' | 'fork' | 'revert' | 'delete' | 'migrate', args: { entryId?: string; expectedLeafId?: string | null; destinationCwd?: string },
        hooks: import('../../shared/desktop-protocol/native-p4-sessions').NativeP4SessionCoreHooks): Promise<void> => {
        if (operation === 'revert') throw new Error('Native rewind requires a prepared snapshot')
        if (mutationUsed) throw new Error('Native session mutation lease already used')
        mutationUsed = true
        const state = await read()
        guard()
        hooks.assertCurrent()
        if (state.isStreaming || state.isCompacting || state.pendingMessageCount > 0) throw new Error('Native session source pending')
        if (operation === 'delete' || operation === 'migrate') {
          idle()
          ownsMutation = true
          const guarded = { ...hooks, assertCurrent: () => { guard(); hooks.assertCurrent() },
            beforeMutation: () => { guard(); hooks.beforeMutation() } }
          if (operation === 'delete') await this.deleteSession(sessionPath!, guarded)
          else {
            if (!args.destinationCwd) throw new Error('Registered migration destination required')
            await this.migrateSessionToProject(args.destinationCwd, guarded)
          }
        } else {
          await this.withSessionOperation(async () => {
            const history = await client!.getEntries()
            guard()
            if (args.expectedLeafId !== undefined && args.expectedLeafId !== history.leafId) throw new Error('Native source leaf changed')
            idle()
            const guardedHooks = { ...hooks, sourceLeafId: history.leafId,
              assertCurrent: () => { idle(); hooks.assertCurrent() },
              beforeMutation: () => { idle(); hooks.beforeMutation() } }
            if (operation === 'copy') await this.copySession(sessionPath!, guardedHooks)
            else {
              if (!args.entryId) throw new Error('Actual fork entry required')
              await this.forkSession(sessionPath!, args.entryId, guardedHooks)
            }
          })
        }
      },
      rename: (name: string, hooks: { beforeMutation(): void; committed(): void }): Promise<void> => {
        if (mutationUsed) return Promise.reject(new Error('Native session mutation lease already used'))
        mutationUsed = true
        return this.withSessionOperation(async () => {
          const state = await read()
          idle()
          if (state.isStreaming || state.isCompacting || state.pendingMessageCount > 0
            || backend!.controlDispatchPromises?.size) throw new Error('Native session source is pending')
          await this.renameSession(name, sessionPath!, { assertCurrent: idle,
            beforeMutation: ownControl => { idle(ownControl); hooks.beforeMutation() }, committed: hooks.committed })
        })
      }
    }
  }

  /** Failed file/FD transactions retain their original resources and path gates. */
  private nativeSessionFileUnknown = new Set<object>()

  /** Scoped persisted-file branch of the legacy methods. No target SDK startup. */
  private async mutateNativeSessionFile(operation: 'delete' | 'migrate',
    hooks: import('../../shared/desktop-protocol/native-p4-sessions').NativeP4SessionCoreHooks,
    destination?: string): Promise<string | null> {
    hooks.assertCurrent()
    this.assertHistoryAvailable()
    const source = hooks.source.sessionPath
    const backend = this.getActiveBackend()
    if (!source || !hooks.source.sessionId || !backend || backend.sessionPath !== source
      || resolve(backend.cwd) !== hooks.source.cwd || !this.usageLedger) throw new Error('Actual archived native source required')
    const targetCwd = destination === undefined ? undefined : resolve(destination)
    if (operation === 'migrate' && (!destination || targetCwd !== destination || targetCwd === hooks.source.cwd)) throw new Error('Distinct exact migration destination required')
    const targetDir = targetCwd ? this.sessionDirFor(targetCwd) : undefined
    const targetPath = targetDir ? join(targetDir, basename(source)) : undefined
    if (dirname(source) !== this.sessionDirFor(hooks.source.cwd) || targetPath === source) throw new Error('Native session bucket mismatch')
    const removals = this.sessionRemovalPaths ??= new Set<string>()
    if (removals.has(source) || (targetPath && removals.has(targetPath))) throw new Error('Native session file pending')
    const resources: { source?: Awaited<ReturnType<typeof open>>; stage?: Awaited<ReturnType<typeof open>>;
      staged?: string; published?: string; sourceClose?: Promise<void>; stageClose?: Promise<void>;
      removed: boolean; stopAttempted: boolean; stopped: boolean } =
      { removed: false, stopAttempted: false, stopped: false }
    let invoked = false, complete = false
    let publishedStamp: string | undefined
    removals.add(source)
    if (targetPath) removals.add(targetPath)
    this.sessionMigrationInFlight = true
    backend.historyMutation = true
    backend.busy = true
    const stamp = (s: Awaited<ReturnType<typeof stat>>) => `${s.dev}:${s.ino}:${s.size}:${s.mtimeMs}:${s.ctimeMs}`
    try {
      // The common barrier waits original stop, process exit and all stdio close.
      hooks.assertCurrent()
      hooks.beforeMutation(); invoked = true
      resources.stopAttempted = true
      this.markSubagentBackendGone(backend, false)
      await this.stopHistoryWriter(backend)
      resources.stopped = true
      hooks.assertCurrent()
      if (await realpath(source) !== source) throw new Error('Native source path rebound')
      resources.source = await open(source, fsConstants.O_RDONLY | fsConstants.O_NOFOLLOW)
      const before = await resources.source.stat()
      if (!before.isFile() || stamp(before) !== stamp(await stat(source))) throw new Error('Native source stamp changed')
      const content = await resources.source.readFile('utf8')
      const lines = content.split('\n')
      const header = JSON.parse(lines[0]) as { type?: string; id?: string; cwd?: string }
      if (header.type !== 'session' || header.id !== hooks.source.sessionId || header.cwd !== hooks.source.cwd) throw new Error('Native source header changed')
      const sourceCurrent = async () => {
        hooks.assertCurrent()
        if (stamp(before) !== stamp(await resources.source!.stat()) || stamp(before) !== stamp(await stat(source))
          || await realpath(source) !== source) throw new Error('Native source stamp retired')
        hooks.assertCurrent()
      }
      await this.usageLedger.captureSession(source)
      await sourceCurrent()
      if (targetDir && targetPath && targetCwd) {
        this.assertSessionNotQuarantined(targetPath)
        if ([...this.backendPool.values()].some(other => other !== backend && other.sessionPath === targetPath)) throw new Error('Native destination writer occupied')
        // From here failures can follow a real FS mutation. Keep the original journal.
        hooks.beforeMutation(); invoked = true
        await mkdir(targetDir, { recursive: true })
        hooks.assertCurrent()
        if (await realpath(targetDir) !== targetDir) throw new Error('Native destination directory rebound')
        resources.staged = join(targetDir, `.${basename(source)}.${randomUUID()}.tmp`)
        resources.stage = await open(resources.staged, fsConstants.O_WRONLY | fsConstants.O_CREAT | fsConstants.O_EXCL | fsConstants.O_NOFOLLOW, 0o600)
        header.cwd = targetCwd
        lines[0] = JSON.stringify(header)
        await resources.stage.writeFile(lines.join('\n'), 'utf8')
        await resources.stage.sync()
        const stagedIdentity = await resources.stage.stat()
        resources.stageClose = resources.stage.close()
        await resources.stageClose
        resources.stage = undefined
        resources.stageClose = undefined
        await sourceCurrent()
        await link(resources.staged, targetPath)
        resources.published = targetPath
        hooks.committed(targetPath)
        // Retire our extra hard link before capturing the destination stamp:
        // unlink changes this inode's ctime, even while its bytes stay unchanged.
        await unlink(resources.staged)
        resources.staged = undefined
        resources.stage = await open(targetDir, fsConstants.O_RDONLY | fsConstants.O_DIRECTORY | fsConstants.O_NOFOLLOW)
        await resources.stage.sync()
        resources.stageClose = resources.stage.close()
        await resources.stageClose
        resources.stage = undefined
        resources.stageClose = undefined
        // Destination is the exact privately written bytes, with the original SDK ID.
        resources.stage = await open(targetPath, fsConstants.O_RDONLY | fsConstants.O_NOFOLLOW)
        const actual = await resources.stage.stat()
        publishedStamp = stamp(actual)
        const published = await resources.stage.readFile('utf8')
        if (!actual.isFile() || actual.dev !== stagedIdentity.dev || actual.ino !== stagedIdentity.ino || actual.nlink !== 1
          || published !== lines.join('\n') || await realpath(targetPath) !== targetPath
          || stamp(await resources.stage.stat()) !== publishedStamp || stamp(await stat(targetPath)) !== publishedStamp) throw new Error('Published native session changed')
        // Keep this exact verified destination FD through ledger and preferences.
        await this.usageLedger.captureSession(targetPath)
        await sourceCurrent()
        const preference = this.sessionModelPreferences?.getSessionModel(source)
        if (preference) await this.sessionModelPreferences!.setSessionModel(targetPath, preference)
        await sourceCurrent()
        if (stamp(await resources.stage.stat()) !== publishedStamp
          || await realpath(targetPath) !== targetPath || stamp(await stat(targetPath)) !== publishedStamp) throw new Error('Native destination stamp retired')
        resources.stageClose = resources.stage.close()
        await resources.stageClose
        resources.stage = undefined
        resources.stageClose = undefined
      } else { hooks.beforeMutation(); invoked = true }
      await sourceCurrent()
      if (targetPath && (await realpath(targetPath) !== targetPath || stamp(await stat(targetPath)) !== publishedStamp)) throw new Error('Native destination stamp retired')
      hooks.assertCurrent()
      await unlink(source)
      resources.removed = true
      this.forgetRemovedSessionSource(source)
      if (!targetPath) hooks.committed()
      resources.sourceClose = resources.source.close()
      await resources.sourceClose
      resources.source = undefined
      resources.stage = await open(dirname(source), fsConstants.O_RDONLY | fsConstants.O_DIRECTORY | fsConstants.O_NOFOLLOW)
      await resources.stage.sync()
      resources.stageClose = resources.stage.close()
      await resources.stageClose
      resources.stage = undefined
      resources.stageClose = undefined
      if (targetPath && targetCwd) hooks.realTarget({ cwd: targetCwd, sessionPath: targetPath, sessionId: header.id! }, '', [])
      else hooks.newDraft?.(hooks.source.cwd)
      // Metadata failures after unlink retain accepted/partial facts, never retryable.
      if (operation === 'delete') {
        this.deletedSubagentParentPaths ??= new Set<string>()
        this.deletedSubagentParentPaths.add(source)
        this.subagentVisibilityRevision = (this.subagentVisibilityRevision ?? 0) + 1
        this.pushSubagentSessions()
      }
      if (this.unreadSessionPaths.delete(source)) this.pushUnreadSessions()
      await this.sessionModelPreferences?.deleteSessionModel(source)
      this.sessionListCache?.invalidate(hooks.source.cwd)
      if (targetCwd) this.sessionListCache?.invalidate(targetCwd)
      if (targetPath) {
        this.sessionManagers.delete(targetPath)
        this.sessionManagerSignatures.delete(targetPath)
      }
      this.clearBackendToolPermissionRequests(backend.key)
      this.clearBackendExtensionUiRequests(backend.key)
      if (this.backendPool.get(backend.key) === backend) this.backendPool.delete(backend.key)
      if (this.backendKeysBySessionPath.get(source) === backend.key) this.backendKeysBySessionPath.delete(source)
      hooks.completed()
      complete = true
      return targetPath ?? null
    } catch (error) {
      if (resources.stopAttempted && !resources.stopped) { backend.historyStopFailed = true; backend.phase = 'error' }
      if (resources.source && !resources.sourceClose) {
        resources.sourceClose = resources.source.close()
        try { await resources.sourceClose; resources.source = undefined } catch { /* retain original close Promise and FD */ }
      }
      if (invoked || resources.source || resources.stage || (resources.stopAttempted && !resources.stopped)) {
        this.nativeSessionFileUnknown ??= new Set<object>()
        this.nativeSessionFileUnknown.add(resources)
        this.quarantinedSessionPaths ??= new Set<string>()
        this.quarantinedSessionPaths.add(source)
        if (targetPath) this.quarantinedSessionPaths.add(targetPath)
      }
      throw error
    } finally {
      // Clear only a positively completed transaction or a closed pre-mutation rejection.
      if (complete || (!invoked && !resources.source && !resources.stage && (!resources.stopAttempted || resources.stopped))) {
        removals.delete(source)
        if (targetPath) removals.delete(targetPath)
        this.sessionMigrationInFlight = false
        backend.historyMutation = false
        backend.busy = false
      }
    }
  }

  /** Rewind conversation only, with exactly one writer and a durable SDK branch marker. */
  async revertMessage(request: MessageRevertRequest, ownerId: number,
    nativeIntent?: { proof: NativeMessageRevertProof; assertCurrent(): void; backend: BackendRecord; client: BackendRecord['client'] }
  ): Promise<MessageRevertResult> {
    if (!this.win || this.win.webContents.id !== ownerId) throw new Error('只允许所属主窗口撤销消息')
    this.assertHistoryAvailable()
    if (!request || typeof request.sessionPath !== 'string' || !request.sessionPath || request.sessionPath.length > 16_000
      || typeof request.sessionId !== 'string' || !request.sessionId || request.sessionId.length > 200
      || typeof request.entryId !== 'string' || !request.entryId || request.entryId.length > 200
      || (request.expectedLeafId !== null && (typeof request.expectedLeafId !== 'string'
        || !request.expectedLeafId || request.expectedLeafId.length > 200))) throw new Error('无效的消息撤销参数')
    const target = resolve(request.sessionPath)
    const backend = nativeIntent?.backend ?? this.getActiveBackend()
    if (!backend || backend.phase !== 'running' || backend.historyStopFailed || backend.capability?.quarantined
      || (nativeIntent ? this.backendPool.get(backend.key) !== backend || backend.client !== nativeIntent.client
        : this.activeSessionPath !== target)
      || backend.sessionPath !== target) throw new Error('请等待所选会话就绪后再撤销')
    const client = backend.client
    let writerStopped = false
    if (this.stopping || this.providerMutationInFlight || this.newSessionInFlight || this.sessionOperationsInFlight > 0
      || this.backendPool.pendingStartCount > 0
      || backend.busy || backend.compacting || backend.awaitingRetry || backend.activeRunId
      || backend.pendingRunIds.length > 0 || (backend.localFollowUps?.length ?? 0) > 0
      || (backend.companionRunIds?.length ?? 0) > 0 || (backend.directSteering?.length ?? 0) > 0
      || (backend.rawQueue?.steering.length ?? 0) > 0 || (backend.rawQueue?.followUp.length ?? 0) > 0
      || backend.localQueueDispatching || backend.localQueueDispatchPromise || backend.runCompletionPromise
      || backend.controlDispatchPromises?.size
      || backend.checkpointCreatePromise || backend.checkpointRefreshPromise || backend.subagentsModePending
      || this.runStore.hasUnsettledSessionRuns(target)
      || this.getPendingToolPermissionRequests().some((item) => item.sessionPath === target)
      || this.getPendingExtensionUiRequests().some((item) => item.sessionPath === target)) {
      throw new Error('请等待运行、压缩及收尾完成，并清空排队消息后再撤销')
    }
    const generation = this.sessionSelectionGeneration
    const assertOwner = (): void => {
      nativeIntent?.assertCurrent()
      if (this.stopping || this.win?.webContents.id !== ownerId || generation !== this.sessionSelectionGeneration
        || (nativeIntent ? backend.client !== client || backend.sessionPath !== target || resolve(backend.cwd) !== nativeIntent.proof.cwd
          || (writerStopped ? [...this.backendPool.values()].some(writer => writer.sessionPath === target)
            : this.backendPool.get(backend.key) !== backend || backend.phase !== 'running')
          : this.activeKey !== backend.key || this.activeSessionPath !== target)) {
        throw new Error('会话已切换，未撤销消息')
      }
    }
    this.messageRevertInFlight = true
    this.historyRevision += 1
    backend.historyMutation = true
    this.computerUseAgent?.recheck()
    backend.busy = true // reserve against pool eviction; never mark this as an Agent run
    let stoppingWriter = false
    try {
      const state = await client.getState()
      assertOwner()
      if (state.sessionId !== request.sessionId || !state.sessionFile || resolve(state.sessionFile) !== target
        || state.isStreaming || state.isCompacting || state.pendingMessageCount > 0) throw new Error('会话状态已变化，请刷新后重试')
      const history = await client.getEntries()
      assertOwner()
      const branch = sessionBranch(history.entries, history.leafId)
      const position = branch.findIndex((entry) => entry.id === request.entryId
        && entry.type === 'message' && entry.message.role === 'user')
      if (history.leafId !== request.expectedLeafId || position < 0) throw new Error('会话分支已变化，请刷新后重试')
      const mode = sessionMode(branch.slice(0, position))

      if (nativeIntent) {
        await this.usageLedger?.captureSession(target)
        assertOwner()
      }
      // RpcClient.stop() alone can resolve before SIGKILL has actually exited.
      // Do not use a second SessionManager writer until this stronger barrier.
      stoppingWriter = true
      this.markSubagentBackendGone(backend, false)
      await this.stopHistoryWriter(backend)
      writerStopped = true
      this.clearBackendToolPermissionRequests(backend.key)
      this.clearBackendExtensionUiRequests(backend.key)
      if (this.backendPool.get(backend.key) === backend) this.backendPool.delete(backend.key)
      if (this.backendKeysBySessionPath.get(target) === backend.key) this.backendKeysBySessionPath.delete(target)
      this.sessionManagers.delete(target)
      this.sessionManagerSignatures.delete(target)
      assertOwner()
      // Synchronous revalidation + append: no selection/other host mutation can
      // interleave between the final identity check and the durable commit.
      let appendStarted = false
      let result: MessageRevertResult
      try {
        const proof = nativeIntent?.proof
        result = revertSessionMessage(request, proof && { ...proof, beforeAppend: () => {
          proof.beforeAppend()
          appendStarted = true
        } })
      } catch (error) {
        if (appendStarted) {
          // A partial append must not be handed to another SDK writer that can
          // repair/rewrite it. The independent draft recovery remains available.
          (this.quarantinedSessionPaths ??= new Set()).add(target)
        }
        throw error
      }
      // The same persisted parent can have retained children from several
      // process incarnations. Hide every existing incarnation only after the
      // durable commit, not the parent path: a new backend's children belong
      // to the new branch and must remain visible.
      const retained = this.subagentSessionStore?.list().sessions ?? []
      this.hiddenSubagentBackends ??= new Set()
      for (const session of retained) {
        if (session.parentSessionPath === target) this.hiddenSubagentBackends.add(session.backendId)
      }
      if (backend.liveState) this.hiddenSubagentBackends.add(backend.liveState.backendId)
      this.subagentVisibilityRevision = (this.subagentVisibilityRevision ?? 0) + 1
      // Display refresh failure must not turn a committed marker into failed undo.
      try {
        this.pushSubagentSessions()
        this.historyRevision += 1
        this.desiredModes.set(backend.key, mode)
        const latest = this.runStore.list({ sessionPath: target, metricsOnly: true, limit: 1 })[0]
        if (latest) this.runStore.update(latest.id, (run) => {
          run.contextTokens = undefined
          run.contextPressure = undefined
          run.contextUsagePending = true
          run.liveUsage = undefined
        }) // Historical billing and project-file checkpoints remain untouched.
        this.pushRunCheckpoint()
        this.pushRunningSessionPaths()
        if (!nativeIntent) await this.refresh()
      } catch (error) {
        console.warn('[pion] reverted history refresh failed:', error)
      }
      return result
    } catch (error) {
      if (stoppingWriter && !writerStopped) {
        // The SDK may have cleared its process pointer before actual exit. Do
        // not retry from a null pointer or start another writer for this path.
        this.quarantineBackendStop(backend, [target])
        if (backend.historyStopFailed && this.getActiveBackend() === backend && this.activeSessionPath === target
          && generation === this.sessionSelectionGeneration) {
          this.setStatus({ phase: 'error', cwd: backend.cwd,
            error: '无法确认 Agent 已退出；未修改会话。请等待退出收尾后再试。' })
          ;(this.historyStopStatusErrors ??= new WeakMap()).set(backend, {
            client: backend.client, generation, cwd: backend.cwd, path: target, status: this.status
          })
        }
      }
      throw error
    } finally {
      backend.historyMutation = false
      backend.busy = false
      this.messageRevertInFlight = false
      this.historyRevision += 1
      // Recreate only the idle session runtime (never a window or terminal).
      // Restores SDK context/tools/tasks from the selected persisted branch.
      if (!nativeIntent && writerStopped && !this.stopping && this.activeSessionPath === target && this.activeKey === backend.key) {
        void Promise.resolve().then(() => this.ensureActiveBackend())
          .then(() => this.pushSessionInfo()).catch(() => undefined)
      }
    }
  }

  /** Select a session and load its backend once, reusing it on later visits. */
  async switchSession(sessionPath: string): Promise<{ cancelled: boolean }> {
    const selection = await this.selectListedSession(sessionPath)
    if (!selection || selection.generation !== this.sessionSelectionGeneration) return { cancelled: true }
    const { target, generation } = selection
    // Activate the logical session synchronously, then warm its backend in the
    // background. The renderer can read the cached SessionManager immediately
    // instead of waiting for a fresh pi subprocess to boot.
    void this.ensureActiveBackend()
      .then(async () => {
        if (generation !== this.sessionSelectionGeneration || this.activeSessionPath !== target) return
        // Selection does not mutate the session index. Avoid rescanning every
        // project while the renderer is mounting a large conversation.
        await this.pushSessionInfo()
      })
      .catch(() => {
        // The status event contains the startup error for the active session.
      })
    return { cancelled: false }
  }

  /** Shared logical switch. Native callers keep their operation slot through
   * startup instead of scheduling the ordinary detached warm-up. */
  private async selectListedSession(sessionPath: string, native?: {
    cwd: string; sessionId: string; guard(): void
  }): Promise<{ target: string; generation: number } | undefined> {
    if (this.branchDeletionInFlight) throw new Error('正在删除分支，请稍后重试')
    if (this.sessionMigrationInFlight) throw new Error('正在迁移会话，请稍后重试')
    const generation = ++this.sessionSelectionGeneration
    const guard = native && (() => {
      native.guard()
      if (generation !== this.sessionSelectionGeneration) throw new Error('Native conversation selection changed')
    })
    const { path: target, manager } = await this.resolveListedSessionSource(sessionPath, guard)
    guard?.()
    if (generation !== this.sessionSelectionGeneration) return
    const cwd = manager.getCwd()
    if (native && (manager.getHeader()?.id !== native.sessionId || !cwd || !isAbsolute(cwd) || resolve(cwd) !== native.cwd)) {
      throw new Error('Native conversation history identity changed')
    }
    if (!native && this.unreadSessionPaths.delete(target)) this.pushUnreadSessions()
    this.activateLogicalSession(target, cwd || this.activeCwd, manager)
    return { target, generation }
  }

  private branchMembership?: { path: string; manager: SessionManager; count: number; leafId: string | null;
    branch: SessionEntry[]; mode?: AgentMode }

  private captureSessionBranch(path: string, manager: SessionManager, leafId = manager.getLeafId(), count = manager.getEntryCount()): NonNullable<AgentBridge['branchMembership']> {
    const prior = this.branchMembership
    if (prior?.path === path && prior.manager === manager && prior.leafId === leafId && prior.count === count) return prior
    const branch = manager.getBranch() // SDK returns a fresh membership array; entries are borrowed.
    Object.freeze(branch)
    return this.branchMembership = { path, manager, leafId, count, branch }
  }

  private historyMembership?: {
    path: string; manager: SessionManager; signature: string; count: number; leafId: string | null
    snapshot: NativeHistorySourceSnapshot & { readonly contextEntries: readonly SessionEntry[] }
  }

  private forgetRemovedSessionSource(path: string): void {
    this.sessionManagers.delete(path)
    this.sessionManagerSignatures.delete(path)
    if (this.historyMembership?.path === path) this.historyMembership = undefined
    if (this.branchMembership?.path === path) this.branchMembership = undefined
    // The original stat still settles through its existing waiters and cleanup.
    const pending = this.sessionSourceStats?.get(path)
    if (pending) pending.removed = true
  }

  /** Private Node history seam: the ordinary cached SDK manager owns parsing,
   * migration and branch selection. No runtime/client is started by this read. */
  async getSessionHistorySnapshot(sessionPath: string, assertCurrent?: () => void): Promise<NativeHistorySourceSnapshot & { readonly contextEntries: readonly SessionEntry[] }> {
    const assertOpen = () => { if (this.hostServicesClosing) throw new Error('Agent 宿主正在关闭') }
    assertOpen()
    const { manager, signature, path } = await this.withListedSessionOpen(sessionPath, assertCurrent,
      (path, guard) => this.openCurrentSessionSource(path, () => { guard(); assertOpen() }))
    assertCurrent?.()
    assertOpen()
    this.assertSessionLoadAllowed(path)
    // A completed deletion may have dropped its removal slot since the stat.
    // Never install history from a parsed manager that lost its cache ownership.
    if (this.sessionManagers.get(path) !== manager || this.sessionManagerSignatures.get(path) !== signature) {
      throw new Error('会话来源已变化')
    }
    const leafId = manager.getLeafId()
    const count = manager.getEntryCount()
    const prior = this.historyMembership
    if (prior?.path === path && prior.manager === manager && prior.signature === signature
      && prior.count === count && prior.leafId === leafId) return prior.snapshot
    const header = manager.getHeader()
    if (!header) throw new Error('会话不存在')
    // Capture all three memberships synchronously at this exact manager/leaf.
    // SDK owns compaction ordering (and its internal membership scan); the
    // returned entries share SDK objects, including original context-edit targets.
    const entries = Object.freeze([header, ...manager.getEntries()])
    const { branch } = this.captureSessionBranch(path, manager, leafId, count)
    const contextEntries = Object.freeze(manager.buildContextEntries())
    const snapshot = Object.freeze({ sessionId: header.id, entries, branch, contextEntries, leafId, immutableEntries: true as const,
      sourceRevision: `nh1:${createHash('sha256').update(signature).update('\0').update(JSON.stringify(leafId)).digest('hex')}` })
    this.historyMembership = { path, manager, signature, count, leafId, snapshot }
    return snapshot
  }

  /**
   * Resolve a session path without restricting it to the currently selected
   * project. The backend pool is global, so a session from another project or
   * worktree can be selected and reused as well.
   */
  private async resolveListedSession(sessionPath: string, assertCurrent?: () => void): Promise<string> {
    return (await this.resolveListedSessionSource(sessionPath, assertCurrent)).path
  }

  private resolveListedSessionSource(sessionPath: string, assertCurrent?: () => void) {
    return this.withListedSessionOpen(sessionPath, assertCurrent, async (path, guard) => ({
      manager: await this.openCurrentSessionManager(path, guard)
    }))
  }

  private async withListedSessionOpen<T extends { manager: SessionManager }>(sessionPath: string, assertCurrent: (() => void) | undefined,
    openSource: (path: string, guard: () => void) => Promise<T>): Promise<T & { path: string }> {
    const path = resolve(sessionPath)
    const guard = () => { assertCurrent?.(); this.assertSessionLoadAllowed(path) }
    guard()
    let source: T
    try {
      source = await openSource(path, guard)
      guard()
      if (!source.manager.getSessionFile()) throw new Error('会话文件无效')
    } catch (error) {
      if (assertCurrent) {
        assertCurrent()
        throw error
      }
      throw new Error('会话不存在')
    }
    return { ...source, path }
  }

  private async interruptBackendRuns(backend: BackendRecord, message: string): Promise<void> {
    if (backend.usageBackendId) this.computerUseAgent?.revokeBackend(backend.usageBackendId)
    const runIds = new Set([
      backend.activeRunId,
      ...backend.pendingRunIds,
      ...(backend.companionRunIds ?? []),
      ...(backend.localFollowUps ?? []).map((item) => item.runId)
    ].filter((id): id is string => Boolean(id)))
    await Promise.all([...runIds].map(async (id) => {
      const run = this.runStore.get(id)
      if (!run) return
      if (run.state === 'queued') {
        if (run.interruptedAt !== undefined) return
        this.runStore.update(id, (current) => {
          current.interruptedAt = Date.now()
          current.error = current.error ?? message
        })
        return
      }
      await this.runStore.markInterrupted(id, message)
    }))
    await this.runStore.flush()
  }

  private async stopBackend(key: string): Promise<void> {
    this.assertHistoryAvailable()
    const backend = this.backendPool.get(key)
    if (!backend) return
    this.assertSessionNotQuarantined(backend.sessionPath)
    if (backend.historyStopFailed) throw new Error('旧 Agent 退出状态未知，请重启 Pion 后再操作此会话')
    if (backend.capability?.applyPromise || backend.capability?.quarantined) throw new Error('能力应用仍在收尾或状态未知，未停止或重启后端')
    backend.historyMutation = true
    this.computerUseAgent?.recheck()
    try {
      await this.interruptBackendRuns(
        backend,
        'Agent 后端已停止；本轮及未发送的排队消息未自动重放。'
      )
      this.markSubagentBackendGone(backend, false)
      this.clearBackendToolPermissionRequests(key)
      this.clearBackendExtensionUiRequests(key)
      await this.stopHistoryWriter(backend)
      this.detachStoppedBackend(backend)
      this.pushRunningSessionPaths()
    } finally {
      backend.historyMutation = false
    }
  }

  async deleteSession(sessionPath: string,
    nativeIntent?: import('../../shared/desktop-protocol/native-p4-sessions').NativeP4SessionCoreHooks
  ): Promise<DeleteSessionResult> {
    if (nativeIntent) {
      if (sessionPath !== nativeIntent.source.sessionPath) throw new Error('Native deletion source changed')
      await this.mutateNativeSessionFile('delete', nativeIntent)
      return { activeSessionChanged: true }
    }
    this.assertHistoryAvailable()
    const target = await this.resolveListedSession(sessionPath)
    const removals = this.sessionRemovalPaths ??= new Set<string>()
    if (removals.has(target)) throw new Error('会话删除仍在处理，请稍后重试')
    removals.add(target)
    try { return await this.removeArchivedSession(target) }
    finally { removals.delete(target) }
  }

  private async removeArchivedSession(target: string): Promise<DeleteSessionResult> {
    const backendKey = this.backendKeysBySessionPath.get(target) ?? target
    await this.stopBackend(backendKey)

    this.assertSessionNotQuarantined(target)
    // A failed/unknown ledger capture must not silently discard uncollected usage.
    await this.usageLedger?.captureSession(target)
    this.assertSessionNotQuarantined(target)
    if (this.stopInFlight || this.backendPool.pendingStartCount > 0 || this.backendKeysBySessionPath.has(target)
      || [...this.backendPool.values()].some(backend => backend.sessionPath && resolve(backend.sessionPath) === target)) {
      throw new Error('会话已重新启用，未删除')
    }
    await unlink(target)
    const ownerCwd = this.sessionManagers.get(target)?.getCwd()
    this.forgetRemovedSessionSource(target)
    this.deletedSubagentParentPaths ??= new Set()
    this.deletedSubagentParentPaths.add(target)
    this.subagentVisibilityRevision = (this.subagentVisibilityRevision ?? 0) + 1
    this.pushSubagentSessions()
    if (ownerCwd) this.sessionListCache?.invalidate(ownerCwd)
    const wasUnread = this.unreadSessionPaths.delete(target)
    if (wasUnread) this.pushUnreadSessions()
    await this.sessionModelPreferences?.deleteSessionModel(target)
    const active = this.activeSessionPath === target
    if (active) {
      this.activeSessionPath = undefined
      this.activeKey = this.newSessionKey(this.activeCwd ?? this.status.cwd ?? dirname(target))
      this.setStatus({ phase: 'ready', error: undefined, cwd: this.activeCwd })
      this.pushRunCheckpoint()
    }
    await this.pushSessionInfo()
    void this.refreshSidebarSessions()
    return { activeSessionChanged: active }
  }

  async copySession(sessionPath: string,
    nativeIntent?: import('../../shared/desktop-protocol/native-p4-sessions').NativeP4SessionCoreHooks
  ): Promise<{ cancelled: boolean; warning?: string }> {
    this.assertHistoryAvailable()
    const selection = this.sessionSelectionGeneration
    const target = await this.resolveListedSession(sessionPath)
    this.sessionManagers.delete(target)
    this.sessionManagerSignatures.delete(target)
    const manager = this.openSessionManager(target)
    const leafId = manager.getLeafId()
    if (nativeIntent && (nativeIntent.source.sessionPath !== target || nativeIntent.source.sessionId !== manager.getSessionId()
      || nativeIntent.source.cwd !== resolve(manager.getCwd()))) throw new Error('Native copy source header changed')
    if (nativeIntent?.sourceLeafId !== undefined && nativeIntent.sourceLeafId !== leafId) throw new Error('Native copy source leaf changed')
    if (!leafId) return { cancelled: true }
    this.assertUsageSelection(selection)
    this.assertSessionLoadAllowed(target)
    nativeIntent?.assertCurrent()
    const { path, publicationFact, warning: usageError } = await this.createPublishedSessionBranch(manager, leafId, nativeIntent)
    this.sessionListCache?.invalidate(manager.getCwd())
    await this.rememberTranscriptModel(path)
    if (nativeIntent) { nativeIntent.completed(); this.sessionPublicationFacts.delete(publicationFact); return { cancelled: false } }
    this.assertUsageSelection(selection, path)
    this.activateLogicalSession(path, manager.getCwd())
    await this.pushSessionInfo()
    void this.refreshSidebarSessions()
    this.sessionPublicationFacts.delete(publicationFact)
    return { cancelled: false, ...(usageError ? { warning: usageError } : {}) }
  }

  async getSessionForkMessages(sessionPath: string): Promise<ForkMessageOption[]> {
    const target = await this.resolveListedSession(sessionPath)
    const manager = this.openSessionManager(target)
    return manager.getEntries().flatMap((entry) => {
      if (entry.type !== 'message' || entry.message.role !== 'user') return []
      const text = messageText(entry.message as unknown as WireMessage)
      return text ? [{ entryId: entry.id, text }] : []
    })
  }

  async forkSession(
    sessionPath: string,
    entryId: string,
    nativeIntent?: import('../../shared/desktop-protocol/native-p4-sessions').NativeP4SessionCoreHooks
  ): Promise<{ text: string; cancelled: boolean; warning?: string }> {
    this.assertHistoryAvailable()
    const selection = this.sessionSelectionGeneration
    const target = await this.resolveListedSession(sessionPath)
    this.sessionManagers.delete(target)
    this.sessionManagerSignatures.delete(target)
    const manager = this.openSessionManager(target)
    if (nativeIntent && (nativeIntent.source.sessionPath !== target || nativeIntent.source.sessionId !== manager.getSessionId()
      || nativeIntent.source.cwd !== resolve(manager.getCwd()))) throw new Error('Native fork source header changed')
    if (nativeIntent?.sourceLeafId !== undefined && nativeIntent.sourceLeafId !== manager.getLeafId()) throw new Error('Native fork source leaf changed')
    this.assertUsageSelection(selection)
    nativeIntent?.assertCurrent()
    if (nativeIntent && !sessionBranch(manager.getEntries(), manager.getLeafId()).some(entry => entry.id === entryId
      && entry.type === 'message' && entry.message.role === 'user')) throw new Error('Native fork entry is outside current branch')
    // SDK createBranchedSession replaces this manager's entries with the child
    // branch, which excludes the selected user message. Capture its images first.
    const sourceEntry = nativeIntent ? manager.getEntry(entryId) : undefined
    const sourceContent = sourceEntry?.type === 'message' && sourceEntry.message.role === 'user' ? sourceEntry.message.content : []
    const images: ImageContent[] = Array.isArray(sourceContent) ? sourceContent.flatMap(part =>
      part.type === 'image' && typeof part.data === 'string' && typeof part.mimeType === 'string'
        ? [{ type: 'image' as const, data: part.data, mimeType: part.mimeType }] : []) : []
    const result = await this.createForkedSession(manager, entryId, nativeIntent, images)
    const usageError = result.warning
    await this.rememberTranscriptModel(result.path)
    if (nativeIntent) { nativeIntent.completed(); this.sessionPublicationFacts.delete(result.publicationFact); return { text: result.text, cancelled: false } }
    this.assertUsageSelection(selection, result.path)
    this.activateLogicalSession(result.path, manager.getCwd())
    await this.pushSessionInfo()
    void this.refreshSidebarSessions()
    this.sessionPublicationFacts.delete(result.publicationFact)
    return { text: result.text, cancelled: false, ...(usageError ? { warning: usageError } : {}) }
  }

  private async getActiveEntries(
    requestedSessionPath?: string
  ): Promise<{ entries: SessionEntry[]; leafId: string | null } | null> {
    const backend = this.getActiveBackend()
    try {
      if (requestedSessionPath) {
        const { manager, path } = await this.resolveListedSessionSource(requestedSessionPath)
        this.assertSessionLoadAllowed(path)
        return { entries: manager.getEntries(), leafId: manager.getLeafId() }
      }
      const sessionPath = this.activeSessionPath ?? backend?.sessionPath
      if (sessionPath) {
        const manager = this.openSessionManager(sessionPath)
        return { entries: manager.getEntries(), leafId: manager.getLeafId() }
      }
      if (backend) {
        const { entries, leafId } = await backend.client.getEntries()
        return { entries, leafId }
      }
      return { entries: [], leafId: null }
    } catch {
      return null
    }
  }

  async getEntries(): Promise<{ entries: WireEntry[]; leafId: string | null } | null> {
    const result = await this.getActiveEntries()
    if (!result) return null
    let branch: SessionEntry[] = []
    try { branch = sessionBranch(result.entries, result.leafId) } catch { /* Legacy full-tree reads retain unknown timing when ancestry is incomplete. */ }
    const timings = sessionTurnTimings(branch)
    return { entries: result.entries.map(entry => projectAgentDisplay(toWireEntry(stripComputerUseAgentImages(entry), timings.get(entry.id)))), leafId: result.leafId }
  }

  async getHistoryIndex(sessionPath?: string): Promise<SessionHistoryIndex | null> {
    try {
      const backend = this.getActiveBackend()
      const source = sessionPath ? await this.resolveListedSessionSource(sessionPath) : undefined
      const target = source?.path ?? this.activeSessionPath ?? backend?.sessionPath
      if (!target) return null
      const manager = source?.manager ?? await this.openCurrentSessionManager(target)
      this.assertSessionLoadAllowed(target)
      const { branch: entries, leafId } = this.captureSessionBranch(target, manager)
      let ordinal = 0
      let pendingResponse = -1
      const landmarks: SessionHistoryIndex['landmarks'] = []
      entries.forEach((entry, entryIndex) => {
        if (entry.type !== 'message') return
        if (entry.message.role === 'user') {
          ordinal += 1
          const snippet = messageText(entry.message as unknown as WireMessage)
            .replace(/\s+/g, ' ')
            .trim()
            .slice(0, 180)
          landmarks.push({
            entryId: entry.id,
            entryIndex,
            ordinal,
            snippet: snippet || '(空消息)',
            messageTimestamp: messageTimestamp(entry.message as unknown as WireMessage),
            timestamp: String(entry.timestamp)
          })
          pendingResponse = landmarks.length - 1
          return
        }
        if (entry.message.role !== 'assistant' || pendingResponse < 0) return
        const responseSnippet = messageText(entry.message as unknown as WireMessage)
          .replace(/\s+/g, ' ')
          .trim()
          .slice(0, 220)
        if (!responseSnippet) return
        landmarks[pendingResponse] = { ...landmarks[pendingResponse], responseSnippet }
        pendingResponse = -1
      })
      return {
        sessionPath: resolve(target),
        leafId,
        totalEntries: entries.length,
        landmarks
      }
    } catch {
      return null
    }
  }

  async getSessionTaskHistory(sessionPath: string): Promise<SessionTaskRun[]> {
    const target = await this.resolveListedSession(sessionPath)
    const manager = await this.openCurrentSessionManager(target)
    const events: SessionTaskHistoryEvent[] = []

    for (const entry of manager.getBranch()) {
      const customSnapshot = taskHistorySnapshotFromEntry(entry)
      if (customSnapshot !== undefined) {
        events.push({ kind: 'snapshot', ...customSnapshot })
        continue
      }
      if (entry.type !== 'message') continue
      if (entry.message.role === 'user') {
        events.push({
          kind: 'user',
          key: entry.id,
          entryId: entry.id,
          prompt: messageText(entry.message as unknown as WireMessage),
          timestamp: String(entry.timestamp)
        })
        continue
      }
      if (entry.message.role !== 'toolResult') continue
      const message = entry.message as unknown as { toolName?: unknown }
      const snapshot = taskHistorySnapshotFromResult(message.toolName, message)
      if (snapshot !== undefined) events.push({ kind: 'snapshot', ...snapshot })
    }

    return deriveSessionTaskRuns(events)
  }

  async getEntriesPage(
    before?: number,
    limit = 160,
    sessionPath?: string
  ): Promise<SessionEntriesPage | null> {
    const result = await this.getActiveEntries(sessionPath)
    if (!result) return null
    result.entries = sessionBranch(result.entries, result.leafId)
    const timings = sessionTurnTimings(result.entries)

    const total = result.entries.length
    const end = typeof before === 'number' && Number.isFinite(before)
      ? Math.min(Math.max(Math.trunc(before), 0), total)
      : total
    const pageSize = Math.min(Math.max(Math.trunc(limit) || 160, 1), 240)
    let sliceEnd = end
    if (before === undefined) {
      // Only the implicit latest window omits a non-displayable tail. Cursor
      // positions remain physical branch-entry offsets: end still covers that
      // tail, so omitted metadata does not look like another forward page.
      while (sliceEnd > 0) {
        const entry = result.entries[sliceEnd - 1]
        if (entry.type === 'compaction' && typeof entry.summary === 'string') break
        if (entry.type === 'message') {
          const message = entry.message as unknown as WireMessage
          if (message.role === 'user') break
          if (message.role === 'assistant') {
            const error = message.stopReason === 'error'
              || (message.stopReason === undefined && typeof message.errorMessage === 'string'
                && message.errorMessage.trim() !== ''
                && !/^request (?:was )?aborted[.!]?$/i.test(message.errorMessage.trim()))
            const rootCall = messageToolCalls(message).some((call) =>
              typeof call.id === 'string' && typeof call.name === 'string'
              && typeof (call as unknown as Record<string, unknown>).parentToolCallId !== 'string')
            if (messageText(message) !== '' || messageThinking(message) !== '' || error || rootCall) break
          }
        }
        sliceEnd--
      }
    }
    const start = Math.max(0, sliceEnd - pageSize)
    const entries = result.entries.slice(start, sliceEnd)
    const toolResults = filterToolResults(result.entries, toolCallIds(entries))

    return {
      entries: entries.map(entry => projectAgentDisplay(toWireEntry(stripComputerUseAgentImages(entry), timings.get(entry.id)))),
      toolResults: toolResults.map(entry => projectAgentDisplay(toWireEntry(stripComputerUseAgentImages(entry)))),
      start,
      end,
      total,
      leafId: result.leafId,
      mode: sessionMode(result.entries),
      taskSnapshot: sessionTasks(result.entries, result.leafId)
    }
  }

  async getTree(): Promise<PushedTree | null> {
    const backend = this.getActiveBackend()
    try {
      const result = backend?.phase === 'running'
        ? await backend.client.getTree()
        : this.activeSessionPath
          ? (() => {
              const manager = this.openSessionManager(this.activeSessionPath as string)
              return { tree: manager.getTree(), leafId: manager.getLeafId() }
            })()
          : { tree: [], leafId: null }
      return { tree: result.tree.map(toTreeNodeLite), leafId: result.leafId }
    } catch {
      return null
    }
  }

  // ---------------------------------------------------------------- commands & modes

  async getCommands(): Promise<SlashCommandInfo[]> {
    const merged = new Map(BUILTIN_SLASH_COMMANDS.map((command) => [command.name, command]))
    const backend = await this.waitForActiveBackend()
    if (!backend) return [...merged.values()]
    try {
      const commands = await this.readCapabilityCommands(backend)
      for (const { name, description, source } of commands) {
        if (name === CAPABILITY_RUNTIME_COMMAND) continue
        if (!merged.has(name)) merged.set(name, { name, description, source })
      }
    } catch {
      // Built-ins remain available even while extension command discovery fails.
    }
    return [...merged.values()]
  }

  async setYoloMode(enabled: boolean, nativeGuard?: { assertCurrent(): void; assertIdle(ownBusy?: boolean): void }): Promise<void> {
    nativeGuard?.assertIdle()
    if (enabled) this.revokeComputerUseAgent()
    const key = this.activeKey
    if (!key) throw new Error('没有活动会话')
    if (enabled) this.yoloSessions.add(key)
    else this.yoloSessions.delete(key)
    // Native metadata is memory-only; legacy refresh behavior stays unchanged.
    if (!nativeGuard) void this.pushSessionInfo()
  }

  private clearSubagentPermissions(backend: BackendRecord): void {
    for (const request of this.getPendingToolPermissionRequests()) {
      const pending = this.pendingRequests.getToolPermission(request.id)
      if (!request.subagent || pending?.backendKey !== backend.key) continue
      if (!pending.resolveApproval) this.respondToExtensionUi(backend.client, pending.extensionRequestId, { value: 'deny' })
      this.clearToolPermissionRequest(request.id)
    }
  }

  async setSubagentsMode(enabled: boolean, sessionId: string, ownerId: number): Promise<void> {
    this.assertHistoryAvailable()
    if (this.win?.webContents.id !== ownerId) throw new Error('只允许所属主窗口切换子代理')
    if (typeof enabled !== 'boolean' || typeof sessionId !== 'string' || !sessionId || sessionId.length > 200) throw new Error('子代理开关参数无效')
    const backend = this.getActiveBackend()
    if (!backend) throw new Error('会话尚未就绪')
    if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Pion 后再使用此会话')
    if (backend.subagentsModePending) throw new Error('子代理开关正在切换')
    backend.subagentsModePending = true
    try {
      await backend.startPromise
      const client = backend.client
      const generation = this.dispatchLifecycle(backend).generation
      const [state, commands] = await Promise.all([client.getState(), client.getCommands()])
      if (!this.backendStillOwned(backend) || backend.client !== client
        || this.dispatchLifecycle(backend).generation !== generation) throw new Error('会话运行状态已改变，请重试')
      if (this.activeKey !== backend.key || state.sessionId !== sessionId) throw new Error('会话已切换，请重试')
      if (backend.capability?.quarantined || backend.capability?.applyPromise) throw new Error('能力运行时尚未确认可用')
      if (enabled && this.capabilitySettings) {
        const preferences = await this.capabilitySettings.get()
        if (!this.backendStillOwned(backend) || backend.client !== client || this.activeKey !== backend.key
          || this.dispatchLifecycle(backend).generation !== generation) throw new Error('会话已切换，请重试')
        if (!capabilityEnabled(preferences, 'tool:pion_subagents', 'subagent')) throw new Error('子代理已在全局能力设置中关闭')
      }
      if (enabled && (backend.busy || backend.compacting || state.isStreaming || state.isCompacting)) throw new Error('请等待当前执行完成后开启子代理')
      if (enabled && this.desiredModes.get(backend.key) === 'plan') throw new Error('计划模式不启用编码子代理')
      if (this.capabilitySettings ? !capabilityCommandFrom(commands, 'pion-subagents', '<inline:pion-subagents>')
        : !commands.some((command) => command.name === 'pion-subagents')) throw new Error('当前运行时不支持已确认来源的内置子代理')
      await this.capabilityControl(backend, () => client.prompt(enabled ? '/pion-subagents on' : '/pion-subagents off'))
      if (!this.backendStillOwned(backend) || backend.client !== client) return
      backend.subagentsEnabled = enabled
      if (this.capabilitySettings) await this.readCapabilityCommands(backend).catch(() => undefined)
      if (!enabled) this.clearSubagentPermissions(backend)
      if (this.activeKey === backend.key) await this.pushSessionInfo()
    } finally {
      backend.subagentsModePending = false
      this.scheduleCapabilityApplications()
    }
  }

  async setMode(mode: AgentMode, nativeGuard?: { assertCurrent(): void; assertIdle(ownBusy?: boolean): void; ownsBackend(): boolean }): Promise<void> {
    nativeGuard?.assertIdle()
    if (mode === 'plan') this.revokeComputerUseAgent()
    this.assertHistoryAvailable()
    const key = this.activeKey
    if (!key) throw new Error('没有活动会话')
    const backend = this.getActiveBackend()
    if (!backend) {
      this.desiredModes.set(key, mode)
      return
    }
    if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Pion 后再使用此会话')
    await backend.startPromise
    nativeGuard?.assertIdle()
    const lease = this.reserveDispatch(backend)
    const currentState = await backend.client.getState().catch(error => { if (nativeGuard) throw error; return null })
    nativeGuard?.assertIdle()
    this.assertDispatchLease(lease)
    this.assertHistoryAvailable()
    if (nativeGuard && (!currentState || currentState.sessionFile !== backend.sessionPath
      || currentState.sessionId !== this.sessionInfoSnapshots?.get(backend)?.info.sessionId
      || currentState.pendingMessageCount)) throw new Error('Native mode state unverified')
    if (
      backend.busy
      || backend.compacting
      || backend.localQueueDispatching
      || backend.runCompletionPromise
      || (backend.localFollowUps?.length ?? 0) > 0
      || currentState?.isStreaming
      || currentState?.isCompacting
    ) {
      throw new Error('当前会话正在运行，请等待完成或中止后再切换工作模式')
    }
    backend.busy = true
    try {
      nativeGuard?.assertCurrent()
      const commands = await backend.client.getCommands()
      nativeGuard?.assertIdle(true)
      this.assertDispatchLease(lease)
      if (nativeGuard && !backend.capability?.planCommandPath) throw new Error('Native plan source unverified')
      if (backend.capability ? !backend.capability.planCommandPath || !capabilityCommandFrom(commands, 'plan', backend.capability.planCommandPath)
        : !commands.some((command) => command.name === 'plan')) {
        throw new Error('Pion 计划模式未加载')
      }
      await this.capabilityControl(backend, () => backend.client.prompt(mode === 'plan' ? '/plan start' : '/plan exit'),
        undefined, undefined, nativeGuard ? () => {
          nativeGuard.assertCurrent()
          this.assertDispatchLease(lease)
        } : undefined)
      // A successful command is a backend fact even after the UI intent retires.
      // Never write it onto a replacement runtime or a different branch.
      if (nativeGuard) {
        if (nativeGuard.ownsBackend() && lease.ownsReservation()) {
          this.desiredModes.set(key, mode)
          backend.modePrimed = mode
        }
        nativeGuard.assertCurrent()
      } else {
        this.assertDispatchLease(lease)
        this.desiredModes.set(key, mode)
        backend.modePrimed = mode
      }
    } finally {
      // A command can launch independent extension work. Its events own busy,
      // even if the command's own disposition is handled.
      if (lease.owns()) {
        backend.busy = false
      }
      if (this.backendStillOwned(backend) && !backend.busy && !backend.compacting && !backend.localQueueDispatching && backend.queueAutoReady === true && !backend.runCompletionPromise && (backend.localFollowUps?.length ?? 0) > 0) {
        this.dispatchNextLocalFollowUp(backend)
      }
    }
  }

  // ---------------------------------------------------------------- models

  private nativeExistingModelSnapshot?: { assertCurrent(): void; models: { provider: string; id: string }[] }

  /** Composition-only public metadata: never enters the lazy authentication factory. */
  readNativeExistingSubagentModels(): { provider: string; id: string }[] | null {
    const snapshot = this.nativeExistingModelSnapshot
    if (!snapshot) return null
    try { snapshot.assertCurrent() } catch { return null }
    return snapshot.models.map(model => ({ ...model }))
  }

  /** Accepted cached session facts only; never queries or prepares a backend. */
  cachedNativeTaskScope(target: Pick<NativeConversationTarget, 'cwd' | 'sessionPath' | 'sessionId'>, assertCurrent: () => void): import('../../shared/desktop-protocol/native-p4-tasks').NativeP4TaskScope | null {
    assertCurrent()
    let backend: BackendRecord | null
    try { backend = this.existingNativeBackend(target) } catch { assertCurrent(); return null }
    if (!backend) return null
    const cached = this.sessionInfoSnapshots?.get(backend)
    const display = backend.liveState
    if (!cached || !display || !this.sessionInfoScopeOwned(backend, cached)
      || cached.revision !== this.historyRevision || cached.sessionPath !== target.sessionPath
      || cached.info.sessionFile !== target.sessionPath || cached.info.sessionId !== target.sessionId
      || !target.sessionId || !target.sessionPath || !Number.isSafeInteger(display.revision) || display.revision < 0) return null
    assertCurrent()
    return { cwd: backend.cwd, sessionPath: target.sessionPath, sessionId: target.sessionId,
      backendId: display.backendId, ...(backend.usageBackendId ? { usageBackendId: backend.usageBackendId } : {}), revision: display.revision }
  }

  /** Only the captured FD3 connection's owned-factory full branch receipt.
   * Reading stays pure memory and never restores tool/permission/usage events. */
  readNativeTaskSnapshot(scope: NativeP4TaskScope): { scope: NativeP4TaskScope; tasks: readonly import('../../shared/types').SessionTask[] } | undefined {
    const current = this.cachedNativeTaskScope(scope, () => undefined)
    if (!current || current.backendId !== scope.backendId || current.revision !== scope.revision
      || current.usageBackendId !== scope.usageBackendId) return undefined
    const backend = this.existingNativeBackend(scope)
    if (!backend || (backend.capability && capabilityNeedsApplication(backend))) return undefined
    const receipt = this.policyPipes.get(backend.client)?.readNativeTasks()
    if (!receipt || receipt.cwd !== scope.cwd || receipt.sessionPath !== scope.sessionPath
      || receipt.sessionId !== scope.sessionId) return undefined
    const capability = backend.capability
    if (capability && (capability.noticeClient !== backend.client
      || backend.capabilityNoticeEpoch !== capability.epoch || capability.notice?.runtimeId !== receipt.runtimeId)) return undefined
    return { scope: { ...current }, tasks: receipt.tasks }
  }

  /** The host guard owns native selection (it may differ from the Bridge's
   * foreground session). Read the exact selected runtime's tree and leaf from
   * its existing RPC; never start a backend or substitute persisted history. */
  private captureGeneratedImageBranch(backend: BackendRecord, client: RpcClient, scope: GeneratedImageScope): GeneratedImageBranchReader {
    const read: GeneratedImageBranchReader = async (target, assertCurrent) => {
      const selection = this.sessionSelectionGeneration, history = this.historyRevision
      const projection = backend.liveState, revision = projection?.revision
      if (!projection) throw new Error('Generated image branch unavailable')
      const check = () => {
        assertCurrent()
        this.assertHistoryAvailable()
        if (this.existingNativeBackend(target) !== backend || backend.client !== client
          || this.sessionSelectionGeneration !== selection || this.historyRevision !== history
          || backend.liveState !== projection || projection.revision !== revision) throw new Error('Generated image branch changed')
      }
      const checkState = (state: Awaited<ReturnType<RpcClient['getState']>>) => {
        check()
        if (state.sessionFile !== scope.sessionPath || state.sessionId !== scope.sessionId) throw new Error('Generated image session changed')
      }
      check()
      const before = await client.getState(); checkState(before)
      const snapshot = await client.getEntries(); check()
      const after = await client.getState(); checkState(after)
      if (before.messageCount !== after.messageCount) throw new Error('Generated image branch changed')
      // Take the final leaf from the original SDK again, including on the
      // host's post-preview verification. A state read alone has no leaf ID.
      const current = await client.getEntries(); check()
      if (snapshot.leafId !== current.leafId || snapshot.entries.length !== current.entries.length) {
        throw new Error('Generated image branch changed')
      }
      return { entries: current.entries, leafId: current.leafId, assertCurrent: check }
    }
    return (target, assertCurrent) => {
      let reads = this.generatedImageBranchReads.get(backend)
      if (!reads) this.generatedImageBranchReads.set(backend, reads = new Set())
      const pending = reads
      // Register before dispatch; stopping waits for the actual read to settle.
      const operation = Promise.resolve().then(() => read(target, assertCurrent))
      pending.add(operation)
      const release = () => { pending.delete(operation) }
      void operation.then(release, release)
      return operation
    }
  }

  /** Private one-shot claim. The Store receives only the captured FD3 source. */
  captureNativeGeneratedImageClaim(target: NativeConversationTarget, assertCurrent: () => void): NativeGeneratedImageClaimer | null {
    assertCurrent()
    if (this.host?.nativeScopedEvents !== true) return null
    const { cwd, sessionPath, sessionId } = target
    return receipt => {
      // Destructive consume precedes admission, including stale-owner rejection.
      const transported = this.nativeGeneratedImageSources.get(receipt)
      this.nativeGeneratedImageSources.delete(receipt)
      assertCurrent()
      if (!transported || transported.scope.cwd !== cwd || transported.scope.sessionPath !== sessionPath
        || transported.scope.sessionId !== sessionId) return undefined
      const { assertCurrent: sourceCurrent, toolCallId, verifyBinding } = transported.source
      sourceCurrent()
      transported.claim(assertCurrent)
      return { cwd, bytes: transported.bytes, details: transported.details, toolCallId, verifyBinding,
        assertCurrent: this.generatedImageOwnerGuard(assertCurrent, sourceCurrent) }
    }
  }

  private generatedImageOwnerGuard(owner: () => void, source: () => void): () => void {
    return () => { owner(); source() }
  }

  /** Pure-memory metadata over an exact existing backend. No ensure/start path. */
  captureNativeModeControl(target: NativeConversationTarget, assertCurrent: () => void): NativeP4ModeLease | null {
    const scope = this.cachedNativeTaskScope(target, assertCurrent)
    if (!scope) return null
    const backend = this.existingNativeBackend(target)!
    const client = backend.client, win = this.win, frame = win?.webContents.mainFrame
    const capability = backend.capability, epoch = capability?.epoch
    const cwd = backend.cwd, path = backend.sessionPath, backendId = scope.backendId, sessionId = target.sessionId
    const selection = this.sessionSelectionGeneration
    const trust = JSON.stringify(this.getProjectTrust(cwd))
    const ownsBackend = () => this.nativeBackendAvailable(backend) && backend.client === client
      && backend.cwd === cwd && backend.sessionPath === path && backend.liveState?.backendId === backendId
      && backend.capability === capability && capability?.epoch === epoch
    const check = () => {
      assertCurrent()
      const cached = this.sessionInfoSnapshots?.get(backend)
      if (!ownsBackend() || !win || this.win !== win || win.isDestroyed?.() || win.webContents.isDestroyed?.()
        || win.webContents.mainFrame !== frame || frame?.detached
        || !cached || !this.sessionInfoScopeOwned(backend, cached) || cached.info.sessionId !== sessionId
        || cached.info.sessionFile !== path || cached.revision !== this.historyRevision
        || JSON.stringify(this.getProjectTrust(cwd)) !== trust) throw new Error('Native mode target retired')
    }
    const active = () => this.getActiveBackend() === backend && this.activeCwd === cwd && this.activeSessionPath === path
    let pending: Promise<void> | undefined
    const controls = backend.controlDispatchPromises ??= new Set()
    const assertActive = () => {
      check(); this.assertHistoryAvailable()
      if (!active() || this.sessionSelectionGeneration !== selection
        || this.providerMutationInFlight || this.providerReloading || this.newSessionInFlight) throw new Error('Native mode control target inactive')
      if (capability && capabilityNeedsApplication(backend)) throw new Error('Native mode control requires capability idle')
    }
    const assertIdle = (ownBusy = false) => {
      assertActive()
      if (!capabilityBackendIdle({ ...backend, ...(ownBusy ? { busy: false } : {}),
        controlDispatchPromises: new Set([...controls].filter(work => work !== pending)) })
        || backend.pendingRunIds.length || backend.localFollowUps?.length || this.capabilityHasPendingInteraction(backend)
        || (capability && capabilityNeedsApplication(backend))) throw new Error('Native mode control requires actual idle')
    }
    const mutate = (kind: 'plan' | 'yolo', enabled: boolean): Promise<void> => {
      if (typeof enabled !== 'boolean' || pending) throw new Error('Native mode control unavailable')
      assertIdle()
      const work = Promise.resolve().then(async () => {
        assertIdle()
        const guard = { assertCurrent: assertActive, assertIdle, ownsBackend }
        if (kind === 'plan') await this.setMode(enabled ? 'plan' : 'build', guard)
        else await this.setYoloMode(enabled, guard)
        assertActive()
      })
      pending = work
      controls.add(work)
      const release = () => {
        controls.delete(work)
        if (pending === work) pending = undefined
        this.scheduleCapabilityApplications()
        if (ownsBackend() && backend.queueAutoReady === true) this.dispatchNextLocalFollowUp(backend)
      }
      void work.then(release, release)
      return work
    }
    check()
    return { assertCurrent: check, assertMutable: () => assertIdle(), read: () => {
      check()
      return { backendId, mode: backend.modePrimed ?? null,
        yolo: this.yoloSessions.has(backend.key), active: active() && this.sessionSelectionGeneration === selection }
    }, setPlan: enabled => mutate('plan', enabled), setYolo: enabled => mutate('yolo', enabled) }
  }

  private nativeCommandReceipts = new WeakMap<BackendRecord, import('../../host/native/business/commands').NativeP4CommandLease>()

  /** Cached command fences remain usable by their own retained export. The
   * original export API separately excludes new readers/operations and checks
   * actual idle; this exception grants no new SDK or mutation entry point. */
  private assertNativeCommandTarget(backend: BackendRecord): void {
    if (!this.sessionCommandExportInFlight || !backend.sessionExportPending) {
      this.assertHistoryAvailable()
      return
    }
    if (this.hostServicesClosing || this.sessionMigrationInFlight || this.branchDeletionInFlight || this.messageRevertInFlight
      || (this.capabilitySettings && [...this.backendPool.values()].some(owner => owner.capability?.applyPromise))) {
      throw new Error('Native command host mutation pending')
    }
  }

  /** Pure cache capture. A receipt exists only after explicit existing-SDK prepare. */
  captureNativeCommandLease(target: NativeConversationTarget, assertCurrent: () => void): import('../../host/native/business/commands').NativeP4CommandLease | null {
    assertCurrent()
    if (!target.sessionId || !target.sessionPath) return null
    const backend = this.existingNativeBackend(target)
    if (!backend || this.getActiveBackend() !== backend) return null
    const lease = this.nativeCommandReceipts?.get(backend)
    if (!lease || lease.scope.cwd !== target.cwd || lease.scope.sessionPath !== target.sessionPath
      || lease.scope.sessionId !== target.sessionId || lease.scope.selectionRevision !== target.selectionRevision) return null
    try { lease.assertCurrent() } catch { assertCurrent(); return null }
    return { ...lease, assertCurrent: () => { assertCurrent(); lease.assertCurrent() },
      assertIdle: ownControl => { assertCurrent(); lease.assertIdle(ownControl) },
      compact: (instructions, assertOperationCurrent = () => {}) => {
        const beforeMutation = () => { assertOperationCurrent(); assertCurrent() }
        beforeMutation(); return lease.compact(instructions, beforeMutation)
      } }
  }

  /** User-requested metadata only, never ensures a backend or reads a session file. */
  async prepareNativeCommandLease(target: NativeConversationTarget, assertCurrent: () => void): Promise<import('../../host/native/business/commands').NativeP4CommandLease | null> {
    assertCurrent()
    if (!target.sessionId || !target.sessionPath) return null
    const sessionId = target.sessionId
    const backend = this.existingNativeBackend(target)
    if (!backend || this.getActiveBackend() !== backend || !backend.liveState) return null
    const client = backend.client, win = this.win, frame = win?.webContents.mainFrame
    const capability = backend.capability, epoch = capability?.epoch
    const cwd = backend.cwd, path = backend.sessionPath, backendId = backend.liveState.backendId
    const selection = this.sessionSelectionGeneration, historyRevision = this.historyRevision
    const revision = backend.liveState.revision, trust = JSON.stringify(this.getProjectTrust(cwd))
    if (!backendId || !Number.isSafeInteger(revision) || revision < 0) return null
    const lifecycle = this.capturePendingScope(backend)
    const ownsBackend = () => this.nativeBackendAvailable(backend) && backend.client === client
      && this.getActiveBackend() === backend && backend.cwd === cwd && backend.sessionPath === path
      && backend.liveState?.backendId === backendId && backend.capability === capability && capability?.epoch === epoch
      && this.sessionSelectionGeneration === selection && this.win === win && win?.webContents.mainFrame === frame
      && !win?.isDestroyed?.() && !win?.webContents.isDestroyed?.() && !frame?.detached
      && JSON.stringify(this.getProjectTrust(cwd)) === trust
    const check = () => {
      assertCurrent(); this.assertNativeCommandTarget(backend)
      if (!ownsBackend() || !win || this.win !== win || win.isDestroyed?.() || win.webContents.isDestroyed?.()
        || win.webContents.mainFrame !== frame || frame?.detached || this.activeCwd !== cwd || this.activeSessionPath !== path
        || this.sessionSelectionGeneration !== selection || this.historyRevision !== historyRevision
        || backend.liveState?.revision !== revision || JSON.stringify(this.getProjectTrust(cwd)) !== trust
        || lifecycle.runId !== backend.activeRunId || lifecycle.token !== this.dispatchLifecycle(backend).token
        || lifecycle.generation !== this.dispatchLifecycle(backend).generation
        || this.providerMutationInFlight || this.providerReloading || this.newSessionInFlight) throw new Error('Native command target retired')
    }
    const stateCheck = (state: Awaited<ReturnType<RpcClient['getState']>>) => {
      check()
      if (state.sessionId !== sessionId || state.sessionFile !== path) throw new Error('Native command SDK header changed')
    }
    check()
    const state = await client.getState(); stateCheck(state)
    const entries = await client.getEntries(); check()
    const branch = sessionBranch(entries.entries, entries.leafId)
    const after = await client.getState(); stateCheck(after)
    const verified = await client.getEntries(); check()
    const verifiedBranch = sessionBranch(verified.entries, verified.leafId)
    if (entries.leafId !== verified.leafId || JSON.stringify(branch) !== JSON.stringify(verifiedBranch)
      || state.messageCount !== after.messageCount) throw new Error('Native command branch changed during prepare')
    const final = await client.getState(); stateCheck(final)
    if (after.messageCount !== final.messageCount) throw new Error('Native command branch changed during prepare')
    let pending: Promise<void> | undefined
    const controls = backend.controlDispatchPromises ??= new Set()
    const idle = (ownControl = false) => {
      check()
      const others = [...controls].filter(work => work !== pending)
      if (backend.controlDispatchPromises !== controls || this.sessionOperationsInFlight > 1 || this.backendPool.pendingStartCount > 0
        || others.length > (ownControl ? 1 : 0)
        || !capabilityBackendIdle({ ...backend, controlDispatchPromises: new Set() })
        || backend.pendingRunIds.length || backend.localFollowUps?.length || backend.rawQueue?.steering.length
        || backend.rawQueue?.followUp.length || backend.directSteering?.length || backend.companionRunIds?.length
        || backend.subagentsModePending || this.capabilityHasPendingInteraction(backend)
        || (backend.sessionPath && this.runStore.hasUnsettledSessionRuns(backend.sessionPath))
        || (capability && capabilityNeedsApplication(backend))) throw new Error('Native command requires actual idle')
    }
    const lease: import('../../host/native/business/commands').NativeP4CommandLease = {
      scope: { cwd, ...(path ? { sessionPath: path } : {}), sessionId, backendId,
        selectionRevision: target.selectionRevision, revision, leafId: verified.leafId },
      statusText: `backend=${backendId}\nsession=${target.sessionId}\nleaf=${verified.leafId ?? 'empty'}\nrevision=${revision}\nstreaming=${final.isStreaming}\ncompacting=${final.isCompacting}\npending=${final.pendingMessageCount}`,
      assertCurrent: check, assertIdle: ownControl => idle(ownControl),
      compact: (instructions, assertOperationCurrent = () => {}) => {
        const operationCheck = () => { assertOperationCurrent(); check() }
        const operationIdle = (ownControl = false) => { operationCheck(); idle(ownControl) }
        if (pending) throw new Error('Native command still pending')
        operationIdle()
        if (final.isStreaming !== false || final.isCompacting !== false || final.pendingMessageCount !== 0) throw new Error('Native command SDK idle unverified')
        const work = Promise.resolve().then(async () => {
          operationIdle()
          const current = await client.getState(); stateCheck(current); operationIdle()
          if (current.isStreaming !== false || current.isCompacting !== false || current.pendingMessageCount !== 0) throw new Error('Native command SDK idle unverified')
          const currentEntries = await client.getEntries(); operationIdle()
          if (currentEntries.leafId !== verified.leafId
            || JSON.stringify(sessionBranch(currentEntries.entries, currentEntries.leafId)) !== JSON.stringify(verifiedBranch)) throw new Error('Native compact branch changed')
          const last = await client.getState(); stateCheck(last); operationIdle()
          if (last.isStreaming !== false || last.isCompacting !== false || last.pendingMessageCount !== 0) throw new Error('Native command SDK idle unverified')
          return this.compactNow(instructions, { assertCurrent: operationCheck, assertIdle: operationIdle, ownsBackend })
        })
        pending = work; controls.add(work)
        const release = () => { controls.delete(work); if (pending === work) pending = undefined; this.nativeCommandReceipts.delete(backend) }
        void work.then(release, release)
        return work
      }
    }
    check(); (this.nativeCommandReceipts ??= new WeakMap()).set(backend, lease)
    return lease
  }

  /** Exact existing-client lease. Background reads are supported; setters require
   * this same backend to remain active throughout the original control Promise. */
  captureNativeModelControl(target: NativeConversationTarget, assertCurrent: () => void): NativeP4ModelsLease | null {
    assertCurrent()
    const backend = this.existingNativeBackend(target)
    if (!backend) return null
    const client = backend.client, win = this.win, frame = win?.webContents.mainFrame
    const capability = backend.capability, epoch = capability?.epoch
    const backendId = backend.liveState!.backendId
    const path = backend.sessionPath, cwd = backend.cwd, sessionId = target.sessionId
    const trust = JSON.stringify(this.getProjectTrust(cwd))
    const assertLease = () => {
      assertCurrent()
      if (!win || this.win !== win || win.isDestroyed?.() || win.webContents.isDestroyed?.()
        || win.webContents.mainFrame !== frame || frame?.detached
        || !this.nativeBackendAvailable(backend) || backend.client !== client
        || backend.cwd !== cwd || backend.sessionPath !== path || backend.liveState?.backendId !== backendId
        || backend.capability !== capability || capability?.epoch !== epoch
        || JSON.stringify(this.getProjectTrust(cwd)) !== trust) throw new Error('Native model target retired')
    }
    assertLease()
    const same = (a: NativeP4ModelIdentity, b: NativeP4ModelIdentity) => a.provider === b.provider && a.id === b.id && a.transport === b.transport
    // RpcClient's narrow ModelInfo declaration omits api/name; the actual SDK
    // catalogue carries it. Missing runtime evidence fails closed here.
    const identity = (model: { provider: string; id: string }): NativeP4ModelIdentity => ({
      provider: nativeModelText(model.provider, 128), id: nativeModelText(model.id), transport: nativeModelText('api' in model ? model.api : undefined, 64)
    })
    const read = async (): ReturnType<NativeP4ModelsLease['read']> => {
      assertLease()
      const state = await client.getState(); assertLease()
      if (state.sessionId !== sessionId || state.sessionFile !== path) throw new Error('Native model identity unverified')
      const catalogue = await client.getAvailableModels(); assertLease()
      const thinkingLevels = await client.getAvailableThinkingLevels(); assertLease()
      const after = await client.getState(); assertLease()
      if (after.sessionId !== sessionId || after.sessionFile !== path
        || JSON.stringify(after.model) !== JSON.stringify(state.model) || after.thinkingLevel !== state.thinkingLevel) {
        throw new Error('Native model state changed during read')
      }
      const models = catalogue.map(model => {
        const metadata = { ...identity(model), reasoning: model.reasoning === true }
        try {
          const name = nativeModelDisplayName('name' in model ? model.name : undefined)
          if (name !== undefined) return { ...metadata, name }
        } catch { /* Optional display labels leave exact runtime identities available. */ }
        return metadata
      })
      const selected = after.model ? identity(after.model) : null
      this.nativeExistingModelSnapshot = { assertCurrent: assertLease, models: models.map(({ provider, id }) => ({ provider, id })) }
      return { models, selected, thinkingLevels: nativeThinkingLevels(thinkingLevels), thinking: after.thinkingLevel ?? null }
    }
    const mutate = (choice: NativeP4ModelIdentity | string): Promise<void> => {
      assertLease()
      const generation = this.sessionSelectionGeneration
      const assertActive = () => {
        assertLease(); this.assertHistoryAvailable()
        if (this.getActiveBackend() !== backend || this.activeCwd !== cwd || this.activeSessionPath !== path
          || this.sessionSelectionGeneration !== generation) throw new Error('Inactive native model control unsupported')
        if (this.providerMutationInFlight || this.newSessionInFlight || this.providerReloading) throw new Error('Model control unavailable')
      }
      let pending: Promise<void>
      const controls = backend.controlDispatchPromises ??= new Set()
      const assertIdle = () => {
        assertActive()
        if (!capabilityBackendIdle({ ...backend, controlDispatchPromises: new Set([...controls].filter(work => work !== pending)) })
          || backend.pendingRunIds.length || backend.localFollowUps?.length || this.capabilityHasPendingInteraction(backend)
          || (capability && capabilityNeedsApplication(backend))) throw new Error('Native model control requires actual idle')
      }
      assertIdle()
      // Reserve before preflight awaits and retain through RPC, verification and persistence.
      pending = Promise.resolve().then(async () => {
        assertIdle()
        const metadata = await read(); assertIdle()
        if (typeof choice === 'string') {
          if (!metadata.thinkingLevels.includes(choice)) throw new Error('Thinking level unavailable')
        } else if (!metadata.models.some(model => same(model, choice))
          || metadata.models.filter(model => model.provider === choice.provider && model.id === choice.id).length !== 1) {
          throw new Error('Exact model transport unavailable')
        }
        const state = await client.getState(); assertIdle()
        if (state.sessionId !== sessionId || state.sessionFile !== path || state.isStreaming || state.isCompacting || state.pendingMessageCount
          || (metadata.selected ? !state.model || !same(identity(state.model), metadata.selected) : !!state.model)
          || (state.thinkingLevel ?? null) !== metadata.thinking) {
          throw new Error('Native model control state unavailable')
        }
        this.revokeComputerUseAgent()
        if (typeof choice === 'string') {
          await this.setThinkingLevel(choice, { backend, client, assertCurrent: assertActive })
          assertActive()
          const after = await client.getState(); assertActive()
          if (after.sessionId !== sessionId || after.sessionFile !== path || after.thinkingLevel !== choice) {
            throw new Error('Thinking level receipt mismatch')
          }
          // The model domain returns the confirmed snapshot. The legacy full
          // refresh includes an unrelated session-tree event that can exceed G1.
          return
        }
        await this.capabilityControl(backend, () => {
          assertActive()
          return client.setModel(choice.provider, choice.id)
        }, { command: 'set_model', provider: choice.provider, modelId: choice.id })
        assertActive()
        const after = await client.getState(); assertActive()
        if (after.sessionId !== sessionId || after.sessionFile !== path || !after.model || !same(identity(after.model), choice)) {
          this.quarantineCapabilityBackend(backend)
          throw new Error('Native model control receipt mismatch')
        }
        if (this.sessionModelPreferences) {
          try { await this.sessionModelPreferences.setSessionModel(path!, { provider: choice.provider, modelId: choice.id }) }
          catch (error) {
            console.warn('[pion] model applied; session model preference save failed:', error)
            this.setCapabilityPreferenceError(backend, '模型已应用；会话模型偏好保存失败，可重新选择当前模型重试。')
          }
          assertActive()
        }
        // SDK setModel may finish without an event when thinking is unchanged.
        // Invalidate only Rust's scoped model metadata after verified readback.
        this.publishNativeModelMetadataHint(backend, client, capability, epoch, backend.liveState!, 'model_change', true)
      })
      controls.add(pending)
      const release = () => {
        controls.delete(pending)
        this.scheduleCapabilityApplications()
        if (this.nativeBackendAvailable(backend) && backend.client === client && backend.capability === capability
          && capability?.epoch === epoch && backend.queueAutoReady === true) this.dispatchNextLocalFollowUp(backend)
      }
      void pending.then(release, release).catch(() => {
        console.warn('[pion] native model control follow-up failed')
      })
      return pending
    }
    return { backendId, assertCurrent: assertLease, read,
      setModel: model => mutate({ provider: nativeModelText(model.provider, 128), id: nativeModelText(model.id), transport: nativeModelText(model.transport, 64) }),
      setThinking: level => mutate(nativeModelText(level, 64)) }
  }

  private async readBackendModels(backend: BackendRecord): Promise<ModelOption[]> {
    const models = await backend.client.getAvailableModels()
    const options = models.map((model) => ({
      provider: model.provider,
      id: model.id,
      contextWindow: model.contextWindow,
      reasoning: model.reasoning
    }))
    return options
  }

  async getModels(): Promise<ModelOption[]> {
    const generation = this.sessionSelectionGeneration
    const key = this.activeKey
    const backend = await this.waitForActiveBackend()
    if (!backend) return []
    const client = backend.client
    const owned = () => generation === this.sessionSelectionGeneration && key === this.activeKey
      && this.getActiveBackend() === backend && backend.client === client
    let models: ModelOption[]
    try {
      models = await this.readBackendModels(backend)
    } catch {
      return []
    }
    // A malformed shell preference is not evidence that the SDK has no models.
    // Surface the read error without replacing configuration or active models.
    if (!owned()) return []
    return this.providerVisibility ? this.providerVisibility.filterModels(models) : models
  }

  // Page deadlines stop waiting, not SDK initialization. Keep the actual read
  // shared until it settles, including across window/renderer replacements.
  private subagentModelsRead: { promise: Promise<ModelOption[]>; stale?: boolean } | null = null

  async getSubagentModels(ownerId: number): Promise<ModelOption[]> {
    const capturedWindow = this.win
    const assertOwner = (): void => {
      if (!capturedWindow || this.win !== capturedWindow || capturedWindow.webContents.id !== ownerId
        || capturedWindow.isDestroyed?.() || capturedWindow.webContents.isDestroyed?.()) {
        throw new Error('只允许所属主窗口读取子代理模型目录')
      }
    }
    assertOwner()
    if (!this.subagentModelsRead) {
      if (!this.providerMutationInFlight) this.authService().refreshForRead()
      const pending = this.authService().listAvailableModels()
      this.subagentModelsRead = { promise: pending }
      const clear = () => { if (this.subagentModelsRead?.promise === pending) this.subagentModelsRead = null }
      void pending.then(clear, clear)
    }
    const read = this.subagentModelsRead
    const models = await read.promise
    assertOwner()
    if (read.stale) throw new Error('子代理模型目录已失效，请重新读取')
    return models
  }

  async getModelProviders(): Promise<ModelProviderInfo[]> {
    if (!this.providerMutationInFlight) this.authService().refreshForRead()
    const providers = await this.authService().listProviders()
    return this.providerVisibility ? this.providerVisibility.projectProviders(providers) : providers
  }

  async setModelProviderEnabled(providerId: string, enabled: boolean, ownerId: number): Promise<ModelProviderInfo[]> {
    const win = this.win
    const frame = win?.webContents.mainFrame
    const store = this.providerVisibility
    const assertOwner = (): void => {
      if (this.stopping || !win || this.win !== win || win.webContents.id !== ownerId || win.isDestroyed?.()
        || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached
        || this.providerVisibility !== store) {
        throw new Error('只允许所属主窗口设置提供商显示')
      }
    }
    assertOwner()
    if (typeof providerId !== 'string' || !/^[a-z0-9][a-z0-9._-]{0,127}(?![\s\S])/.test(providerId)
      || typeof enabled !== 'boolean') throw new Error('提供商显示设置无效')
    if (!store) throw new Error('提供商显示设置未接入')
    const providers = await this.getModelProviders()
    assertOwner()
    if (!providers.some((provider) => provider.id === providerId)) throw new Error('提供商不存在')
    // No provider mutation/reload, SDK enablement, credential change or model fallback.
    await store.setEnabled(providerId, enabled, assertOwner)
    assertOwner()
    const updated = await store.projectProviders(providers)
    assertOwner()
    return updated
  }

  /** Composition-only global auth binding. Merely constructing/reading the port
   * never materializes the authentication factory or loads its credential source. */
  captureNativeProviderAuthPort(assertOwner: () => void, observer: () => void): import('../../host/native/business/auth-source').BridgeProviderAuthPort {
    if (!this.host?.nativeProviderAuth) throw new Error('Native authentication composition unavailable')
    const win = this.win, frame = win?.webContents.mainFrame
    const guard = () => {
      assertOwner()
      if (this.hostServicesClosing || !win || this.win !== win || win.isDestroyed?.()
        || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached) throw new Error('Native authentication owner retired')
    }
    guard()
    this.nativeAuthObserver = () => { try { guard(); observer() } catch { /* retired observers never publish */ } }
    return {
      assertOwner: guard,
      getCurrentOperation: () => this.providerAuthOperation,
      readProviders: () => { guard(); return this.nativeProviderCatalogue?.map(provider => ({ id: provider.id,
        authMethods: provider.authMethods.map(method => ({ type: method.type, interactive: method.interactive })) })) ?? null },
      prepare: async () => {
        guard(); this.beginProviderMutation()
        try {
          this.nativeProviderCatalogue = null
          const service = this.authService()
          service.invalidate()
          const providers = await service.listProviders()
          guard()
          this.nativeProviderCatalogue = providers
        } finally { this.providerMutationInFlight = false }
      },
      begin: (operation, provider, authType, operationId, register) => {
        guard()
        const bind = (actual: ProviderAuthOperation) => {
          guard()
          register({ operation: actual, ui: this.providerAuthUi })
        }
        return operation === 'login'
          ? this.loginModelProvider(provider, authType, { operationId, register: bind, assertCurrent: guard }).then(() => undefined)
          : this.logoutModelProvider(provider, { operationId, register: bind, assertCurrent: guard }).then(() => undefined)
      }
    }
  }

  private beginProviderMutation(): void {
    this.assertHistoryAvailable()
    if (this.providerMutationInFlight) {
      throw new Error('已有提供商配置或认证操作正在进行')
    }
    const reloadBlocked = this.backendPool.pendingStartCount > 0 || [...this.backendPool.values()].some((backend) => (
      !capabilityBackendIdle(backend)
      || backend.capability?.applyPromise
      || backend.capability?.quarantined
      || backend.pendingRunIds.length > 0
      || (backend.localFollowUps?.length ?? 0) > 0
      || this.capabilityHasPendingInteraction(backend)
    ))
    if (reloadBlocked) {
      throw new Error('仍有会话正在运行，请等待所有后台会话完成后再修改提供商')
    }
    this.providerMutationInFlight = true
  }

  private async reloadBackendsAfterProviderMutation(): Promise<ModelOption[]> {
    await Promise.all([...this.backendPool.keys()].map((key) => this.stopBackend(key)))
    const cwd = this.activeCwd ?? this.status.cwd
    if (!cwd) return []
    if (!this.activeKey) this.activeKey = this.newSessionKey(cwd)
    this.setStatus({ phase: 'starting', error: undefined, cwd })
    this.providerReloading = true
    try {
      const backend = await this.ensureActiveBackend()
      const models = await this.readBackendModels(backend)
      await this.pushSessionInfo()
      return this.providerVisibility ? await this.providerVisibility.filterModels(models) : models
    } finally {
      this.providerReloading = false
    }
  }

  async loginModelProvider(
    providerId: string,
    authType: ModelProviderAuthType,
    native?: { operationId: string; register(operation: ProviderAuthOperation): void; assertCurrent(): void }
  ): Promise<ModelProviderInfo[]> {
    native?.assertCurrent()
    this.beginProviderMutation()
    const operation: ProviderAuthOperation = {
      id: native?.operationId ?? randomUUID(),
      controller: new AbortController()
    }
    this.providerAuthOperation = operation
    const signal = operation.controller.signal
    const assertNotCancelled = () => {
      if (signal.aborted) throw new Error('提供商认证已取消，未启动登录。')
    }
    let loginInvoked = false
    let authenticated = false
    try {
      native?.register(operation)
      native?.assertCurrent()
      assertNotCancelled()
      const service = this.authService()
      const catalogue = await service.listProviders()
      native?.assertCurrent()
      assertNotCancelled()
      const provider = catalogue
        .find((candidate) => candidate.id === providerId.trim())
      if (!provider) throw new Error(`未知提供商：${providerId}`)
      this.setModelProviderAuthState({
        operationId: operation.id,
        providerId: provider.id,
        providerName: provider.name,
        authType,
        phase: 'starting',
        message: '正在启动 Pi 提供商认证...',
        startedAt: Date.now()
      })

      native?.assertCurrent()
      assertNotCancelled()
      this.nativeProviderCatalogue = null
      loginInvoked = true
      let acceptingEvents = true
      try {
        await service.login(provider.id, authType, {
          signal,
          prompt: (prompt) => acceptingEvents ? this.providerAuthUi.prompt(operation, provider.name, prompt)
            : Promise.reject(new Error('提供商认证已收口')),
          notify: (event) => {
            if (acceptingEvents) this.providerAuthUi.handleEvent(operation, provider.id, provider.name, authType, event)
          }
        })
      } finally {
        acceptingEvents = false
        this.providerAuthUi.retireDeviceCode(operation)
      }
      // A fulfilled login is a positive mutation outcome even if cancellation arrived late.
      authenticated = true
      native?.assertCurrent()
      await this.reloadBackendsAfterProviderMutation()
      native?.assertCurrent()
      const providers = await service.listProviders()
      native?.assertCurrent()
      if (native) this.nativeProviderCatalogue = providers
      this.setModelProviderAuthState({
        operationId: operation.id,
        providerId: provider.id,
        providerName: provider.name,
        authType,
        phase: 'success',
        message: '认证成功，Pi 模型列表已重新加载。',
        startedAt: this.providerAuthUi.getState()?.startedAt ?? Date.now()
      })
      return providers
    } catch (error) {
      const originalMessage = error instanceof Error ? error.message : String(error)
      const cancelled = !authenticated && (signal.aborted || originalMessage.includes('取消'))
      const message = native && loginInvoked
        ? authenticated ? '认证已保存，但后续刷新失败。'
          : cancelled ? '提供商认证已取消；凭据状态请显式刷新确认。' : '提供商认证失败。'
        : authenticated ? `认证已保存，但后续刷新失败：${originalMessage}`
        : cancelled
          ? !loginInvoked ? '提供商认证已取消，未启动登录。'
            : originalMessage.includes('取消') ? originalMessage : '提供商认证已取消；凭据可能已保存，请刷新提供商状态确认。'
          : originalMessage
      try { native?.assertCurrent() } catch { throw new Error(message) }
      const current = this.providerAuthUi.getState()
      this.setModelProviderAuthState({
        operationId: operation.id,
        providerId: current?.operationId === operation.id ? current.providerId : providerId.trim(),
        providerName: current?.operationId === operation.id ? current.providerName : providerId.trim(),
        authType,
        phase: cancelled ? 'cancelled' : 'error',
        message,
        startedAt: current?.operationId === operation.id ? current.startedAt : Date.now()
      })
      throw new Error(message)
    } finally {
      this.clearProviderAuthUiRequests(operation.id)
      if (this.providerAuthOperation === operation) this.providerAuthOperation = null
      this.providerMutationInFlight = false
      this.nativeAuthObserver?.()
    }
  }

  async logoutModelProvider(providerId: string,
    native?: { operationId: string; register(operation: ProviderAuthOperation): void; assertCurrent(): void }
  ): Promise<ModelProviderInfo[]> {
    native?.assertCurrent()
    this.beginProviderMutation()
    const operation: ProviderAuthOperation | undefined = native ? { id: native.operationId, controller: new AbortController() } : undefined
    if (operation) this.providerAuthOperation = operation
    let loggedOut = false
    try {
      if (operation) native!.register(operation)
      native?.assertCurrent()
      const service = this.authService()
      this.nativeProviderCatalogue = null
      await service.logout(providerId)
      loggedOut = true
      native?.assertCurrent()
      await this.reloadBackendsAfterProviderMutation()
      native?.assertCurrent()
      const providers = await service.listProviders()
      native?.assertCurrent()
      if (native) this.nativeProviderCatalogue = providers
      this.setModelProviderAuthState(null)
      return providers
    } catch (error) {
      if (!loggedOut) throw error
      throw new Error(`已登出，但后续刷新失败：${error instanceof Error ? error.message : String(error)}`)
    } finally {
      if (operation && this.providerAuthOperation === operation) this.providerAuthOperation = null
      this.nativeAuthObserver?.()
      this.providerMutationInFlight = false
    }
  }

  /** Persist a custom Pi provider and restart idle retained backends to load it. */
  async addModelProvider(input: AddModelProviderInput): Promise<ModelOption[]> {
    this.beginProviderMutation()
    try {
      try {
        await this.configStore().addProvider(input)
      } finally {
        // Pi may commit credentials before metadata publication fails. Retire
        // outer reuse too; the old Promise still settles without clearing a new read.
        if (this.subagentModelsRead) this.subagentModelsRead.stale = true
        this.subagentModelsRead = null
        this.authService().invalidate()
      }
      return await this.reloadBackendsAfterProviderMutation()
    } finally {
      this.providerMutationInFlight = false
    }
  }

  async setModel(provider: string, modelId: string): Promise<void> {
    this.assertHistoryAvailable()
    const generation = this.sessionSelectionGeneration
    const cwd = this.activeCwd
    const key = this.activeKey
    const win = this.win
    const frame = win?.webContents.mainFrame
    const preferences = this.sessionModelPreferences
    const backend = await this.ensureActiveBackend()
    const client = backend.client
    const scope = this.capturePendingScope(backend)
    const path = backend.sessionPath
    const assertOwner = () => {
      this.assertHistoryAvailable()
      if (generation !== this.sessionSelectionGeneration || cwd !== this.activeCwd
        || (key && key !== this.activeKey) || this.getActiveBackend() !== backend || backend.client !== client
        || !this.pendingScopeOwned(scope, backend) || backend.sessionPath !== path || this.sessionModelPreferences !== preferences
        || this.win !== win || (win && (win.isDestroyed?.() || win.webContents.isDestroyed?.()
          || win.webContents.mainFrame !== frame || frame?.detached))) {
        throw new Error('会话已切换，未更新当前会话模型')
      }
    }
    assertOwner()
    this.revokeComputerUseAgent()
    await this.capabilityControl(backend, () => client.setModel(provider, modelId), { command: 'set_model', provider, modelId })
    assertOwner()
    if (this.sessionModelPreferences) {
      const state = await client.getState()
      assertOwner()
      const sessionPath = state.sessionFile ?? backend.sessionPath
      if (sessionPath) {
        await this.sessionModelPreferences.setSessionModel(sessionPath, { provider, modelId }, assertOwner)
        assertOwner()
        this.setCapabilityPreferenceError(backend)
      }
    }
    await this.refresh()
  }

  async getSkills(): Promise<SkillInfo[]> {
    const backend = await this.waitForActiveBackend()
    if (!backend) return []
    try {
      const commands = await this.readCapabilityCommands(backend)
      return commands
        .filter((command) => command.source === 'skill' && command.name !== CAPABILITY_RUNTIME_COMMAND)
        .map((command) => ({
          name: command.name.replace(/^skill:/, ''),
          description: command.description,
          source: command.sourceInfo?.source
        }))
    } catch {
      return []
    }
  }

  /** Read-only catalogue projection; dynamic metadata needs an existing verified receipt. */
  async getCapabilities(): Promise<AgentCapabilities> {
    const cwd = this.activeCwd ?? this.status.cwd
    if (!cwd) return { skills: [], tools: [] }
    const store = this.capabilitySettings
    const win = this.win
    const frame = win?.webContents.mainFrame
    const key = this.activeKey
    const path = this.activeSessionPath
    const generation = this.sessionSelectionGeneration
    const trust = this.getProjectTrust(cwd)
    const trustKey = JSON.stringify(trust)
    const backend = this.getActiveBackend()
    const client = backend?.client
    const state = backend?.capability
    const epoch = state?.epoch
    const assertOwned = () => {
      if (this.capabilitySettings !== store || this.win !== win || win?.isDestroyed?.() || win?.webContents.isDestroyed?.()
        || win?.webContents.mainFrame !== frame || frame?.detached || this.activeKey !== key || this.activeSessionPath !== path
        || this.sessionSelectionGeneration !== generation || (this.activeCwd ?? this.status.cwd) !== cwd
        || JSON.stringify(this.getProjectTrust(cwd)) !== trustKey || this.getActiveBackend() !== backend
        || (backend && (this.backendPool.get(backend.key) !== backend || backend.client !== client || backend.cwd !== cwd
          || backend.sessionPath !== path || backend.capability !== state || state?.epoch !== epoch))) {
        throw new Error('能力目录所属窗口、会话或信任状态已改变')
      }
    }
    const preferences = await store?.get() ?? DEFAULT_CAPABILITY_PREFERENCES
    assertOwned()
    let runtimeItems: Parameters<typeof loadAgentCapabilities>[2]['runtimeItems']
    if (backend?.phase === 'running' && this.backendStillOwned(backend) && state?.notice && state.commands && state.noticeClient === client
      && backend.capabilityNoticeEpoch === epoch && state.noticeTrust === trustKey && !state.applyPromise && !state.quarantined) {
      try {
        runtimeItems = readCapabilityRuntimeNotice(state.commands, { cwd, sessionPath: path,
          revision: state.appliedRevision, runtimeId: state.notice.runtimeId, retiredRuntimeIds: state.retiredRuntimeIds }).items
      } catch { /* Unknown dynamic metadata stays absent; never query/start the runtime here. */ }
    }
    const capabilities = await loadAgentCapabilities(cwd, trust.decision === 'trusted', { preferences, runtimeItems })
    assertOwned()
    if (store && store.getSnapshot()?.revision !== preferences.revision) throw new Error('能力偏好已改变，请刷新目录')
    return capabilities
  }

  async getThinkingLevels(): Promise<string[]> {
    const backend = await this.waitForActiveBackend()
    if (!backend) return []
    try {
      return nativeThinkingLevels(await backend.client.getAvailableThinkingLevels())
    } catch {
      return []
    }
  }

  async setThinkingLevel(level: string, native?: { backend: BackendRecord; client: RpcClient; assertCurrent(): void }): Promise<void> {
    const exact = nativeModelText(level, 64)
    const backend = native?.backend ?? await this.ensureActiveBackend()
    const client = native?.client ?? backend.client
    type ThinkingLevelParam = Parameters<RpcClient['setThinkingLevel']>[0]
    await this.capabilityControl(backend, () => client.setThinkingLevel(exact as ThinkingLevelParam),
      native ? { command: 'set_thinking_level', requestId: undefined } : undefined,
      undefined, native && (() => native.assertCurrent()))
    if (!native) await this.refresh()
  }

  // ---------------------------------------------------------------- agent settings

  async setAutoCompaction(enabled: boolean): Promise<void> {
    if (!this.client) throw new Error('agent 未启动')
    await this.client.setAutoCompaction(enabled)
    await this.refresh()
  }

  async setAutoRetry(enabled: boolean): Promise<void> {
    if (!this.client) throw new Error('agent 未启动')
    await this.client.setAutoRetry(enabled)
  }

  async compactNow(customInstructions?: string, guard?: { assertCurrent(): void; assertIdle(ownControl?: boolean): void; ownsBackend(): boolean }): Promise<void> {
    guard?.assertCurrent(); guard?.assertIdle()
    this.assertHistoryAvailable()
    const client = this.client
    if (!client) throw new Error('agent 未启动')
    const owner = this.getActiveBackend()!
    await this.capabilityControl(owner, () => client.compact(customInstructions?.trim() || undefined),
      guard || capabilityBackendIdle(owner) ? { command: 'compact' } : undefined, undefined, guard ? () => {
        guard.assertCurrent(); guard.assertIdle(!!owner.capability)
        if (!guard.ownsBackend() || this.getActiveBackend() !== owner || owner.client !== client) throw new Error('Native compact target retired')
      } : undefined)
    // A successful compaction changes the branch receipt; ownership stays captured.
    if (guard && !guard.ownsBackend()) throw new Error('Native compact owner retired')
    const backend = this.getActiveBackend()
    if (
      backend
      && !backend.busy
      && !backend.compacting
      && backend.queueAutoReady === true
      && !backend.runCompletionPromise
      && (backend.localFollowUps?.length ?? 0) > 0
    ) {
      this.dispatchNextLocalFollowUp(backend)
    }
    await this.refresh()
    if (guard && !guard.ownsBackend()) throw new Error('Native compact owner retired')
  }

  private captureSessionCommand(target: SessionCommandTarget, ownerId: number, exporting = false) {
    const win = this.win
    const frame = win?.webContents.mainFrame
    const assertWindow = () => {
      if (!win || this.win !== win || win.webContents.id !== ownerId || win.isDestroyed?.()
        || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached) {
        throw new Error('只允许所属主窗口执行会话命令')
      }
    }
    assertWindow()
    this.assertHistoryAvailable()
    const validString = (value: unknown, max: number): value is string => typeof value === 'string'
      && value.length > 0 && value.length <= max && !/[\x00-\x1f\x7f]/.test(value)
    if (!target || typeof target !== 'object' || Array.isArray(target)
      || !validString(target.cwd, 4096) || !isAbsolute(target.cwd) || resolve(target.cwd) !== target.cwd
      || !validString(target.sessionId, 200)
      || (target.sessionPath !== undefined && (!validString(target.sessionPath, 16_000)
        || !isAbsolute(target.sessionPath) || resolve(target.sessionPath) !== target.sessionPath))
      || (target.backendId !== undefined && !validString(target.backendId, 256))) throw new Error('会话命令目标无效')
    const { cwd, sessionId, sessionPath: requestedSessionPath, backendId: requestedBackendId } = target
    const key = this.activeKey
    const sessionPath = this.activeSessionPath
    const backend = this.getActiveBackend()
    if (!backend || backend.phase !== 'running' || backend.historyMutation) throw new Error('所选会话后端尚未就绪，未启动新后端')
    const client = backend.client
    const backendId = backend.liveState?.backendId
    const generation = this.sessionSelectionGeneration
    const revision = this.historyRevision
    const lifecycle = this.capturePendingScope(backend)
    const assertOwned = () => {
      assertWindow()
      this.assertSessionNotQuarantined(sessionPath)
      this.assertSessionNotQuarantined(requestedSessionPath)
      if (this.stopping || this.providerMutationInFlight || this.providerReloading || this.newSessionInFlight
        || this.messageRevertInFlight || this.sessionMigrationInFlight || this.branchDeletionInFlight
        || (!exporting && this.sessionCommandExportInFlight)
        || backend.phase !== 'running' || backend.historyStopFailed || (!exporting && backend.historyMutation)
        || key !== this.activeKey || key !== backend.key || this.getActiveBackend() !== backend
        || this.backendPool.get(backend.key) !== backend || client !== backend.client
        || backendId !== backend.liveState?.backendId || generation !== this.sessionSelectionGeneration
        || revision !== this.historyRevision || cwd !== this.activeCwd || cwd !== backend.cwd
        || sessionPath !== this.activeSessionPath || sessionPath !== backend.sessionPath
        || (requestedSessionPath !== undefined && sessionPath !== undefined && requestedSessionPath !== sessionPath)
        || (requestedBackendId !== undefined && requestedBackendId !== backendId)
        || lifecycle.runId !== backend.activeRunId || lifecycle.token !== this.dispatchLifecycle(backend).token
        || lifecycle.generation !== this.dispatchLifecycle(backend).generation) {
        throw new Error('窗口、会话或运行状态已变化，请重试会话命令')
      }
    }
    assertOwned()
    const expectedPath = requestedSessionPath ?? sessionPath
    const assertState = (state: Awaited<ReturnType<RpcClient['getState']>>) => {
      assertOwned()
      if (!state || state.sessionId !== sessionId
        || (state.sessionFile !== undefined && (!validString(state.sessionFile, 16_000)
          || !isAbsolute(state.sessionFile) || resolve(state.sessionFile) !== state.sessionFile))
        || (expectedPath !== undefined && state.sessionFile !== expectedPath)) throw new Error('SDK 会话身份已变化')
    }
    return { backend, client, cwd, sessionId, assertOwned, assertState }
  }

  private async withSessionCommandRead<T>(kind: 'info' | 'copy' | 'changelog', read: () => Promise<T>): Promise<T> {
    this.sessionCommandReads ??= new Set()
    if (this.sessionCommandReads.has(kind)) throw new Error('此会话命令仍在读取，请稍后重试')
    this.sessionCommandReads.add(kind)
    try {
      return await read()
    } finally {
      this.sessionCommandReads.delete(kind)
    }
  }

  /** Reads only an existing runtime; no factory, history-page approximation or model call. */
  async getSessionCommandInfo(target: SessionCommandTarget, ownerId: number, nativeGuard: () => void = () => {}): Promise<SessionCommandInfo> {
    nativeGuard()
    const scope = this.captureSessionCommand(target, ownerId)
    const check = () => { nativeGuard(); scope.assertOwned() }
    return this.withSessionCommandRead('info', async () => {
      check()
      const state = await scope.client.getState()
      check(); scope.assertState(state)
      const stats = await scope.client.getSessionStats()
      check()
      if (!stats || stats.sessionId !== scope.sessionId || stats.sessionFile !== state.sessionFile) {
        throw new Error('SDK 会话统计身份已变化')
      }
      const counts = [stats.userMessages, stats.assistantMessages, stats.toolCalls, stats.toolResults,
        stats.totalMessages, stats.tokens?.input, stats.tokens?.output, stats.tokens?.cacheRead,
        stats.tokens?.cacheWrite, stats.tokens?.total]
      if (counts.some((value) => !Number.isSafeInteger(value) || value < 0)
        || typeof stats.cost !== 'number' || !Number.isFinite(stats.cost) || stats.cost < 0) {
        throw new Error('SDK 会话统计缺失或无效，未以零值替代')
      }
      const current = await scope.client.getState()
      check(); scope.assertState(current)
      if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
      if (current.sessionName !== undefined && (typeof current.sessionName !== 'string'
        || current.sessionName.length > 4096)) throw new Error('SDK 会话名称无效或过长')
      return { cwd: scope.cwd, sessionId: scope.sessionId,
        ...(current.sessionFile !== undefined ? { sessionPath: current.sessionFile } : {}),
        ...(current.sessionName !== undefined ? { sessionName: current.sessionName } : {}),
        stats: { userMessages: stats.userMessages, assistantMessages: stats.assistantMessages,
          toolCalls: stats.toolCalls, toolResults: stats.toolResults, totalMessages: stats.totalMessages,
          tokens: { input: stats.tokens.input, output: stats.tokens.output, cacheRead: stats.tokens.cacheRead,
            cacheWrite: stats.tokens.cacheWrite, total: stats.tokens.total }, cost: stats.cost } }
    })
  }

  async copyLastAssistantText(target: SessionCommandTarget, ownerId: number, nativeGuard: () => void = () => {}): Promise<boolean> {
    nativeGuard()
    const scope = this.captureSessionCommand(target, ownerId)
    const check = () => { nativeGuard(); scope.assertOwned() }
    return this.withSessionCommandRead('copy', async () => {
      check()
      const state = await scope.client.getState()
      check(); scope.assertState(state)
      const text = await scope.client.getLastAssistantText()
      check()
      // SDK 1.0.4 can omit text despite the RPC declaration's null contract.
      if (text != null && (typeof text !== 'string' || text.length > SESSION_COMMAND_TEXT_MAX_BYTES
        || Buffer.byteLength(text, 'utf8') > SESSION_COMMAND_TEXT_MAX_BYTES)) throw new Error('助手正文无效或超过复制上限')
      const host = this.requireHost()
      let lastReplySource: object | undefined
      if (text && host.nativeScopedEvents) {
        if (Buffer.byteLength(text, 'utf8') > 64 * 1024) throw new Error('助手正文超过原生复制上限')
        const messages = await scope.client.getMessages()
        check()
        const last = messages.slice().reverse().find(message => message.role === 'assistant'
          && !(message.stopReason === 'aborted' && message.content.length === 0))
        if (!last || last.role !== 'assistant'
          || last.content.filter(part => part.type === 'text').map(part => part.text).join('').trim() !== text) {
          throw new Error('SDK 最后助手来源已变化')
        }
        lastReplySource = last
      }
      const current = await scope.client.getState()
      check(); scope.assertState(current)
      if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
      if (!text) return false
      check()
      if (lastReplySource) await host.writeClipboardText(text, { lastReplySource, context: scope, assertCurrent: check })
      else await host.writeClipboardText(text)
      return true
    })
  }

  async getPiChangelog(ownerId: number): Promise<PiChangelog> {
    const win = this.win
    const frame = win?.webContents.mainFrame
    const assertOwned = () => {
      if (!win || this.win !== win || win.webContents.id !== ownerId || win.isDestroyed?.()
        || win.webContents.isDestroyed?.() || win.webContents.mainFrame !== frame || frame?.detached) {
        throw new Error('只允许所属主窗口读取 Pi 更新日志')
      }
    }
    assertOwned()
    return this.withSessionCommandRead('changelog', async () => {
      const result = await readPiChangelog(assertOwned)
      assertOwned()
      return result
    })
  }

  async exportSessionForCommand(target: SessionCommandTarget, outputPath: string | undefined, ownerId: number, nativeGuard: () => void = () => {}): Promise<string> {
    nativeGuard()
    if (this.sessionCommandFilesUnknown) throw new Error('先前导出的私有文件收尾未知，请重启 Pion 后再导出')
    const scope = this.captureSessionCommand(target, ownerId, true)
    const backend = scope.backend
    const assertIdle = () => {
      nativeGuard(); scope.assertOwned()
      // One reservation is this IPC's own. Other already-admitted host mutations
      // must finish before export takes its synchronous exclusive gate.
      if (this.sessionOperationsInFlight > 1 || this.backendPool.pendingStartCount > 0
        || backend.busy || backend.compacting || backend.awaitingRetry || backend.activeRunId
        || backend.pendingRunIds.length || backend.localFollowUps?.length || backend.companionRunIds?.length
        || backend.directSteering?.length || backend.rawQueue?.steering.length || backend.rawQueue?.followUp.length
        || backend.localQueueDispatching || backend.localQueueDispatchPromise || backend.promptDispatch
        || backend.steeringDispatchPromises?.size || backend.controlDispatchPromises?.size
        || backend.runCompletionPromise || backend.checkpointCreatePromise || backend.checkpointRefreshPromise
        || backend.subagentsModePending || (backend.sessionPath && this.runStore.hasUnsettledSessionRuns(backend.sessionPath))
        || this.getPendingToolPermissionRequests().some((request) => request.sessionPath === backend.sessionPath)
        || this.getPendingExtensionUiRequests().some((request) => request.sessionPath === backend.sessionPath)) {
        throw new Error('请等待运行及收尾完成，并清空排队消息后再导出')
      }
    }
    assertIdle()
    const destination = sessionCommandExportPath(scope.cwd, outputPath)
    this.sessionCommandExportInFlight = true
    // Do not use historyMutation: this writer is alive and every SDK event,
    // permission, usage and independent run must still be processed.
    backend.sessionExportPending = true
    const assertState = (state: Awaited<ReturnType<RpcClient['getState']>>) => {
      scope.assertState(state)
      assertIdle()
      if (state.isStreaming !== false || state.isCompacting !== false || state.pendingMessageCount !== 0) {
        throw new Error('SDK 会话仍在执行或状态未知，未导出')
      }
    }
    try {
      const state = await scope.client.getState()
      assertState(state)
      let content: string | undefined
      if (destination.toLowerCase().endsWith('.jsonl')) {
        const history = await scope.client.getEntries()
        assertIdle()
        const current = await scope.client.getState()
        assertState(current)
        if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
        content = sessionCommandJsonl(scope.cwd, scope.sessionId, history)
      } else {
        if (!state.sessionFile || !Number.isSafeInteger(state.messageCount) || state.messageCount < 0
          || !(await pathExists(state.sessionFile))) {
          // SDK allocates a path before the first message is persisted. This is a
          // known preflight failure, not an unknown export RPC or file writer.
          throw new Error('当前会话没有已落盘的消息，无法导出 HTML')
        }
        assertIdle()
        if (state.messageCount === 0) {
          // getState counts the active branch, but HTML exports the entire tree.
          // Check only this ambiguous case; never load/start a different backend.
          const history = await scope.client.getEntries()
          assertIdle()
          if (!history || !Array.isArray(history.entries) || history.entries.length > 100_000) {
            throw new Error('会话树数据无效或超过 HTML 导出上限')
          }
          const current = await scope.client.getState()
          assertState(current)
          if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
          if (!history.entries.some((entry) => entry?.type === 'message')) {
            throw new Error('当前会话没有已落盘的消息，无法导出 HTML')
          }
        }
      }
      assertIdle()
      return await publishSessionCommandExport(destination, async (scratchPath) => {
        assertIdle()
        if (content !== undefined) {
          await writeSessionCommandJsonl(scratchPath, content, assertIdle)
        } else {
          let result: Awaited<ReturnType<RpcClient['exportHtml']>>
          const requestId = observeCapabilityRpcRejections(scope.client)
          try {
            result = await scope.client.exportHtml(scratchPath)
          } catch (error) {
            if (knownCapabilityRpcRejection(scope.client, error, { command: 'export_html', requestId })) throw error
            // Lost ACKs, timeouts and broken pipes leave the private writer
            // unknown; keep its scratch and isolate subsequent exports.
            throw new SessionCommandFileStateUnknownError('SDK 未确认 HTML 导出完成；保留私有恢复目录，重启后再导出')
          }
          assertIdle()
          if (!result || result.path !== scratchPath) throw new Error('SDK 未确认指定的私有导出路径')
          const current = await scope.client.getState()
          assertState(current)
          if (current.sessionFile !== state.sessionFile) throw new Error('SDK 会话身份已变化')
        }
        assertIdle()
      }, assertIdle)
    } catch (error) {
      if (error instanceof SessionCommandFileStateUnknownError) this.sessionCommandFilesUnknown = true
      throw error
    } finally {
      // Every publicly exposed Promise is now settled. An unknown scratch
      // writer/FD stays isolated in the export subsystem; it is not a history
      // writer and must not swallow events or permanently pause message queues.
      backend.sessionExportPending = false
      this.sessionCommandExportInFlight = false
      this.scheduleCapabilityApplications()
      if (this.backendStillOwned(backend) && backend.queueAutoReady === true) this.dispatchNextLocalFollowUp(backend)
    }
  }

  async renameSession(name: string, sessionPath?: string, nativeIntent?: {
    assertCurrent(ownControl?: Promise<unknown>): void; beforeMutation(ownControl?: Promise<unknown>): void; committed(): void
  }): Promise<void> {
    nativeIntent?.assertCurrent()
    if (nativeIntent && !sessionPath) throw new Error('Explicit native session target required')
    this.assertHistoryAvailable()
    if (typeof name !== 'string') throw new Error('会话名称无效')
    const normalizedName = name.replace(/[\r\n]+/g, ' ').trim()
    if (!normalizedName) throw new Error('会话名称不能为空')
    if (normalizedName.length > 120) throw new Error('会话名称不能超过 120 个字符')

    if (!sessionPath) {
      const backend = this.getActiveBackend()
      if (!backend) throw new Error('agent 未启动')
      if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Pion 后再使用此会话')
      await backend.startPromise
      this.assertHistoryAvailable()
      this.invalidateNotificationName(backend, true)
      try {
        await this.capabilityControl(backend, () => backend.client.setSessionName(normalizedName))
      } finally {
        this.invalidateNotificationName(backend)
      }
      await this.syncBackendSession(backend)
      await this.pushSessionInfo()
      void this.refreshSidebarSessions()
      return
    }

    const target = nativeIntent ? resolve(sessionPath) : await this.resolveListedSession(sessionPath)
    nativeIntent?.assertCurrent()
    const backendKey = this.backendKeysBySessionPath.get(target) ?? target
    const backend = this.backendPool.get(backendKey)
    const ownerCwd = this.sessionManagers.get(target)?.getCwd() ?? backend?.cwd
    this.assertHistoryAvailable()
    if (nativeIntent && (!backend || backend !== this.getActiveBackend())) throw new Error('Native session backend unavailable')
    if (backend) {
      if (backend.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Pion 后再使用此会话')
      await backend.startPromise
      nativeIntent?.assertCurrent()
      this.assertHistoryAvailable()
      this.invalidateNotificationName(backend, true)
      try {
        await this.capabilityControl(backend, () => backend.client.setSessionName(normalizedName), undefined, undefined, ownControl => {
          nativeIntent?.assertCurrent(ownControl)
          nativeIntent?.beforeMutation(ownControl)
        })
        // Positive SDK completion is independent of later UI publication.
        nativeIntent?.committed()
      } finally {
        this.invalidateNotificationName(backend)
      }
      this.sessionManagers.delete(target)
      this.sessionManagerSignatures.delete(target)
    } else {
      const manager = this.openSessionManager(target)
      manager.appendSessionInfo(normalizedName)
      this.sessionManagers.set(target, manager)
      this.sessionManagerSignatures.delete(target)
    }

    if (ownerCwd) this.sessionListCache?.invalidate(ownerCwd)
    if (this.activeSessionPath === target) await this.pushSessionInfo()
    void this.refreshSidebarSessions()
  }

  async setSteeringMode(mode: 'all' | 'one-at-a-time'): Promise<void> {
    if (!this.client) throw new Error('agent 未启动')
    await this.client.setSteeringMode(mode)
    await this.refresh()
  }

  async setFollowUpMode(mode: 'all' | 'one-at-a-time'): Promise<void> {
    if (!this.client) throw new Error('agent 未启动')
    await this.client.setFollowUpMode(mode)
    await this.refresh()
  }

  // ---------------------------------------------------------------- git branches / worktrees

  async listBranches(cwd: string): Promise<BranchInfo[]> {
    return listBranchInfos(cwd)
  }

  async createBranch(cwd: string, branchName: string, nativeHooks?: NativeWorktreeHooks): Promise<BranchInfo> {
    return createWorktreeBranch(cwd, branchName, nativeHooks)
  }

  async renameBranch(cwd: string, oldBranchName: string, newBranchName: string): Promise<BranchInfo> {
    return renameGitBranch(cwd, oldBranchName, newBranchName)
  }

  // ---------------------------------------------------------------- sessions list

  /** Share the verified metadata buckets and actual scans, without admitting the
   * legacy whole-list token reads/push for a paged native sidebar. */
  listSidebarMetadata(cwd: string): Promise<SessionMeta[]> {
    return (this.sessionDiscovery ??= new SessionDiscovery(() => this.sdkPaths().agentDir)).list(cwd)
  }

  private async loadSessionList(directory: string): Promise<SessionMeta[]> {
    const sessions = await this.listSidebarMetadata(directory)
    const sidebarRevision = this.sessionListRevision = (this.sessionListRevision ?? 0) + 1
    return sessions.map(session => ({ ...session, sidebarRevision }))
  }

  async listSessions(cwd?: string): Promise<SessionMeta[]> {
    const dir = cwd ?? this.status.cwd
    if (!dir) return []
    this.sessionListCache ??= new SessionListCache(directory => this.loadSessionList(directory), undefined, undefined, undefined, {
      // Optional statistics must not delay the first usable session rows.
      read: (session, directory) => (this.sessionTokenCache ??= new SessionTokenCache())
        .read(session.path, { id: session.id, cwd: directory }),
      capturePublish: (directory) => {
        const win = this.win
        const epoch = this.sessionListWindowEpoch
        if (!win) return undefined
        return (sessions) => {
          if (this.win !== win || this.sessionListWindowEpoch !== epoch
            || win.isDestroyed?.() || win.webContents.isDestroyed?.()) return
          // The existing push protocol scopes nonempty lists by header cwd.
          // Never send an ambiguous empty list or relabel another worktree.
          if (!sessions.length || sessions.some((session) => session.projectCwd !== directory)) return
          win.webContents.send(SESSIONS_CHANNEL, sessions)
        }
      }
    })
    return this.sessionListCache.list(dir)
  }

  // ---------------------------------------------------------------- state

  /** Allocate one exact draft backend through the tracked startup path. Mode is
   * staged here; the existing Send path applies it before dispatch. */
  async prepareNativeNewConversation(target: NativeConversationTarget, mode: AgentMode, assertCurrent: () => void): Promise<{
    info: SessionInfo; discard(): Promise<void>
  }> {
    const cwd = resolve(target.cwd)
    assertCurrent()
    this.assertHistoryAvailable()
    if (target.sessionPath !== null || target.sessionId !== null || cwd !== target.cwd
      || this.stopping || this.providerMutationInFlight || this.providerReloading
      || this.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Native draft startup unavailable')
    this.revokeComputerUseAgent()
    const generation = ++this.sessionSelectionGeneration
    const key = this.newSessionKey(cwd)
    this.nativePreparedKeys.add(key)
    this.desiredModes.set(key, mode)
    this.activeKey = key
    this.activeCwd = cwd
    this.activeSessionPath = undefined
    const assertSelection = () => {
      assertCurrent()
      if (this.stopping || this.sessionSelectionGeneration !== generation || this.activeKey !== key
        || this.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Native draft startup retired')
    }
    let preparedBackend: BackendRecord | undefined
    let preparedClient: RpcClient | undefined
    const discard = async () => {
      if (!this.nativePreparedKeys.delete(key)) return
      const backend = this.backendPool.get(key)
      if (backend && preparedBackend && (backend !== preparedBackend || backend.client !== preparedClient
        || backend.activeRunId || backend.pendingRunIds.length || backend.localFollowUps?.length
        || (this.sessionInfoSnapshots?.get(backend)?.info.messageCount ?? 0) > 0)) return
      this.desiredModes.delete(key)
      if (this.activeKey === key) {
        this.activeKey = null
        this.activeSessionPath = undefined
        ++this.sessionSelectionGeneration
      }
      // If global stop already started it owns this exact process and drains it.
      // On startup failure createBackend owns the stop attempt and quarantine.
      if (backend && !this.stopping) {
        if (backend.historyStopFailed) throw Object.assign(new Error('Draft writer exit unverified'), { closeUnknown: true })
        backend.historyMutation = true
        await this.stopHistoryWriter(backend)
        this.detachStoppedBackend(backend)
        this.pushRunningSessionPaths()
      }
    }
    try {
      const info = await this.prepareNativeConversation(target, assertSelection)
      assertSelection()
      preparedBackend = this.getActiveBackend() ?? undefined
      preparedClient = preparedBackend?.client
      if (!preparedBackend || capabilityNeedsApplication(preparedBackend)) throw new Error('Native draft capability receipt unavailable')
      return { info, discard }
    } catch (error) {
      await discard()
      throw error
    }
  }

  /** Observe an already bound session; dispatch stays on the original send/queue paths. */
  async captureNativeConversationSend(
    target: import('../../shared/desktop-protocol/native-conversation').NativeExistingConversationTarget,
    assertCurrent: () => void
  ): Promise<import('../../host/native/conversation/conversation').NativeConversationSendLease> {
    assertCurrent()
    const backend = this.getActiveBackend()
    const backendId = backend?.liveState?.backendId
    if (!backend || !backendId) throw new Error('Native conversation backend unavailable')
    const client = backend.client
    const scope = this.captureSessionInfoScope(backend)
    const selection = this.sessionSelectionGeneration
    const revision = this.historyRevision
    const sdkRoot = this.sdkRoot
    const assertCaptured = () => {
      assertCurrent()
      this.assertHistoryAvailable()
      if (this.requireNativeActiveBackend(target, backendId) !== backend
        || !this.sessionInfoScopeOwned(backend, scope) || backend.client !== client
        || this.sessionSelectionGeneration !== selection || this.historyRevision !== revision
        || this.activeCwd !== target.cwd || this.sdkRoot !== sdkRoot || this.providerMutationInFlight) {
        throw new Error('Native conversation send retired')
      }
    }
    assertCaptured()
    const info = await this.querySessionInfo(backend)
    assertCaptured()
    const mode = backend.modePrimed
    if (!info || info.sessionFile !== target.sessionPath || info.sessionId !== target.sessionId
      || (mode !== 'build' && mode !== 'plan')) throw new Error('Native conversation send identity unverified')
    return {
      info, mode, tracksSendInvocation: true,
      dispatch: (kind, message, images, accepted, onInvoked) => {
        assertCaptured()
        return kind === 'send' ? this.send(message, images, assertCaptured, accepted, onInvoked)
          : this.queue(message, images, assertCaptured, accepted, onInvoked)
      }
    }
  }

  /** First Send must never replace its prepared backend or enqueue a capability reload. */
  dispatchNativePrepared(target: NativeConversationTarget, backendId: string, kind: 'send' | 'queue',
    message: string, images?: ImageContent[], onAccepted?: () => void, onInvoked?: () => void): Promise<void> {
    const backend = this.requireNativeActiveBackend(target, backendId)
    const client = backend.client
    const assertPrepared = () => {
      if (this.requireNativeActiveBackend(target, backendId) !== backend || backend.client !== client) {
        throw new Error('Native draft backend changed')
      }
    }
    const accepted = () => { this.nativePreparedKeys.delete(backend.key); onAccepted?.() }
    const invoked = () => { this.nativePreparedKeys.delete(backend.key); onInvoked?.() }
    return kind === 'send' ? this.send(message, images, assertPrepared, accepted, invoked)
      : this.queue(message, images, assertPrepared, accepted, invoked)
  }

  private requireNativeActiveBackend(
    target: Pick<NativeConversationTarget, 'cwd' | 'sessionPath' | 'sessionId'>, backendId: string
  ): BackendRecord {
    const backend = this.getActiveBackend()
    // The caller's owned backend ID is bound to the session by its live RPC
    // receipt. The mutable display snapshot is not a second admission gate.
    if (!backend || !this.nativeBackendAvailable(backend) || backend.liveState?.backendId !== backendId
      || this.activeSessionPath !== target.sessionPath || backend.sessionPath !== target.sessionPath || backend.cwd !== target.cwd
      || this.getProjectTrust(backend.cwd).decision !== 'trusted'
      || (this.nativePreparedKeys?.has(backend.key) && capabilityNeedsApplication(backend))) {
      throw new Error('Native prepared backend unavailable')
    }
    return backend
  }

  /** Composition-only native Send/Resume. Metadata/selection stay read-only. */
  async prepareNativeConversation(
    target: { cwd: string; sessionPath: string | null; sessionId: string | null },
    assertCurrent: () => void,
    { resume = false, expectedBackendId }: { resume?: boolean; expectedBackendId?: string } = {}
  ): Promise<SessionInfo> {
    const cwd = target.cwd
    const targetPath = target.sessionPath ?? undefined
    const revision = this.historyRevision
    const assertAdmission = () => {
      assertCurrent()
      this.assertHistoryAvailable()
      if (this.getProjectTrust(cwd).decision !== 'trusted') throw new Error('Native conversation project is untrusted')
      if (this.stopping || this.historyRevision !== revision
        || (resume && (this.providerMutationInFlight || this.providerReloading))) {
        throw new Error('Native conversation selection changed')
      }
    }
    let selection = this.sessionSelectionGeneration
    if (resume) {
      if (!targetPath || !target.sessionId) throw new Error('Native conversation requires an existing session')
      assertAdmission()
      const switched = await this.selectListedSession(targetPath, { cwd, sessionId: target.sessionId, guard: assertAdmission })
      if (!switched) throw new Error('Native conversation selection changed')
      selection = switched.generation
    }
    const key = this.activeKey
    const initialPath = this.activeSessionPath
    const initialBackend = this.getActiveBackend()
    const initialClient = initialBackend?.client
    const assertSelection = () => {
      assertAdmission()
      if (!key || this.activeKey !== key || this.activeCwd !== cwd
        || this.sessionSelectionGeneration !== selection
        || (targetPath !== undefined && this.activeSessionPath !== targetPath)
        || (initialPath !== undefined && this.activeSessionPath !== initialPath)
        || (initialBackend && (this.getActiveBackend() !== initialBackend || initialBackend.client !== initialClient))) {
        throw new Error('Native conversation selection changed')
      }
    }
    assertSelection()
    const backend = expectedBackendId === undefined ? await this.ensureActiveBackend(assertSelection, resume)
      : this.requireNativeActiveBackend(target, expectedBackendId)
    const client = backend.client
    const assertBackend = () => {
      assertSelection()
      this.assertSessionNotQuarantined(backend.sessionPath)
      if (backend.key !== key || this.getActiveBackend() !== backend || backend.client !== client
        || backend.cwd !== cwd || !this.backendStillOwned(backend) || backend.phase !== 'running'
        || backend.historyStop?.client === client || backend.capability?.applyPromise || backend.capability?.quarantined
        || (targetPath !== undefined && backend.sessionPath !== targetPath)) {
        throw new Error('Native conversation backend changed')
      }
    }
    assertBackend()
    // Saved Resume already has an exact path. Use the one authoritative STATE
    // below for both its identity and the original lifecycle binding. Draft
    // allocation still synchronizes first so STATE projects its allocated path.
    if (!resume) {
      await this.syncBackendSession(backend)
      assertBackend()
    }
    const sessionPath = backend.sessionPath
    if (!sessionPath || this.activeSessionPath !== sessionPath) throw new Error('Native conversation session is unavailable')
    const info = await this.getNativeConversationState()
    assertBackend()
    if (!info?.sessionId || info.sessionFile !== sessionPath || backend.sessionPath !== sessionPath
      || this.activeSessionPath !== sessionPath || !info.liveState?.backendId
      || info.liveState.cwd !== cwd || info.liveState.sessionPath !== sessionPath
      || (target.sessionId !== null && info.sessionId !== target.sessionId)) {
      throw new Error('Native conversation identity is unverified')
    }
    if (resume && !backend.historyMutation) {
      this.bindBackendSession(backend, sessionPath, info)
      assertBackend()
      // Binding can restore genuine unsent runs. Include that local queue view.
      info.queuedMessages = this.projectedQueueSnapshot(backend)
    }
    if (resume && backend.modePrimed === undefined) {
      // The first-party extension restores the active branch on session_start.
      // Observe that branch on the actual client; never issue a /plan prompt.
      // Missing source/history proof leaves mode.get null without changing the
      // independently verified activation receipt.
      try {
        const capability = backend.capability
        const epoch = capability?.epoch
        const source = capability?.planCommandPath
        if (capability && capability.noticeClient === client && backend.capabilityNoticeEpoch === epoch
          && source && capability.commands && capabilityCommandFrom(capability.commands, 'plan', source)) {
          const { entries, leafId } = await client.getEntries()
          assertBackend()
          if (backend.capability === capability && capability.epoch === epoch && backend.modePrimed === undefined) {
            const marker = sessionBranch(entries, leafId).findLast(entry => entry.type === 'custom' && entry.customType === 'plan-mode-state')
            const data = marker?.type === 'custom' ? marker.data as { enabled?: unknown } | null : null
            if (!marker || typeof data?.enabled === 'boolean') {
              const mode = data?.enabled === true ? 'plan' : 'build'
              backend.modePrimed = mode
              this.desiredModes.set(backend.key, mode)
            }
          }
        }
      } catch { /* Optional mode observation; missing mode does not fail activation. */ }
      assertBackend()
    }
    return info
  }

  private nativeBackendAvailable(backend: BackendRecord): boolean {
    return this.backendStillOwned(backend) && backend.phase === 'running' && !!backend.liveState?.backendId
      && backend.historyStop?.client !== backend.client
      && !this.hostServicesClosing && !this.providerReloading
      && !this.newSessionInFlight && !this.messageRevertInFlight
      && !backend.capability?.applyPromise && !backend.capability?.quarantined
      && !(backend.sessionPath && this.quarantinedSessionPaths?.has(resolve(backend.sessionPath)))
  }

  private existingNativeBackend(
    target: { cwd: string; sessionPath: string | null; sessionId: string | null } | null
  ): BackendRecord | null {
    if (target === null || (target?.sessionPath === null && target?.sessionId === null)) return null
    const valid = (value: unknown): value is string => typeof value === 'string'
      && value.length > 0 && value.length <= 16_000 && !value.includes('\0')
    if (!target || !valid(target.cwd) || !isAbsolute(target.cwd)
      || !valid(target.sessionPath) || !isAbsolute(target.sessionPath) || !valid(target.sessionId)
      || resolve(target.cwd) !== target.cwd || resolve(target.sessionPath) !== target.sessionPath) {
      throw new Error('Native conversation identity is incomplete')
    }
    const candidates = [...this.backendPool.values()].filter(backend => backend.cwd === target.cwd
      && backend.sessionPath === target.sessionPath)
    if (candidates.length === 0) return null
    if (candidates.length !== 1 || !this.nativeBackendAvailable(candidates[0])) {
      throw new Error('Native conversation backend is retired')
    }
    return candidates[0]
  }

  /** Resolve one explicit pending click against the original private request.
   * The peer supplies correlation only; the existing owned RPC supplies the ID. */
  async nativePendingTarget(input: { kind: 'permission' | 'question'; requestId: string; cwd: string; sessionPath: string }, assertCurrent: () => void, verifyOwner: () => Promise<void>) {
    const { kind, requestId, cwd, sessionPath } = input
    const reject = () => { throw new Error('Pending session identity unavailable') }
    if (!isAbsolute(cwd) || resolve(cwd) !== cwd || !isAbsolute(sessionPath) || resolve(sessionPath) !== sessionPath) return reject()
    const getPending = () => kind === 'permission' ? this.pendingRequests.getToolPermission(requestId)
      : this.pendingRequests.getExtensionUi(requestId)
    const pending = getPending()
    const captured = pending?.scope
    const backend = captured?.backend
    if (!pending || !backend || !captured) return reject()
    const scope = this.captureSessionInfoScope(backend)
    const liveId = backend.liveState?.backendId
    const current = () => {
      assertCurrent()
      const expiry = pending.request.timeoutAt
      if (this.host?.nativeScopedEvents !== true || this.hostServicesClosing || !liveId
        || getPending() !== pending || pending.scope !== captured || pending.backendKey !== backend.key
        || (expiry !== null && !(expiry > Date.now()))
        || (kind === 'question' && (('source' in pending.request && pending.request.source === 'provider-auth')
          || ('scope' in pending.request && pending.request.scope === 'global')
          || ('secret' in pending.request && pending.request.secret === true)
          || pending.request.cwd !== cwd || pending.request.sessionPath !== sessionPath))
        || !this.pendingScopeOwned(captured, backend) || !this.nativeBackendAvailable(backend)
        || !this.sessionInfoScopeOwned(backend, scope) || backend.liveState?.backendId !== liveId
        || backend.cwd !== cwd || backend.sessionPath !== sessionPath) reject()
    }
    current()
    const state = await captured.client.getState()
    await verifyOwner()
    current()
    const sessionId = state.sessionId
    if (state.sessionFile !== sessionPath || typeof sessionId !== 'string' || !sessionId || sessionId.length > 512 || sessionId.includes('\0')
      || this.existingNativeBackend({ cwd, sessionPath, sessionId }) !== backend) return reject()
    return { cwd, sessionPath, sessionId }
  }

  private nativeStderrSources?: WeakMap<BackendRecord, { client: RpcClient; process: unknown; path?: string; id: string }>

  /** Explicit in-memory read, with no RPC or fallback to the globally active client. */
  readNativeRuntimeDiagnostics(target: NativeConversationTarget): NativeRuntimeDiagnostics {
    const unavailable = (status: NativeRuntimeDiagnostics['status']): NativeRuntimeDiagnostics => ({ status, stderr: unavailableStderr() })
    if (this.host?.nativeScopedEvents !== true || this.stopping || this.hostServicesClosing) return unavailable('unverified')
    if (!target.sessionPath || !target.sessionId) return unavailable('no-runtime')
    const candidates = [...this.backendPool.values()].filter(b => b.cwd === target.cwd && b.sessionPath === target.sessionPath)
    if (candidates.length !== 1) return unavailable(candidates.length ? 'unverified' : 'no-runtime')
    const [backend] = candidates
    const source = this.nativeStderrSources?.get(backend)
    const client = backend.client
    if (!source || source.client !== client || source.path !== target.sessionPath || source.id !== target.sessionId) {
      return unavailable(backend.phase === 'starting' ? 'starting' : 'unverified')
    }
    if (backend.historyStop?.client === client) return unavailable(backend.historyStopFailed ? 'failed' : 'stopping')
    if (!this.nativeBackendAvailable(backend)) return unavailable(backend.phase === 'error' ? 'failed' : 'unverified')
    const process = () => (client as unknown as { process?: unknown }).process
    if (source.process !== process()) return unavailable('unverified')
    const stderr = projectRuntimeStderr(() => client.getStderr())
    if (this.nativeStderrSources?.get(backend) !== source || backend.client !== client || source.process !== process()
      || !this.nativeBackendAvailable(backend) || backend.sessionPath !== target.sessionPath) return unavailable('unverified')
    return { status: 'running', stderr }
  }

  /** Native selection/status reads may describe an existing runtime only. */
  async getNativeConversationState(
    target?: { cwd: string; sessionPath: string | null; sessionId: string | null } | null
  ): Promise<SessionInfo | null> {
    if (target !== undefined) {
      const backend = this.existingNativeBackend(target)
      if (!backend || !target) return null
      const scope = this.captureSessionInfoScope(backend)
      const win = this.win
      const path = backend.sessionPath
      const sessionId = target.sessionId
      const backendId = backend.liveState?.backendId
      const owned = () => this.win === win && !win?.isDestroyed?.() && !win?.webContents.isDestroyed?.()
        && this.nativeBackendAvailable(backend) && this.sessionInfoScopeOwned(backend, scope)
        && backend.sessionPath === path && backend.liveState?.backendId === backendId
      if (!owned()) return null
      const info = await this.querySessionInfo(backend)
      if (!owned()) return null
      if (!info || info.sessionId !== sessionId || info.sessionFile !== path) {
        throw new Error('Native conversation identity is unverified')
      }
      const global = this.capabilitySettings?.getSnapshot()
      info.subagentsEnabled = (backend.subagentsEnabled ?? DEFAULT_SUBAGENTS_ENABLED)
        && (!this.capabilitySettings || (!!global && capabilityEnabled(global, 'tool:pion_subagents', 'subagent')))
        && (!backend.capability || (backend.capability.noticeClient === backend.client && backend.capability.notice?.subagentsEnabled === true))
      info.yolo = this.yoloSessions.has(backend.key)
      return info
    }
    const backend = this.getActiveBackend()
    if (!backend || backend.phase !== 'running') return null
    const scope = this.captureSessionInfoScope(backend)
    const key = this.activeKey
    const cwd = this.activeCwd
    const path = this.activeSessionPath
    const selection = this.sessionSelectionGeneration
    const revision = this.historyRevision
    const win = this.win
    const owned = () => this.win === win && !win?.isDestroyed?.() && !win?.webContents.isDestroyed?.()
      && this.activeKey === key && this.activeCwd === cwd && this.activeSessionPath === path
      && this.sessionSelectionGeneration === selection && this.historyRevision === revision
      && this.getActiveBackend() === backend && backend.phase === 'running'
      && this.sessionInfoScopeOwned(backend, scope)
      && !backend.capability?.applyPromise && !backend.capability?.quarantined
    if (!owned()) return null
    // Await the original existing-client RPC. Errors/unknown remain visible;
    // metadata reads never enter the persisted SDK-open or startup fallback.
    const info = await this.querySessionInfo(backend)
    if (!owned()) return null
    if (info) {
      const global = this.capabilitySettings?.getSnapshot()
      info.subagentsEnabled = (backend.subagentsEnabled ?? DEFAULT_SUBAGENTS_ENABLED)
        && (!this.capabilitySettings || (!!global && capabilityEnabled(global, 'tool:pion_subagents', 'subagent')))
        && (!backend.capability || (backend.capability.noticeClient === backend.client && backend.capability.notice?.subagentsEnabled === true))
      info.yolo = key ? this.yoloSessions.has(key) : false
    }
    return info
  }

  async getSessionInfo(): Promise<SessionInfo | null> {
    const backend = this.getActiveBackend()
    const revision = this.historyRevision
    const generation = this.sessionSelectionGeneration
    const scope = backend ? this.captureSessionInfoScope(backend) : undefined
    const info = await this.getSessionInfoSnapshot()
    if (backend !== this.getActiveBackend()
      || (backend && scope && !this.sessionInfoScopeOwned(backend, scope))
      || revision !== this.historyRevision || generation !== this.sessionSelectionGeneration) return null
    if (info && backend && (info.liveState?.revision !== backend.liveState?.revision
      || info.liveState?.cwd !== backend.cwd || info.liveState?.sessionPath !== backend.sessionPath)) {
      info.liveState = backend.liveState?.snapshot(backend.cwd, backend.sessionPath)
      // The refreshed replay fence also fences lifecycle flags: never pair new
      // agent_start/settled events with the earlier RPC's busy/compacting state.
      info.isStreaming = backend.busy
      info.isCompacting = backend.compacting
    }
    if (info) {
      const global = this.capabilitySettings?.getSnapshot()
      info.subagentsEnabled = (backend?.subagentsEnabled ?? DEFAULT_SUBAGENTS_ENABLED)
        && (!this.capabilitySettings || (!!global && capabilityEnabled(global, 'tool:pion_subagents', 'subagent')))
        && (!backend?.capability || (backend.capability.noticeClient === backend.client && backend.capability.notice?.subagentsEnabled === true))
    }
    if (info) info.yolo = this.activeKey ? this.yoloSessions.has(this.activeKey) : false
    return info
  }

  private async getSessionInfoSnapshot(): Promise<SessionInfo | null> {
    const backend = this.getActiveBackend()
    try {
      if (backend?.phase === 'running') return await this.toSessionInfo(backend)
      // Do not wait for extension/model initialization to describe persisted history.
      // A fresh session without a real SDK id has no snapshot yet.
      if (!this.activeSessionPath) return null
      const info = await this.readPersistedSessionInfo(this.activeSessionPath)
      return backend ? this.overlayBackendSessionInfo(backend, info) : info
    } catch {
      return null
    }
  }

  private async readPersistedSessionInfo(sessionPath: string): Promise<SessionInfo> {
    const manager = await this.openCurrentSessionManager(sessionPath)
    const context = manager.buildSessionContext()
    const preference = this.sessionModelPreferences?.getSessionModel(sessionPath)
    const model = context.messages.length === 0
      ? preference ?? context.model
      : context.model ?? preference
    return {
      provider: model?.provider,
      model: model?.modelId,
      modelId: model?.modelId,
      thinkingLevel: context.thinkingLevel,
      isStreaming: false,
      isCompacting: false,
      sessionFile: manager.getSessionFile(),
      sessionId: manager.getSessionId(),
      sessionName: manager.getSessionName(),
      messageCount: context.messages.length,
      pendingMessageCount: 0
    }
  }

  private overlayBackendSessionInfo(backend: BackendRecord, info: SessionInfo): SessionInfo {
    return {
      ...info,
      queuedMessages: this.projectedQueueSnapshot(backend),
      isStreaming: backend.busy,
      isCompacting: backend.compacting,
      liveState: backend.liveState?.snapshot(backend.cwd, backend.sessionPath)
    }
  }

  private captureLiveMessageRuntime(backend: BackendRecord, client: RpcClient): Omit<LiveMessageIdentityScope, 'sessionId'> | undefined {
    const { capability, cwd, sessionPath } = backend
    const notice = capability?.notice
    if (!this.backendStillOwned(backend) || backend.client !== client || backend.phase !== 'running'
      || !capability || !sessionPath || !notice?.runtimeId || capability.applyPromise || capability.quarantined
      || capability.noticeClient !== client || backend.capabilityNoticeEpoch !== capability.epoch
      || notice.cwd !== cwd || notice.sessionPath !== sessionPath) return
    return { cwd, sessionPath, runtimeId: notice.runtimeId }
  }

  /** Ordinary lifecycle/custom entries still need both positive capability and STATE receipts. */
  private captureLiveMessageIdentityScope(backend: BackendRecord, client: RpcClient,
    source = this.captureLiveMessageRuntime(backend, client)): LiveMessageIdentityScope | undefined {
    const cached = this.sessionInfoSnapshots?.get(backend)
    if (!source || !cached || !this.sessionInfoScopeOwned(backend, cached)
      || cached.revision !== this.historyRevision || cached.identitySelectionGeneration !== this.sessionSelectionGeneration
      || cached.identityRuntimeId !== source.runtimeId || cached.sessionPath !== source.sessionPath
      || cached.info.sessionFile !== source.sessionPath || !cached.info.sessionId) return
    return { ...source, sessionId: cached.info.sessionId }
  }

  private captureSessionInfoScope(backend: BackendRecord): BackendSessionInfoScope {
    return { client: backend.client, cwd: backend.cwd, capability: backend.capability, capabilityEpoch: backend.capability?.epoch }
  }

  private sessionInfoScopeOwned(backend: BackendRecord, scope: BackendSessionInfoScope): boolean {
    return !this.stopping && this.backendPool.get(backend.key) === backend && backend.client === scope.client
      && backend.cwd === scope.cwd && backend.capability === scope.capability && backend.capability?.epoch === scope.capabilityEpoch
  }

  private async toSessionInfo(backend: BackendRecord): Promise<SessionInfo | null> {
    this.sessionInfoQueries ??= new WeakMap()
    this.sessionInfoSnapshots ??= new WeakMap()
    const scope = this.captureSessionInfoScope(backend)
    const cachedInfo = (previousEpoch = false): SessionInfo | null => {
      const cached = this.sessionInfoSnapshots?.get(backend)
      return cached && cached.revision === this.historyRevision && cached.sessionPath === backend.sessionPath
        && cached.client === scope.client && cached.cwd === scope.cwd && cached.capability === scope.capability
        && (previousEpoch || cached.capabilityEpoch === scope.capabilityEpoch)
        ? this.overlayBackendSessionInfo(backend, cached.info) : null
    }
    // The replacement's default model/name is an intermediate state. Do not
    // query/cache it or read an empty allocated path as persisted history.
    if (backend.capability?.applyPromise || backend.capability?.quarantined) return cachedInfo(true)
    let query = this.sessionInfoQueries.get(backend)
    if (!query || !this.sessionInfoScopeOwned(backend, query)) {
      const previous = query
      const read = () => this.sessionInfoScopeOwned(backend, scope)
        && !backend.capability?.applyPromise && !backend.capability?.quarantined ? this.querySessionInfo(backend) : null
      // Keep the earlier actual RPC in the chain until it settles. A new epoch
      // needs a fresh read, not the old result or a concurrent replacement RPC.
      query = { ...scope, promise: previous ? previous.promise.catch(() => null).then(read) : Promise.resolve(read()) }
      this.sessionInfoQueries.set(backend, query)
      const entry = query
      const release = () => {
        if (this.sessionInfoQueries?.get(backend) === entry) this.sessionInfoQueries.delete(backend)
      }
      // No timer can release this slot: getState still has its own SDK deadline.
      void entry.promise.then(release, release)
    }
    let timer: ReturnType<typeof setTimeout> | undefined
    const timeout = new Promise<null>((resolve) => { timer = setTimeout(() => resolve(null), 2_000) })
    let info: SessionInfo | null
    try {
      info = await Promise.race([query.promise, timeout])
    } catch {
      info = null
    } finally {
      clearTimeout(timer)
    }
    if (!this.sessionInfoScopeOwned(backend, scope)) return null
    if (backend.capability?.applyPromise || backend.capability?.quarantined) return cachedInfo(true)
    if (info) return { ...info }
    const cached = cachedInfo()
    if (cached) return cached
    const path = backend.sessionPath
    if (!path) return null
    const persisted = await this.readPersistedSessionInfo(path)
    return this.sessionInfoScopeOwned(backend, scope) && backend.sessionPath === path
      && !backend.capability?.applyPromise && !backend.capability?.quarantined
      ? this.overlayBackendSessionInfo(backend, persisted) : null
  }

  private nativeSessionControls(backend: BackendRecord, state: Awaited<ReturnType<RpcClient['getState']>>) {
    if (this.host?.nativeScopedEvents !== true || !this.nativeBackendAvailable(backend)
      || state.sessionFile !== backend.sessionPath || !state.sessionId) return undefined
    const mode = backend.modePrimed
    const active = this.getActiveBackend() === backend && this.activeCwd === backend.cwd
      && this.activeSessionPath === backend.sessionPath
    // Use the get_state model and the same pure resolver as the SDK's
    // get_available_thinking_levels handler.
    // No catalogue, credentials, additional RPC, or provider request is needed.
    const model = state.model
    try {
      const selected = model ? {
        provider: nativeModelText(model.provider, 128), id: nativeModelText(model.id),
        transport: nativeModelText('api' in model ? model.api : undefined, 64),
      } : null
      const levels = selected && model && typeof model.reasoning === 'boolean'
        ? getSupportedThinkingLevels(model) : []
      const thinking = state.thinkingLevel && levels.includes(state.thinkingLevel) ? state.thinkingLevel : null
      return { mode: mode === 'build' || mode === 'plan' ? mode : null, active, selected, levels, thinking }
    } catch {
      return { mode: mode === 'build' || mode === 'plan' ? mode : null, active, selected: null, levels: [], thinking: null }
    }
  }

  private async querySessionInfo(backend: BackendRecord): Promise<SessionInfo | null> {
    const scope = this.captureSessionInfoScope(backend)
    const notificationNameEpoch = this.notificationNameEpochs?.get(backend)
    const identitySelectionGeneration = this.sessionSelectionGeneration
    const identityRuntimeId = backend.capability?.noticeClient === scope.client
      && backend.capabilityNoticeEpoch === scope.capability?.epoch ? scope.capability?.notice?.runtimeId : undefined
    const revision = this.historyRevision
    const sessionPath = backend.sessionPath
    const lifecycle = this.dispatchLifecycle(backend).generation
    const busy = backend.busy
    const compacting = backend.compacting
    const state = await scope.client.getState()
    // Late results may warm only their exact client/runtime epoch, never an
    // application intermediate or an A → B → A replacement at the same path.
    if (!this.sessionInfoScopeOwned(backend, scope) || backend.capability?.applyPromise || backend.capability?.quarantined
      || revision !== this.historyRevision || sessionPath !== backend.sessionPath) return null
    const model = state.model
    const lifecycleChanged = lifecycle !== this.dispatchLifecycle(backend).generation
      || busy !== backend.busy || compacting !== backend.compacting
    const info: SessionInfo = {
      ...(this.host?.nativeScopedEvents === true ? { nativeControls: this.nativeSessionControls(backend, state) } : {}),
      provider: model?.provider,
      model: model?.name ?? model?.id,
      modelId: model?.id,
      thinkingLevel: state.thinkingLevel,
      isStreaming: lifecycleChanged ? backend.busy : state.isStreaming || backend.busy,
      isCompacting: lifecycleChanged ? backend.compacting : state.isCompacting || backend.compacting,
      sessionFile: state.sessionFile,
      sessionId: state.sessionId,
      sessionName: state.sessionName,
      autoCompactionEnabled: state.autoCompactionEnabled,
      steeringMode: state.steeringMode,
      followUpMode: state.followUpMode,
      messageCount: state.messageCount,
      pendingMessageCount: state.pendingMessageCount,
      queuedMessages: this.projectedQueueSnapshot(backend),
      liveState: backend.liveState?.snapshot(backend.cwd, backend.sessionPath)
    }
    this.sessionInfoSnapshots?.set(backend, { ...scope, revision, sessionPath, info, notificationNameEpoch,
      identityRuntimeId, identitySelectionGeneration })
    return info
  }

  private async pushSessionInfo(): Promise<void> {
    const generation = this.sessionSelectionGeneration
    const backend = this.getActiveBackend()
    const scope = backend ? this.captureSessionInfoScope(backend) : undefined
    const revision = this.historyRevision
    const activeKey = this.activeKey
    const activeSessionPath = this.activeSessionPath
    const info = await this.getSessionInfo()
    if (revision !== this.historyRevision || generation !== this.sessionSelectionGeneration
      || this.getActiveBackend() !== backend || (backend && scope && !this.sessionInfoScopeOwned(backend, scope))
      || this.activeKey !== activeKey || this.activeSessionPath !== activeSessionPath) return
    this.win?.webContents.send(STATE_CHANNEL, info)
  }

  private async refreshSidebarSessions(invalidate = true): Promise<void> {
    const cwd = this.status.cwd
    if (invalidate && cwd) this.sessionListCache?.invalidate(cwd)
    try {
      const sessions = await this.listSessions(cwd)
      if (this.status.cwd !== cwd) return
      this.win?.webContents.send(SESSIONS_CHANNEL, sessions)
    } catch (error) {
      // Retain the renderer's last known rows; a failed scan is not zero sessions.
      console.warn('[pion] sidebar session refresh failed:', error)
    }
  }

  /** Push state + session list + branch tree to the renderer. */
  private async refresh(): Promise<void> {
    const generation = this.sessionSelectionGeneration
    const backend = this.getActiveBackend()
    const scope = backend ? this.captureSessionInfoScope(backend) : undefined
    const revision = this.historyRevision
    const activeKey = this.activeKey
    const activeSessionPath = this.activeSessionPath
    const activeCwd = this.activeCwd
    const [info, sessions, tree] = await Promise.all([
      this.getSessionInfo(),
      this.listSessions(),
      this.getTree()
    ])
    // A slow response from the previous backend must never overwrite the
    // state of a session selected while the refresh was in flight.
    if (
      revision !== this.historyRevision ||
      generation !== this.sessionSelectionGeneration ||
      this.getActiveBackend() !== backend ||
      (backend && scope && !this.sessionInfoScopeOwned(backend, scope)) ||
      this.activeKey !== activeKey ||
      this.activeSessionPath !== activeSessionPath ||
      this.activeCwd !== activeCwd
    ) return
    this.win?.webContents.send(STATE_CHANNEL, info)
    this.win?.webContents.send(SESSIONS_CHANNEL, sessions)
    this.win?.webContents.send(TREE_CHANNEL, tree)
  }
}
