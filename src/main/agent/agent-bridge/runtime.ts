import type { NativeP4CommandLease } from '../../../host/native/business/commands'
import { dirname, isAbsolute, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import type { AgentHostServices, AgentHostWindow } from '../../../host/agent-host'
import type { AgentRuntimeFactory } from '../../../host/agent-runtime'
import { GeneratedImageHandoff } from './generated-image-handoff'
import type { GeneratedImageScope } from '../generated-image-bridge-receipt'
import type { NativeConversationTarget, NativeExistingConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { NativeRuntimeDiagnostics } from '../../../shared/desktop-protocol/native-command-diagnostics'
import { attachPolicyOwnerPipe } from '../../../host/policy-pipe'
import type { Duplex } from 'node:stream'
import { describeAgentSdkPaths, type AgentSdkPaths } from '../../../host/agent-sdk-paths'
import type { QuestionSettingsStore } from '../../question-settings'
import type { UsageLedgerCollector } from '../../../shared/usage-overview'
import type { CapabilitySettingsStore } from '../../capability-settings'
import type { QuestionWaitMetadata } from '../../../shared/question-settings'
import type { PiChangelog } from '../../../shared/slash-command-protocol'
import { ProjectTrustStore, RpcClient, SessionManager } from '@earendil-works/pi-coding-agent'
import type {
  AddModelProviderInput, AgentCapabilities, AgentMode, AgentStatus, BranchInfo, ExtensionUiRequest,
  ExtensionUiResponse, ForkMessageOption, ModelOption, ModelProviderAuthState, ModelProviderInfo,
  ProjectToolPermissionPolicy, ProjectTrustInfo, QueuedMessagesSnapshot, RunCheckpointStatus,
  SessionHistoryIndex, SessionInfo, SessionMeta, SessionTaskRun, SkillInfo, SlashCommandInfo,
  ToolPermissionRequest, WireEntry
} from '../../../shared/types'
import { AsyncLocalStorage } from 'node:async_hooks'
import type { NativeWorktreeHooks } from '../../git'
import { ensureRunCheckpoint, refreshRunCheckpoint, rollbackRunCheckpoint } from './run-checkpoints'
import type { RunOperation } from '../../../shared/operations'
import { RunStore } from '../../run-store'
import { ToolPermissionStore } from '../../tool-permissions'
import { BackendPool } from '../backend-pool'
import { SessionListCache } from '../session-list-cache'
import { SessionDiscovery, sessionDiscoveryDirectory } from '../session-discovery'
import type { SessionPublicationFact } from '../session-publication'
import { SessionNotificationTurn } from '../session-notification'
import type { NotificationSessionContext, SessionCompletionNotice } from '../../system-notifications'
import type { ToolReceiptArchive } from '../tool-receipt-archive'
import { SubagentSessionStore } from '../subagent-session-store'
import type { SubagentSessionList } from '../../../shared/subagent-sessions'
import { PendingRequestStore } from '../pending-requests'
import { BackendQueue } from './queue'
import { ProviderAuthUi } from '../provider-auth-ui'
import type { SessionModelPreferenceStore } from '../../app-settings'
import { ProviderConfigStore } from '../../provider-config'
import type { ProviderVisibilityStore } from '../../provider-visibility'
import { ProviderAuthService } from '../../provider-auth'
import {
  captureSessionBranch, openCurrentSessionSource, withListedSessionOpen, type PendingSessionSourceStat,
  type SessionBranchMembership
} from './session-source'
import { STATUS_CHANNEL } from '../constants'
import type {
  BackendRecord, BackendSessionInfoQuery, BackendSessionInfoScope, BackendSessionInfoSnapshot,
  PendingExtensionUi, PendingBackendScope, ProviderAuthOperation, PushedTree, RunCompletedListener,
  SessionCompletedListener, ToolPermissionRequestedListener
} from '../types'
import * as subagentSessions from './subagent-sessions'
import * as receipts from './receipts'
import * as dispatch from './dispatch'
import * as worktrees from './worktrees'
import * as capabilities from './capabilities'
import * as notifications from './notifications'
import * as permissions from './permissions'
import * as providers from './providers'
import * as runs from './runs'
import * as projectTrust from './project-trust'
import * as backendStart from './backend-start'
import * as sessionTransfer from './session-transfer'
import * as followUps from './follow-ups'
import * as backendEvents from './backend-events'
import * as backendStop from './backend-stop'
import * as send from './send'
import * as sessions from './sessions'
import * as branchPublication from './branch-publication'
import * as sessionIntent from './session-intent'
import * as rewind from './rewind'
import * as history from './history'
import * as modes from './modes'
import * as models from './models'
import * as tasks from './tasks'
import * as commands from './commands'
import * as preferences from './preferences'
import * as conversation from './conversation'
import * as sessionInfo from './session-info'

export interface CapturedClient {
  client: RpcClient
  assertCurrent(): void
}

// Domain functions take the owning bridge first. Forward the remaining arguments unchanged.
type BridgeArgs<F> = F extends (bridge: never, ...args: infer A) => unknown ? A : never

/** Internal state and dispatch for a single host. Use the public AgentBridge entry point. */
export class BridgeRuntime {
  subagentRuntimeSources?: WeakMap<BackendRecord, Set<string>>
  /** Stable captured-child adapter, shared by startup, UI stops and shutdown. */
  processStopClients?: WeakMap<RpcClient, RpcClient>
  historyStopStatusErrors?: WeakMap<BackendRecord, {
    client: RpcClient; generation: number; cwd: string; path: string; status: AgentStatus
  }>
  readonly backendPool = new BackendPool()
  subagentSessionStore?: SubagentSessionStore
  hiddenSubagentBackends?: Set<string>
  deletedSubagentParentPaths?: Set<string>
  subagentVisibilityRevision?: number
  stopping = false
  stopInFlight?: Promise<void>
  hostServicesClosing = false
  hostServicesShutdown?: Promise<void>
  sessionRemovalPaths?: Set<string>
  usageLedger?: UsageLedgerCollector
  capabilitySettings?: CapabilitySettingsStore
  capabilityScheduleQueued = false
  readonly backendKeysBySessionPath = new Map<string, string>()
  readonly desiredModes = new Map<string, AgentMode>()
  /** null only while Start is allocating the initial SDK identity. */
  readonly nativeDrafts = new Map<string, {
    backend: BackendRecord; client: RpcClient; backendId: string; target: NativeExistingConversationTarget
  } | null>()
  /** Sessions whose latest completed run the user has not opened yet. */
  readonly unreadSessionPaths = new Map<string, {
    generation: number; cwd: string; sessionId?: string; title?: string
    firstGeneration?: number; completionCount?: number; completionPreview?: { runId: string; text: string }
  }>()
  unreadGeneration = 0
  /** Sessions whose tool-permission prompts are auto-approved (yolo mode). */
  readonly yoloSessions = new Set<string>()
  readonly sessionManagers = new Map<string, SessionManager>()
  sessionListCache?: SessionListCache
  sessionDiscovery?: SessionDiscovery
  sessionListRevision = 0
  readonly sessionManagerSignatures = new Map<string, string>()
  readonly sessionCompletedListeners = new Set<SessionCompletedListener>()
  readonly toolPermissionRequestedListeners = new Set<ToolPermissionRequestedListener>()
  readonly runCompletedListeners = new Set<RunCompletedListener>()
  projectTrustStore?: ProjectTrustStore
  sdkRoot?: AgentSdkPaths
  readonly toolPermissionStore = new ToolPermissionStore(() => this.hostUserData())
  questionSettings?: QuestionSettingsStore
  policyEpoch = {}
  readonly policyPipes = new WeakMap<RpcClient, ReturnType<typeof attachPolicyOwnerPipe>>()
  readonly policySessionGrants = new WeakMap<RpcClient, { epoch: object; combinations: Set<string> }>()
  readonly policyPendingScopes = new Map<string, () => void>()
  readonly pendingRequests: PendingRequestStore
  readonly providerAuthUi: ProviderAuthUi
  providerMutationInFlight = false
  providerAuthOperation: ProviderAuthOperation | null = null
  nativeAuthObserver?: () => void
  generatedImageRuntimeGenerations?: WeakMap<BackendRecord, object>
  readonly generatedImageBranchReads = new WeakMap<BackendRecord, Set<Promise<unknown>>>()
  nativeGeneratedImageObserver?: (receipt: object, target: GeneratedImageScope) => Promise<void>
  readonly generatedImages = new GeneratedImageHandoff()
  nativeProviderCatalogue: ModelProviderInfo[] | null = null
  newSessionInFlight: Promise<void> | null = null
  sessionSelectionGeneration = 0
  /** Event generations are backend-local: RPC responses have no run/event correlation ID. */
  dispatchLifecycles?: WeakMap<BackendRecord, { generation: number; token?: symbol }>
  queues?: WeakMap<BackendRecord, BackendQueue>
  backendEventSources?: WeakMap<BackendRecord, { client: RpcClient; cwd: string }>
  questionWaitStages?: WeakMap<BackendRecord, QuestionWaitMetadata & { scope: PendingBackendScope }>
  /** UI deadlines stop waiting, not the underlying RPC; retain its slot until settlement. */
  sessionInfoQueries?: WeakMap<BackendRecord, BackendSessionInfoQuery>
  sessionInfoSnapshots?: WeakMap<BackendRecord, BackendSessionInfoSnapshot & {
    identityRuntimeId?: string
    identitySelectionGeneration: number
  }>
  notificationTurns?: WeakMap<BackendRecord, SessionNotificationTurn>
  notificationNameEpochs?: WeakMap<BackendRecord, { pending: boolean }>
  toolReceiptArchive?: ToolReceiptArchive
  toolReceiptScopes?: WeakMap<BackendRecord, { id: string; client: RpcClient; retired: boolean; seen: Set<string>; archiveFailed?: boolean }>
  toolReceiptArchiveErrorReported = false
  branchDeletionCwd?: string
  changingWorktrees?: ReadonlySet<string>
  nativeGitMutationScope = new AsyncLocalStorage<object>()
  nativeGitMutationLease?: object
  sessionCommandReads?: Set<Promise<unknown>>
  historyRevision = 0
  activeKey: string | null = null
  activeCwd: string | undefined
  activeSessionPath: string | undefined
  win: AgentHostWindow | null = null
  status: AgentStatus = { phase: 'stopped' }
  readonly pendingTelemetryPushes = new Map<string, RunOperation>()
  telemetryPushTimer: ReturnType<typeof setTimeout> | null = null
  metricSample = 0
  /**
   * Reuse one parsed JSONL manager while the file signature is unchanged.
   * Session switching previously reparsed the same large file for validation,
   * the newest page, and the history index in immediate succession.
   */
  readonly sessionSourceStats = new Map<string, PendingSessionSourceStat>()
  sessionPublicationFacts = new Set<SessionPublicationFact>()
  /** Failed file/FD transactions retain only their original resources. */
  nativeSessionFileUnknown = new Set<object>()
  // A selection change leaves each warm manager's branch intact. Reopening
  // the file replaces the manager without pinning its old SDK entries here.
  branchMemberships?: WeakMap<SessionManager, SessionBranchMembership>
  nativeExistingModelSnapshot?: { assertCurrent(): void; models: { provider: string; id: string }[] }
  nativeCommandReceipts = new WeakMap<BackendRecord, NativeP4CommandLease>()
  // Page deadlines stop waiting, not SDK initialization. Keep the actual read
  // shared until it settles, including across window/renderer replacements.
  subagentModelsRead: { promise: Promise<ModelOption[]>; stale?: boolean } | null = null
  nativeStderrSources?: WeakMap<BackendRecord, { client: RpcClient; process: unknown; path?: string; id: string }>

  constructor(
    public readonly runStore: RunStore,
    public readonly sessionModelPreferences?: SessionModelPreferenceStore,
    public providerConfigStore?: ProviderConfigStore,
    public providerAuthService?: ProviderAuthService,
    public readonly providerVisibility?: ProviderVisibilityStore,
    public readonly host?: AgentHostServices,
    public readonly runtimeFactory?: AgentRuntimeFactory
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
    if (this.host?.nativeScopedEvents === true) this.runStore.onInvalidated(() => this.scheduleRunTelemetry())
    else this.runStore.onChanged(run => this.scheduleRunTelemetry(run))
  }

  /** Compatibility accessor for methods that operate on the selected session. */
  get client(): RpcClient | null {
    const backend = this.getActiveBackend()
    if (backend?.historyStopFailed) throw new Error('无法确认旧 Agent 已退出，请重启 Oneiron 后再使用此会话')
    if (backend?.capability?.applyPromise) throw new Error('能力开关应用中')
    return backend?.client ?? null
  }

  subagentSessions(): SubagentSessionStore {
    return this.subagentSessionStore ??= new SubagentSessionStore(() => this.pushSubagentSessions())
  }

  /** Holds the actual helper Promise, including unknown-close quarantine. */
  async withNativeGitMutation<T>(cwd: string, operation: () => Promise<T>): Promise<T> {
    this.assertNativeGitMutationReady(cwd)
    if (this.nativeGitMutationLease) {
      if (this.nativeGitMutationScope.getStore() === this.nativeGitMutationLease) return operation()
      throw new Error('Git 操作正在进行')
    }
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
      if (this.nativeGitMutationLease === lease) this.nativeGitMutationLease = undefined
    }
  }

  /** Directory changes and explicit session removals share the original SDK stop
   * barrier. A session-only selection leaves unrelated idle clients mounted. */
  async withProjectWritersStopped<T>(cwds: ReadonlySet<string>, assertCurrent: () => void, change: () => Promise<T>,
    affected?: (cwd: string, path?: string) => boolean) {
    const reserved = new Set<BackendRecord>()
    const check = async () => {
      assertCurrent()
      for (const cwd of cwds) this.assertWorktreeWritersIdle(cwd, reserved)
    }
    await this.runStore.load()
    this.changingWorktrees = cwds
    try {
      await check()
      await this.stopWorktreeWriters(cwds, reserved, check, affected)
      return await change()
    } finally {
      for (const backend of reserved) {
        backend.historyMutation = false
        backend.busy = false
      }
      this.changingWorktrees = undefined
    }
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
      authorize: options.authorize, bot: options.bot, creation: options.creation,
      ...(this.host?.nativeScopedEvents === true && this.nativeGeneratedImageObserver ? imagePorts : {}),
      onRetire: options.onRetire
    })
  }

  requireHost(): AgentHostServices {
    if (!this.host) throw new Error('Agent 宿主服务尚未接线')
    return this.host
  }

  sdkPaths(): AgentSdkPaths {
    return this.sdkRoot ??= describeAgentSdkPaths(this.requireHost().sdkAgentDirPath())
  }

  trustStore(): ProjectTrustStore {
    return this.projectTrustStore ??= new ProjectTrustStore(this.sdkPaths().agentDir)
  }

  authService(): ProviderAuthService {
    if (this.hostServicesClosing) throw new Error('Agent 宿主正在关闭')
    return this.providerAuthService ??= ProviderAuthService.forAgentDir(this.sdkPaths().agentDir)
  }

  configStore(): ProviderConfigStore {
    if (this.hostServicesClosing) throw new Error('Agent 宿主正在关闭')
    return this.providerConfigStore ??= new ProviderConfigStore(this.sdkPaths().agentDir)
  }

  hostUserData(): string {
    const path = this.requireHost().userDataPath()
    if (typeof path !== 'string' || !isAbsolute(path) || path.includes('\0')) throw new Error('Agent 宿主配置目录无效')
    return path
  }

  getActiveBackend(): BackendRecord | null {
    return this.activeKey ? this.backendPool.get(this.activeKey) ?? null : null
  }

  configureUsageLedger(ledger: UsageLedgerCollector): void {
    this.usageLedger = ledger
  }

  /** Synchronous service guard; reservations/actual pending slots cover awaited work. */
  assertWorktreeMutationAvailable(): void {
    this.assertHistoryAvailable()
    if (this.changingWorktrees && this.nativeGitMutationScope.getStore() !== this.nativeGitMutationLease) {
      throw new Error('工作树正在变更')
    }
  }

  /** The deletion transaction checks the target backend. Composition owns Verification and PTY. */
  assertNativeGitMutationReady(cwd: string): void {
    if (!isAbsolute(cwd) || cwd.includes('\0')) throw new Error('Native Git cwd required')
    const { rules } = this.toolPermissionStore.getPolicySnapshot(cwd)
    if (rules.write === "deny" || rules.shell === "deny" || rules.external === "deny") throw new Error("Native Git mutation denied by current policy")
    if (this.getProjectTrust(cwd).decision !== "trusted") throw new Error("Native Git project is untrusted")
    this.assertWorktreeMutationAvailable()
  }

  assertHistoryAvailable(): void {
    if (this.hostServicesClosing || this.stopping) throw new Error("Agent 宿主正在关闭")
  }

  assertSessionLoadAllowed(sessionPath?: string): void {
    if (sessionPath && (this.branchDeletionCwd || this.changingWorktrees)) {
      const bucket = dirname(resolve(sessionPath))
      if ((this.branchDeletionCwd && bucket === this.sessionDirFor(this.branchDeletionCwd))
        || (this.changingWorktrees && [...this.changingWorktrees].some(cwd => bucket === this.sessionDirFor(cwd)))) {
        throw new Error('工作树正在变更')
      }
    }
    if (sessionPath && this.sessionRemovalPaths?.has(resolve(sessionPath))) {
      throw new Error('正在归档并删除会话，请稍后重试')
    }
  }

  /** Applies host admission while preserving the caller's actual Promise. */
  async withSessionOperation<T>(operation: () => T | Promise<T>): Promise<T> {
    this.assertHistoryAvailable()
    try {
      return await operation()
    } finally {
      this.scheduleCapabilityApplications()
    }
  }

  bind(win: AgentHostWindow): void {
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

      this.win = null
    }
  }

  getStatus(): AgentStatus {
    return this.status
  }

  /** Permanently retire host admission; ordinary workspace stop remains reusable. */
  retire(): void {
    this.hostServicesClosing = true
    this.branchMemberships = undefined
    this.cancelModelProviderAuth()
  }

  /** Composition root first stops SDK producers and drains ingress, then closes these stores. */
  shutdownServices(): Promise<void> {
    this.retire()
    return this.hostServicesShutdown ??= Promise.resolve().then(async () => {
      const outcomes = await Promise.allSettled([
        this.toolPermissionStore.shutdown(), this.providerAuthService?.shutdown(),
        this.sessionDiscovery?.drain(), this.sessionListCache?.drain(),
        ...(this.sessionCommandReads ?? [])
      ])
      const errors = outcomes.flatMap(result => result.status === 'rejected' ? [result.reason] : [])
      const closeUnknown = errors.some(error => (error as { closeUnknown?: boolean } | null)?.closeUnknown === true)
      if (errors.length) throw Object.assign(new AggregateError(errors, 'Agent 宿主服务关闭未核验'), { closeUnknown })
    })
  }

  /** Keep each actual native mutation Promise through settlement. */
  async capabilityControl<T>(backend: BackendRecord, operation: () => Promise<T>, signal?: AbortSignal, beforeInvoke?: (ownControl?: Promise<T>) => void): Promise<T> {
    signal?.throwIfAborted()
    if (!backend.capability) { beforeInvoke?.(); return operation() }
    if (backend.capability.applyPromise) throw new Error('能力运行时正在应用')
    const client = backend.client
    const pending: Promise<T> = Promise.resolve().then(() => {
      if (!this.backendStillOwned(backend) || backend.client !== client) throw new Error('原生命令所属后端已改变')
      signal?.throwIfAborted()
      beforeInvoke?.(pending)
      return operation()
    })
    const controls = backend.controlDispatchPromises ??= new Set()
    controls.add(pending)
    try { return await pending } finally {
      controls.delete(pending)
      this.scheduleCapabilityApplications()
    }
  }

  getToolPermissionExtensionPath(): Promise<string> {
    return this.toolPermissionStore.ensureExtension()
  }

  ensureRunCheckpoint(backend: BackendRecord): Promise<void> {
    return ensureRunCheckpoint(backend, this.runStore, () => {
      if (this.activeKey === backend.key) this.pushRunCheckpoint()
    }, () => this.scheduleCapabilityApplications())
  }

  refreshRunCheckpoint(backend: BackendRecord): Promise<RunCheckpointStatus | null> {
    return refreshRunCheckpoint(backend, () => {
      if (this.activeKey === backend.key) this.pushRunCheckpoint()
    }, () => this.scheduleCapabilityApplications())
  }

  async rollbackRunCheckpoint(): Promise<RunCheckpointStatus> {
    return rollbackRunCheckpoint(this.getActiveBackend(), this.runStore, () => this.pushRunCheckpoint())
  }

  newSessionKey(cwd: string): string {
    return `new:${resolve(cwd)}:${randomUUID()}`
  }

  /** pi derives the session bucket from the cwd the same way; keep in sync. */
  sessionDirFor(cwd: string): string {
    return this.host?.bots?.sessionDirectory(cwd) ?? sessionDiscoveryDirectory(cwd, this.sdkPaths().agentDir)
  }

  projectedQueueSnapshot(backend: BackendRecord): QueuedMessagesSnapshot {
    return this.backendQueue(backend).snapshot(this.runStore)
  }

  getStderr(): string {
    return this.client?.getStderr() ?? ''
  }

  openCurrentSessionSource(sessionPath: string, assertSourceCurrent?: () => void): ReturnType<typeof openCurrentSessionSource> {
    return openCurrentSessionSource(sessionPath, this.sessionManagers, this.sessionManagerSignatures,
      this.sessionSourceStats, assertSourceCurrent)
  }

  captureSessionBranch(path: string, manager: SessionManager): SessionBranchMembership {
    return captureSessionBranch(this.branchMemberships ??= new WeakMap(), path, manager)
  }

  withListedSessionOpen<T extends { manager: SessionManager }>(sessionPath: string, assertCurrent: (() => void) | undefined,
    openSource: (path: string, guard: () => void) => Promise<T>): Promise<T & { path: string }> {
    return withListedSessionOpen(sessionPath, assertCurrent, path => this.assertSessionLoadAllowed(path), openSource)
  }

  sessionBackend(path: string): BackendRecord | undefined {
    return this.backendPool.get(this.backendKeysBySessionPath.get(path) ?? path)
  }

  async withSessionCommandRead<T>(read: () => Promise<T>): Promise<T> {
    const pending = read()
    ;(this.sessionCommandReads ??= new Set()).add(pending)
    try {
      return await pending
    } finally {
      this.sessionCommandReads.delete(pending)
    }
  }

  captureSessionInfoScope(backend: BackendRecord): BackendSessionInfoScope {
    return { client: backend.client, cwd: backend.cwd, capability: backend.capability, capabilityEpoch: backend.capability?.epoch }
  }

  // subagent sessions
  pushSubagentSessions(): void { return subagentSessions.pushSubagentSessions(this) }
  getSubagentSessions(ownerId: number): SubagentSessionList { return subagentSessions.getSubagentSessions(this, ownerId) }
  getSubagentSession(...args: BridgeArgs<typeof subagentSessions.getSubagentSession>) { return subagentSessions.getSubagentSession(this, ...args) }
  disposeSubagentSessions(): void { return subagentSessions.disposeSubagentSessions(this) }
  markSubagentBackendGone(backend: BackendRecord, exitConfirmed: boolean): void { return subagentSessions.markSubagentBackendGone(this, backend, exitConfirmed) }
  retireRuntimeSources(...args: BridgeArgs<typeof subagentSessions.retireRuntimeSources>) { return subagentSessions.retireRuntimeSources(this, ...args) }
  observeSubagentProcessExit(backend: BackendRecord): void { return subagentSessions.observeSubagentProcessExit(this, backend) }

  // receipts
  configureToolReceiptArchive(archive: ToolReceiptArchive): void { return receipts.configureToolReceiptArchive(this, archive) }
  prepareToolReceipt(backend: BackendRecord, toolCallId: string): boolean { return receipts.prepareToolReceipt(this, backend, toolCallId) }
  retireToolReceiptScope(backend: BackendRecord): void { return receipts.retireToolReceiptScope(this, backend) }
  consumePrivateWidget(backend: BackendRecord, event: unknown): boolean { return receipts.consumePrivateWidget(this, backend, event) }
  captureGeneratedImageBranch(...args: BridgeArgs<typeof receipts.captureGeneratedImageBranch>) { return receipts.captureGeneratedImageBranch(this, ...args) }
  captureNativeGeneratedImageClaim(...args: BridgeArgs<typeof receipts.captureNativeGeneratedImageClaim>) { return receipts.captureNativeGeneratedImageClaim(this, ...args) }

  // dispatch
  dispatchLifecycle(backend: BackendRecord): { generation: number; token?: symbol } { return dispatch.dispatchLifecycle(this, backend) }
  backendStillOwned(backend: BackendRecord): boolean { return dispatch.backendStillOwned(this, backend) }
  capturePendingScope(backend: BackendRecord): PendingBackendScope { return dispatch.capturePendingScope(this, backend) }
  pendingScopeOwned(scope: PendingBackendScope | undefined, backend: BackendRecord): boolean { return dispatch.pendingScopeOwned(this, scope, backend) }
  interruptOwnedTurn(...args: BridgeArgs<typeof dispatch.interruptOwnedTurn>) { return dispatch.interruptOwnedTurn(this, ...args) }
  reserveDispatch(backend: BackendRecord): { owns: () => boolean; ownsReservation: () => boolean } { return dispatch.reserveDispatch(this, backend) }
  recoverPromptFailure(...args: BridgeArgs<typeof dispatch.recoverPromptFailure>) { return dispatch.recoverPromptFailure(this, ...args) }
  assertDispatchLease(lease: { owns: () => boolean }): void { return dispatch.assertDispatchLease(lease) }
  dispatchPrompt(...args: BridgeArgs<typeof dispatch.dispatchPrompt>) { return dispatch.dispatchPrompt(this, ...args) }
  dispatchSteering(...args: BridgeArgs<typeof dispatch.dispatchSteering>) { return dispatch.dispatchSteering(this, ...args) }

  // worktrees
  movingWorktree(cwd: string): boolean { return worktrees.movingWorktree(this, cwd) }
  assertWorktreeWritersIdle(target: string, reserved: Set<BackendRecord>): void { return worktrees.assertWorktreeWritersIdle(this, target, reserved) }
  stopWorktreeWriters(...args: BridgeArgs<typeof worktrees.stopWorktreeWriters>) { return worktrees.stopWorktreeWriters(this, ...args) }
  withProjectRename(...args: BridgeArgs<typeof worktrees.withProjectRename>) { return worktrees.withProjectRename(this, ...args) }
  deleteProjectSession(...args: BridgeArgs<typeof worktrees.deleteProjectSession>) { return worktrees.deleteProjectSession(this, ...args) }
  finishSessionRemoval(source: string, cwd: string, deleted: boolean) { return worktrees.finishSessionRemoval(this, source, cwd, deleted) }
  deleteBranch(...args: BridgeArgs<typeof worktrees.deleteBranch>) { return worktrees.deleteBranch(this, ...args) }
  listBranches(cwd: string): Promise<BranchInfo[]> { return worktrees.listBranches(cwd) }
  createBranch(cwd: string, branchName: string, nativeHooks?: NativeWorktreeHooks): Promise<BranchInfo> { return worktrees.createBranch(cwd, branchName, nativeHooks) }
  renameBranch(cwd: string, oldBranchName: string, newBranchName: string): Promise<BranchInfo> { return worktrees.renameBranch(cwd, oldBranchName, newBranchName) }

  // capabilities
  configureCapabilitySettings(store: CapabilitySettingsStore): void { return capabilities.configureCapabilitySettings(this, store) }
  notifyPluginResourcesChanged(_source?: 'creation'): void { return capabilities.notifyPluginResourcesChanged(this, _source) }
  readCapabilityCommands(...args: BridgeArgs<typeof capabilities.readCapabilityCommands>): ReturnType<typeof capabilities.readCapabilityCommands> { return capabilities.readCapabilityCommands(this, ...args) }
  getCapabilitySettings(...args: BridgeArgs<typeof capabilities.getCapabilitySettings>) { return capabilities.getCapabilitySettings(this, ...args) }
  updateCapabilitySettings(...args: BridgeArgs<typeof capabilities.updateCapabilitySettings>) { return capabilities.updateCapabilitySettings(this, ...args) }
  setCapabilityPreferenceError(backend: BackendRecord, error?: string): void { return capabilities.setCapabilityPreferenceError(this, backend, error) }
  retryKnownCapabilityApplication(backend: BackendRecord): void { return capabilities.retryKnownCapabilityApplication(this, backend) }
  capabilityHasPendingInteraction(backend: BackendRecord): boolean { return capabilities.capabilityHasPendingInteraction(this, backend) }
  scheduleCapabilityApplications(): void { return capabilities.scheduleCapabilityApplications(this) }
  startCapabilityApplication(backend: BackendRecord): Promise<void> | undefined { return capabilities.startCapabilityApplication(this, backend) }
  applyCapabilitySettings(...args: BridgeArgs<typeof capabilities.applyCapabilitySettings>) { return capabilities.applyCapabilitySettings(this, ...args) }

  // notifications
  getMcpStatus(...args: BridgeArgs<typeof notifications.getMcpStatus>) { return notifications.getMcpStatus(this, ...args) }
  pushMcpStatus(backend: BackendRecord): void { return notifications.pushMcpStatus(this, backend) }
  getRunningSessionPaths(): string[] { return notifications.getRunningSessionPaths(this) }
  getUnreadSessionPaths(): string[] { return notifications.getUnreadSessionPaths(this) }
  getRunTelemetry(...args: BridgeArgs<typeof notifications.getRunTelemetry>) { return notifications.getRunTelemetry(this, ...args) }
  nativeMetrics(backend: BackendRecord, sessionId: string) { return notifications.nativeMetrics(this, backend, sessionId) }
  activeNativeMetrics() { return notifications.activeNativeMetrics(this) }
  scheduleRunTelemetry(run?: RunOperation): void { return notifications.scheduleRunTelemetry(this, run) }
  pushRunningSessionPaths(): void { return notifications.pushRunningSessionPaths(this) }
  onSessionCompleted(listener: SessionCompletedListener): () => void { return notifications.onSessionCompleted(this, listener) }
  onToolPermissionRequested(listener: ToolPermissionRequestedListener): () => void { return notifications.onToolPermissionRequested(this, listener) }
  notificationSessionContext(backend: BackendRecord): NotificationSessionContext | undefined { return notifications.notificationSessionContext(this, backend) }
  invalidateNotificationName(...args: BridgeArgs<typeof notifications.invalidateNotificationName>) { return notifications.invalidateNotificationName(this, ...args) }
  notificationRun(backend: BackendRecord, sessionId?: string): RunOperation | undefined { return notifications.notificationRun(this, backend, sessionId) }
  sessionCompletionNotice(backend: BackendRecord): SessionCompletionNotice { return notifications.sessionCompletionNotice(this, backend) }
  captureNativeUnreadCompletion(backend: BackendRecord, turn?: SessionNotificationTurn) { return notifications.captureNativeUnreadCompletion(this, backend, turn) }
  assertNativeNotificationRequest(...args: BridgeArgs<typeof notifications.assertNativeNotificationRequest>) { return notifications.assertNativeNotificationRequest(this, ...args) }
  notifyToolPermissionRequested(request: ToolPermissionRequest): void { return notifications.notifyToolPermissionRequested(this, request) }
  onRunCompleted(listener: RunCompletedListener): () => void { return notifications.onRunCompleted(this, listener) }
  setStatus(patch: Partial<AgentStatus>): void { return notifications.setStatus(this, patch) }
  pushRunCheckpoint(): void { return notifications.pushRunCheckpoint(this) }
  pushUnreadSessions(): void { return notifications.pushUnreadSessions(this) }
  pushToolPermissionRequests(): void { return notifications.pushToolPermissionRequests(this) }
  pushExtensionUiRequests(): void { return notifications.pushExtensionUiRequests(this) }
  pushModelProviderAuthState(): void { return notifications.pushModelProviderAuthState(this) }
  getModelProviderAuthState(): ModelProviderAuthState | null { return notifications.getModelProviderAuthState(this) }

  // permissions
  loadToolPermissions(...args: BridgeArgs<typeof permissions.loadToolPermissions>) { return permissions.loadToolPermissions(this, ...args) }
  getPendingToolPermissionRequests(): ToolPermissionRequest[] { return permissions.getPendingToolPermissionRequests(this) }
  getPendingExtensionUiRequests(): ExtensionUiRequest[] { return permissions.getPendingExtensionUiRequests(this) }
  getToolPermissionPolicy(cwd: string): Promise<ProjectToolPermissionPolicy> { return permissions.getToolPermissionPolicy(this, cwd) }
  readNativeToolPermissionPolicy(cwd: string, assertCurrent: () => void) { return permissions.readNativeToolPermissionPolicy(this, cwd, assertCurrent) }
  setNativeToolPermissionPolicy(...args: BridgeArgs<typeof permissions.setNativeToolPermissionPolicy>) { return permissions.setNativeToolPermissionPolicy(this, ...args) }
  setToolPermissionPolicy(...args: BridgeArgs<typeof permissions.setToolPermissionPolicy>) { return permissions.setToolPermissionPolicy(this, ...args) }
  clearToolPermissionRequest(...args: BridgeArgs<typeof permissions.clearToolPermissionRequest>) { return permissions.clearToolPermissionRequest(this, ...args) }
  clearBackendToolPermissionRequests(backendKey: string): void { return permissions.clearBackendToolPermissionRequests(this, backendKey) }
  clearExtensionUiRequest(id: string): PendingExtensionUi | null { return permissions.clearExtensionUiRequest(this, id) }
  clearBackendExtensionUiRequests(backendKey: string): void { return permissions.clearBackendExtensionUiRequests(this, backendKey) }
  respondToExtensionUi(client: RpcClient, id: string, response: ExtensionUiResponse): void { return permissions.respondToExtensionUi(client, id, response) }
  authorizeRuntimeExecution(...args: BridgeArgs<typeof permissions.authorizeRuntimeExecution>) { return permissions.authorizeRuntimeExecution(this, ...args) }
  resolveToolPermission(...args: BridgeArgs<typeof permissions.resolveToolPermission>) { return permissions.resolveToolPermission(this, ...args) }
  resolveExtensionUiRequest(requestId: string, response: ExtensionUiResponse): Promise<void> { return permissions.resolveExtensionUiRequest(this, requestId, response) }
  handleToolPermissionExtensionRequest(backend: BackendRecord, event: unknown): boolean { return permissions.handleToolPermissionExtensionRequest(this, backend, event) }
  handleExtensionUiRequest(backend: BackendRecord, event: unknown): boolean { return permissions.handleExtensionUiRequest(this, backend, event) }

  // providers
  openModelProviderAuthUrl(value: string): Promise<void> { return providers.openModelProviderAuthUrl(this, value) }
  cancelModelProviderAuth(): void { return providers.cancelModelProviderAuth(this) }
  getModelProviders(): Promise<ModelProviderInfo[]> { return providers.getModelProviders(this) }
  setModelProviderEnabled(...args: BridgeArgs<typeof providers.setModelProviderEnabled>) { return providers.setModelProviderEnabled(this, ...args) }
  captureNativeProviderAuthPort(...args: BridgeArgs<typeof providers.captureNativeProviderAuthPort>) { return providers.captureNativeProviderAuthPort(this, ...args) }
  beginProviderMutation(): void { return providers.beginProviderMutation(this) }
  reloadBackendsAfterProviderMutation(providerId: string): Promise<ModelOption[]> { return providers.reloadBackendsAfterProviderMutation(this, providerId) }
  loginModelProvider(...args: BridgeArgs<typeof providers.loginModelProvider>) { return providers.loginModelProvider(this, ...args) }
  logoutModelProvider(...args: BridgeArgs<typeof providers.logoutModelProvider>) { return providers.logoutModelProvider(this, ...args) }
  addModelProvider(input: AddModelProviderInput): Promise<ModelOption[]> { return providers.addModelProvider(this, input) }

  // runs
  resetRunCheckpoint(backend: BackendRecord): void { return runs.resetRunCheckpoint(this, backend) }
  getRunCheckpoint(): Promise<RunCheckpointStatus | null> { return runs.getRunCheckpoint(this) }
  createRun(...args: BridgeArgs<typeof runs.createRun>) { return runs.createRun(this, ...args) }
  prepareQueuedRunForDispatch(backend: BackendRecord, runId: string): void { return runs.prepareQueuedRunForDispatch(this, backend, runId) }
  updateRunSession(backend: BackendRecord, sessionPath: string, sessionId?: string): void { return runs.updateRunSession(this, backend, sessionPath, sessionId) }
  trackBackendEvent(backend: BackendRecord, event: unknown, type: string | undefined): void { return runs.trackBackendEvent(this, backend, event, type) }
  interruptQueuedDispatch(run: RunOperation): RunOperation { return runs.interruptQueuedDispatch(this, run) }
  getRunRecoveryCandidates(...args: BridgeArgs<typeof runs.getRunRecoveryCandidates>) { return runs.getRunRecoveryCandidates(this, ...args) }
  discardRunRecovery(runId: string): Promise<RunOperation> { return runs.discardRunRecovery(this, runId) }
  resumeRun(runId: string): Promise<RunOperation> { return runs.resumeRun(this, runId) }
  restoreRecoveredCheckpoint(runId: string): Promise<RunCheckpointStatus> { return runs.restoreRecoveredCheckpoint(this, runId) }

  // project trust
  getProjectTrust(cwd: string): ProjectTrustInfo { return projectTrust.getProjectTrust(this, cwd) }
  setProjectTrust(cwd: string, decision: boolean | null): Promise<ProjectTrustInfo> { return projectTrust.setProjectTrust(this, cwd, decision) }

  // backend start
  start(cwd: string): Promise<void> { return backendStart.start(this, cwd) }
  backendArgs(cwd: string, sessionPath?: string): Promise<string[]> { return backendStart.backendArgs(this, cwd, sessionPath) }
  setActiveBackendStatus(): void { return backendStart.setActiveBackendStatus(this) }
  createBackend(...args: BridgeArgs<typeof backendStart.createBackend>) { return backendStart.createBackend(this, ...args) }
  startBackend(...args: BridgeArgs<typeof backendStart.startBackend>) { return backendStart.startBackend(this, ...args) }
  waitForActiveBackend(): Promise<BackendRecord | null> { return backendStart.waitForActiveBackend(this) }
  ensureActiveBackend(...args: BridgeArgs<typeof backendStart.ensureActiveBackend>) { return backendStart.ensureActiveBackend(this, ...args) }
  syncBackendSession(backend: BackendRecord): Promise<void> { return backendStart.syncBackendSession(this, backend) }
  bindBackendSession(...args: BridgeArgs<typeof backendStart.bindBackendSession>) { return backendStart.bindBackendSession(this, ...args) }

  // session transfer
  migrateSessionToProject(...args: BridgeArgs<typeof sessionTransfer.migrateSessionToProject>) { return sessionTransfer.migrateSessionToProject(this, ...args) }
  retainSessionFileResources(resources: object): void { return sessionTransfer.retainSessionFileResources(this, resources) }
  deleteSession(...args: BridgeArgs<typeof sessionTransfer.deleteSession>) { return sessionTransfer.deleteSession(this, ...args) }

  // follow ups
  backendQueue(backend: BackendRecord): BackendQueue { return followUps.backendQueue(this, backend) }
  pushQueueSnapshot(backend: BackendRecord): void { return followUps.pushQueueSnapshot(this, backend) }
  completeCompanionRuns(...args: BridgeArgs<typeof followUps.completeCompanionRuns>) { return followUps.completeCompanionRuns(this, ...args) }
  dispatchNextLocalFollowUp(backend: BackendRecord): void { return followUps.dispatchNextLocalFollowUp(this, backend) }
  promoteLocalFollowUp(...args: BridgeArgs<typeof followUps.promoteLocalFollowUp>) { return followUps.promoteLocalFollowUp(this, ...args) }
  queuedMessageTarget(...args: BridgeArgs<typeof followUps.queuedMessageTarget>) { return followUps.queuedMessageTarget(this, ...args) }
  queuedMessageImage(...args: BridgeArgs<typeof followUps.queuedMessageImage>) { return followUps.queuedMessageImage(this, ...args) }
  editQueuedMessage(...args: BridgeArgs<typeof followUps.editQueuedMessage>) { return followUps.editQueuedMessage(this, ...args) }
  moveQueuedMessage(...args: BridgeArgs<typeof followUps.moveQueuedMessage>) { return followUps.moveQueuedMessage(this, ...args) }
  removeQueuedMessage(...args: BridgeArgs<typeof followUps.removeQueuedMessage>) { return followUps.removeQueuedMessage(this, ...args) }
  sendQueuedMessage(...args: BridgeArgs<typeof followUps.sendQueuedMessage>) { return followUps.sendQueuedMessage(this, ...args) }
  restoreQueuedRuns(backend: BackendRecord): void { return followUps.restoreQueuedRuns(this, backend) }

  // backend events
  canPublishNativeScopedEvent(...args: BridgeArgs<typeof backendEvents.canPublishNativeScopedEvent>) { return backendEvents.canPublishNativeScopedEvent(this, ...args) }
  publishNativeModelMetadataHint(...args: BridgeArgs<typeof backendEvents.publishNativeModelMetadataHint>) { return backendEvents.publishNativeModelMetadataHint(this, ...args) }
  attachBackendEvents(backend: BackendRecord): void { return backendEvents.attachBackendEvents(this, backend) }
  attachBackendPipe(...args: BridgeArgs<typeof backendEvents.attachBackendPipe>) { return backendEvents.attachBackendPipe(this, ...args) }

  // backend stop
  stop(): Promise<void> { return backendStop.stop(this) }
  processStopClient(backend: BackendRecord): RpcClient { return backendStop.processStopClient(this, backend) }
  retainStoppingBackend(backend: BackendRecord): void { return backendStop.retainStoppingBackend(this, backend) }
  releaseStoppedBackend(backend: BackendRecord): void { return backendStop.releaseStoppedBackend(this, backend) }
  pendingWriterOperations(backend: BackendRecord): Promise<unknown>[] { return backendStop.pendingWriterOperations(this, backend) }
  stopBackendWriter(...args: BridgeArgs<typeof backendStop.stopBackendWriter>) { return backendStop.stopBackendWriter(this, ...args) }
  stopHistoryWriter(...args: BridgeArgs<typeof backendStop.stopHistoryWriter>) { return backendStop.stopHistoryWriter(this, ...args) }
  stopBackends(): Promise<void> { return backendStop.stopBackends(this) }
  interruptBackendRuns(backend: BackendRecord, message: string): Promise<void> { return backendStop.interruptBackendRuns(this, backend, message) }
  stopBackend(key: string): Promise<void> { return backendStop.stopBackend(this, key) }

  // send
  send(...args: BridgeArgs<typeof send.send>) { return send.send(this, ...args) }
  queue(...args: BridgeArgs<typeof send.queue>) { return send.queue(this, ...args) }
  startVerificationRepair(...args: BridgeArgs<typeof send.startVerificationRepair>) { return send.startVerificationRepair(this, ...args) }
  applyDesiredMode(...args: BridgeArgs<typeof send.applyDesiredMode>) { return send.applyDesiredMode(this, ...args) }
  releaseSettledBackend(...args: BridgeArgs<typeof send.releaseSettledBackend>) { return send.releaseSettledBackend(this, ...args) }
  abort(): Promise<void> { return send.abort(this) }
  abortNativeConversation(...args: BridgeArgs<typeof send.abortNativeConversation>) { return send.abortNativeConversation(this, ...args) }

  // sessions
  newSession(): Promise<void> { return sessions.newSession(this) }
  openSessionManager(sessionPath: string): SessionManager { return sessions.openSessionManager(this, sessionPath) }
  openCurrentSessionManager(...args: BridgeArgs<typeof sessions.openCurrentSessionManager>) { return sessions.openCurrentSessionManager(this, ...args) }
  activateLogicalSession(...args: BridgeArgs<typeof sessions.activateLogicalSession>) { return sessions.activateLogicalSession(this, ...args) }
  switchSession(sessionPath: string): Promise<{ cancelled: boolean }> { return sessions.switchSession(this, sessionPath) }
  selectListedSession(...args: BridgeArgs<typeof sessions.selectListedSession>) { return sessions.selectListedSession(this, ...args) }
  forgetRemovedSessionSource(path: string): void { return sessions.forgetRemovedSessionSource(this, path) }
  getSessionHistorySnapshot(...args: BridgeArgs<typeof sessions.getSessionHistorySnapshot>) { return sessions.getSessionHistorySnapshot(this, ...args) }
  resolveListedSession(sessionPath: string, assertCurrent?: () => void): Promise<string> { return sessions.resolveListedSession(this, sessionPath, assertCurrent) }
  resolveListedSessionSource(sessionPath: string, assertCurrent?: () => void) { return sessions.resolveListedSessionSource(this, sessionPath, assertCurrent) }
  renameSession(...args: BridgeArgs<typeof sessions.renameSession>) { return sessions.renameSession(this, ...args) }
  discovery() { return sessions.discovery(this) }
  listSidebarMetadata(cwd: string): Promise<SessionMeta[]> { return sessions.listSidebarMetadata(this, cwd) }
  streamSidebarMetadata(cwd: string): AsyncIterable<SessionMeta> { return sessions.streamSidebarMetadata(this, cwd) }
  loadSessionList(directory: string): Promise<SessionMeta[]> { return sessions.loadSessionList(this, directory) }
  listSessions(cwd?: string): Promise<SessionMeta[]> { return sessions.listSessions(this, cwd) }

  // branch publication
  captureForkUsage(sourcePath: string, childPath: string): Promise<string | undefined> { return branchPublication.captureForkUsage(this, sourcePath, childPath) }
  rememberTranscriptModel(sessionPath: string): Promise<void> { return branchPublication.rememberTranscriptModel(this, sessionPath) }
  forkAt(entryId: string): Promise<{ text: string; cancelled: boolean; warning?: string }> { return branchPublication.forkAt(this, entryId) }
  copySession(...args: BridgeArgs<typeof branchPublication.copySession>) { return branchPublication.copySession(this, ...args) }
  getSessionForkMessages(sessionPath: string): Promise<ForkMessageOption[]> { return branchPublication.getSessionForkMessages(this, sessionPath) }
  forkSession(...args: BridgeArgs<typeof branchPublication.forkSession>) { return branchPublication.forkSession(this, ...args) }

  // session intent
  captureNativeSessionIntent(...args: BridgeArgs<typeof sessionIntent.captureNativeSessionIntent>) { return sessionIntent.captureNativeSessionIntent(this, ...args) }
  captureNativeRewindIntent(...args: BridgeArgs<typeof sessionIntent.captureNativeRewindIntent>) { return sessionIntent.captureNativeRewindIntent(this, ...args) }

  // rewind
  revertMessage(...args: BridgeArgs<typeof rewind.revertMessage>) { return rewind.revertMessage(this, ...args) }

  // history
  getActiveEntries(...args: BridgeArgs<typeof history.getActiveEntries>) { return history.getActiveEntries(this, ...args) }
  getEntries(): Promise<{ entries: WireEntry[]; leafId: string | null } | null> { return history.getEntries(this) }
  getHistoryIndex(sessionPath?: string): Promise<SessionHistoryIndex | null> { return history.getHistoryIndex(this, sessionPath) }
  getSessionTaskHistory(sessionPath: string): Promise<SessionTaskRun[]> { return history.getSessionTaskHistory(this, sessionPath) }
  getEntriesPage(...args: BridgeArgs<typeof history.getEntriesPage>) { return history.getEntriesPage(this, ...args) }
  getTree(): Promise<PushedTree | null> { return history.getTree(this) }
  getCommands(): Promise<SlashCommandInfo[]> { return history.getCommands(this) }

  // modes
  setYoloMode(enabled: boolean, nativeGuard?: { assertCurrent(): void }): Promise<void> { return modes.setYoloMode(this, enabled, nativeGuard) }
  clearSubagentPermissions(backend: BackendRecord): void { return modes.clearSubagentPermissions(this, backend) }
  effectiveSubagents(backend?: BackendRecord | null): boolean { return modes.effectiveSubagents(this, backend) }
  setSubagentsMode(...args: BridgeArgs<typeof modes.setSubagentsMode>) { return modes.setSubagentsMode(this, ...args) }
  setMode(...args: BridgeArgs<typeof modes.setMode>) { return modes.setMode(this, ...args) }
  captureNativeModeControl(...args: BridgeArgs<typeof modes.captureNativeModeControl>) { return modes.captureNativeModeControl(this, ...args) }

  // models
  readNativeExistingSubagentModels(): { provider: string; id: string }[] | null { return models.readNativeExistingSubagentModels(this) }
  captureNativeModelControl(...args: BridgeArgs<typeof models.captureNativeModelControl>) { return models.captureNativeModelControl(this, ...args) }
  readBackendModels(backend: BackendRecord): Promise<ModelOption[]> { return models.readBackendModels(backend) }
  getModels(): Promise<ModelOption[]> { return models.getModels(this) }
  getSubagentModels(ownerId: number): Promise<ModelOption[]> { return models.getSubagentModels(this, ownerId) }
  setModel(provider: string, modelId: string): Promise<void> { return models.setModel(this, provider, modelId) }
  getSkills(): Promise<SkillInfo[]> { return models.getSkills(this) }
  getCapabilities(): Promise<AgentCapabilities> { return models.getCapabilities(this) }
  getThinkingLevels(): Promise<string[]> { return models.getThinkingLevels(this) }
  setThinkingLevel(level: string, native?: CapturedClient): Promise<void> { return models.setThinkingLevel(this, level, native) }

  // tasks
  cachedNativeTaskScope(...args: BridgeArgs<typeof tasks.cachedNativeTaskScope>) { return tasks.cachedNativeTaskScope(this, ...args) }
  editNativeTask(...args: BridgeArgs<typeof tasks.editNativeTask>) { return tasks.editNativeTask(this, ...args) }
  readNativeTaskSnapshot(...args: BridgeArgs<typeof tasks.readNativeTaskSnapshot>) { return tasks.readNativeTaskSnapshot(this, ...args) }

  // commands
  importDesktopSession(cwd: string, input: string, check: () => void): Promise<string> { return commands.importDesktopSession(this, cwd, input, check) }
  captureNativeCommandLease(...args: BridgeArgs<typeof commands.captureNativeCommandLease>) { return commands.captureNativeCommandLease(this, ...args) }
  prepareNativeCommandLease(...args: BridgeArgs<typeof commands.prepareNativeCommandLease>) { return commands.prepareNativeCommandLease(this, ...args) }
  getSessionCommandInfo(...args: BridgeArgs<typeof commands.getSessionCommandInfo>) { return commands.getSessionCommandInfo(this, ...args) }
  copyLastAssistantText(...args: BridgeArgs<typeof commands.copyLastAssistantText>) { return commands.copyLastAssistantText(this, ...args) }
  getPiChangelog(ownerId: number): Promise<PiChangelog> { return commands.getPiChangelog(this, ownerId) }
  exportSessionForCommand(...args: BridgeArgs<typeof commands.exportSessionForCommand>) { return commands.exportSessionForCommand(this, ...args) }

  // preferences
  captureNativeSessionPreferences(...args: BridgeArgs<typeof preferences.captureNativeSessionPreferences>) { return preferences.captureNativeSessionPreferences(this, ...args) }
  setAutoCompaction(enabled: boolean, captured?: CapturedClient): Promise<void> { return preferences.setAutoCompaction(this, enabled, captured) }
  setAutoRetry(enabled: boolean, captured?: CapturedClient): Promise<void> { return preferences.setAutoRetry(this, enabled, captured) }
  setSteeringMode(mode: 'all' | 'one-at-a-time', captured?: CapturedClient): Promise<void> { return preferences.setSteeringMode(this, mode, captured) }
  setFollowUpMode(mode: 'all' | 'one-at-a-time', captured?: CapturedClient): Promise<void> { return preferences.setFollowUpMode(this, mode, captured) }
  compactNow(...args: BridgeArgs<typeof preferences.compactNow>) { return preferences.compactNow(this, ...args) }

  // conversation
  prepareNativeNewConversation(...args: BridgeArgs<typeof conversation.prepareNativeNewConversation>) { return conversation.prepareNativeNewConversation(this, ...args) }
  captureNativeConversationSend(...args: BridgeArgs<typeof conversation.captureNativeConversationSend>) { return conversation.captureNativeConversationSend(this, ...args) }
  dispatchNativePrepared(...args: BridgeArgs<typeof conversation.dispatchNativePrepared>) { return conversation.dispatchNativePrepared(this, ...args) }
  requireNativeActiveBackend(...args: BridgeArgs<typeof conversation.requireNativeActiveBackend>) { return conversation.requireNativeActiveBackend(this, ...args) }
  prepareNativeConversation(...args: BridgeArgs<typeof conversation.prepareNativeConversation>) { return conversation.prepareNativeConversation(this, ...args) }
  nativeBackendRunning(backend: BackendRecord): boolean { return conversation.nativeBackendRunning(this, backend) }
  nativeBackendAvailable(backend: BackendRecord): boolean { return conversation.nativeBackendAvailable(this, backend) }
  existingNativeBackend(...args: BridgeArgs<typeof conversation.existingNativeBackend>) { return conversation.existingNativeBackend(this, ...args) }
  nativePendingTarget(...args: BridgeArgs<typeof conversation.nativePendingTarget>) { return conversation.nativePendingTarget(this, ...args) }

  // session info
  readNativeRuntimeDiagnostics(target: NativeConversationTarget): NativeRuntimeDiagnostics { return sessionInfo.readNativeRuntimeDiagnostics(this, target) }
  getNativeConversationState(...args: BridgeArgs<typeof sessionInfo.getNativeConversationState>) { return sessionInfo.getNativeConversationState(this, ...args) }
  getSessionInfo(): Promise<SessionInfo | null> { return sessionInfo.getSessionInfo(this) }
  readPersistedSessionInfo(sessionPath: string): Promise<SessionInfo> { return sessionInfo.readPersistedSessionInfo(this, sessionPath) }
  captureLiveMessageRuntime(...args: BridgeArgs<typeof sessionInfo.captureLiveMessageRuntime>) { return sessionInfo.captureLiveMessageRuntime(this, ...args) }
  captureLiveMessageIdentityScope(...args: BridgeArgs<typeof sessionInfo.captureLiveMessageIdentityScope>) { return sessionInfo.captureLiveMessageIdentityScope(this, ...args) }
  sessionInfoScopeOwned(backend: BackendRecord, scope: BackendSessionInfoScope): boolean { return sessionInfo.sessionInfoScopeOwned(this, backend, scope) }
  toSessionInfo(backend: BackendRecord): Promise<SessionInfo | null> { return sessionInfo.toSessionInfo(this, backend) }
  readNativeModeFact(...args: BridgeArgs<typeof sessionInfo.readNativeModeFact>) { return sessionInfo.readNativeModeFact(this, ...args) }
  querySessionInfo(backend: BackendRecord): Promise<SessionInfo | null> { return sessionInfo.querySessionInfo(this, backend) }
  pushSessionInfo(): Promise<void> { return sessionInfo.pushSessionInfo(this) }
  refreshSidebarSessions(...args: BridgeArgs<typeof sessionInfo.refreshSidebarSessions>) { return sessionInfo.refreshSidebarSessions(this, ...args) }
  refresh(): Promise<void> { return sessionInfo.refresh(this) }
}
