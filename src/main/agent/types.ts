import type { RpcClient } from '@earendil-works/pi-coding-agent'
import type {
  AgentMode,
  ExtensionUiRequest,
  ImageContent,
  ExtensionUiResponse,
  RunCheckpointStatus,
  SessionInfo,
  ToolPermissionRequest,
  TreeNodeLite
} from '../../shared/types'
import type { GitRunCheckpoint } from '../checkpoints'
import type { RunOperation } from '../../shared/operations'
import type { LiveSessionProjection } from './live-session-state'
import type { McpStatusSnapshot } from '../../shared/mcp'
import type { ComputerUseAgentSource } from '../../shared/computer-use-agent'
import type { BackendCapabilityState } from './capability-state'
import type { NotificationSessionContext, SessionCompletionNotice } from '../system-notifications'

export interface PushedTree {
  tree: TreeNodeLite[]
  leafId: string | null
}

export type BackendPhase = 'starting' | 'running' | 'error'

export interface PendingBackendScope {
  backend: BackendRecord
  client: RpcClient
  runId?: string
  token?: symbol
  generation: number
}

export interface PendingToolPermission {
  /** Private main-owned approval; clear/cancel must resolve false. */
  resolveApproval?: (allowed: boolean) => void
  request: ToolPermissionRequest
  backendKey: string
  extensionRequestId: string
  timeout: ReturnType<typeof setTimeout>
  scope?: PendingBackendScope
}

export interface PendingExtensionUi {
  request: ExtensionUiRequest
  backendKey: string
  extensionRequestId: string
  timeout?: ReturnType<typeof setTimeout>
  scope?: PendingBackendScope
}

export interface PendingProviderAuthUi {
  request: ExtensionUiRequest
  operationId: string
  resolve(response: ExtensionUiResponse): void
  timeout: ReturnType<typeof setTimeout>
  removeAbortListener(): void
}

export interface ProviderAuthOperation {
  id: string
  controller: AbortController
}

export interface QueuedBackendMessage {
  runId: string
  text: string
  images: ImageContent[]
}

export interface BackendMcpStatusCache {
  /** A replaced transport must not expose its predecessor's cached rows. */
  client: RpcClient
  runtimeId?: string
  runtimeRevision?: number
  /** Bounded SDK owner replacement fence, independent of the main revision. */
  retiredRuntimeIds: string[]
  /** Private monotonic receipt time; wall-clock changes cannot renew cache TTL. */
  observedAt: number
  expired?: boolean
  snapshot: McpStatusSnapshot
}

export interface BackendSessionInfoScope {
  client: RpcClient
  cwd: string
  capability?: BackendCapabilityState
  capabilityEpoch?: object
}
export interface BackendSessionInfoQuery extends BackendSessionInfoScope {
  promise: Promise<SessionInfo | null>
}
export interface BackendSessionInfoSnapshot extends BackendSessionInfoScope {
  /** Display-only fence: a name read begun before a rename stays unknown to notifications. */
  notificationNameEpoch?: object
  revision: number
  sessionPath?: string
  info: SessionInfo
}

export interface BackendRecord {
  /** Desired/application receipts, never chat history or a persistent preset mode. */
  capability?: BackendCapabilityState
  /** Main-owned epoch in which the cached native capability source was verified. */
  capabilityNoticeEpoch?: object
  /** Bounded current-root-turn projection, isolated to this backend instance. */
  liveState?: LiveSessionProjection
  /** Private display routing nonce; not authentication against same-process extensions. */
  subagentViewNonce?: string
  questionUiNonce?: string
  computerUseAgentNonce?: string
  computerUseRuntimeId?: string
  computerUseRetiredRuntimeIds?: string[]
  /** Private observations only; never part of the chat/live projection or billing. */
  mcpStatus?: BackendMcpStatusCache
  key: string
  cwd: string
  sessionPath?: string
  /** Set only after the persisted session appears in its project's sidebar list. */
  sidebarPublishedSessionPath?: string
  client: RpcClient
  phase: BackendPhase
  busy: boolean
  compacting: boolean
  /** Reserved until the old writer has exited and the conversation branch is persisted. */
  historyMutation?: boolean
  /** Actual slash-command export only; unlike historyMutation, events stay active. */
  sessionExportPending?: boolean
  /** Never reuse/evict a writer whose actual process exit could not be confirmed. */
  historyStopFailed?: boolean
  /** One real writer-stop barrier shared with overlapping application shutdown. */
  historyStop?: { client: RpcClient; promise: Promise<void> }
  /** Captured at start invocation; retained if SDK cleanup loses the live child handle. */
  startupProcess?: unknown
  modePrimed?: AgentMode
  subagentsEnabled?: boolean
  subagentsModePending?: boolean
  completionState?: 'completed' | 'aborted' | 'failed' | 'interrupted'
  /** Sticky within a real turn: later model success cannot erase failed tools/interactions. */
  turnInterrupted?: boolean
  /** Only an owned SDK settle permits automatic local dispatch, after actual receipts close. */
  queueAutoReady?: boolean
  /** A low-level agent_end asked Pi to continue via retry/compaction. */
  awaitingRetry?: boolean
  checkpoint?: GitRunCheckpoint
  checkpointStatus?: RunCheckpointStatus
  checkpointRunId?: string
  checkpointRefreshPromise?: Promise<RunCheckpointStatus | null>
  /** Serializes lazy checkpoint creation gated by the first write-capable tool. */
  checkpointCreatePromise?: Promise<void>
  /** Persisted queued runs are restored into localFollowUps only once. */
  queueRestored?: boolean
  /** Completion listeners (for example auto-verification) finish before local queue dispatch. */
  runCompletionPromise?: Promise<void>
  /** Distinguishes late usage from a replaced backend of the same session. */
  usageBackendId?: string
  /** Backend-private start proofs; bounded, never evicted/reused or sent through IPC. */
  nativeToolReceipts?: Map<string, {
    runId: string
    backendId: string
    parentId?: string
    rootId: string
    name: string
    state: 'running' | 'ended'
    usageConsumed: boolean
    /** Real factory event-adapter receipt, not inferred from name/payload. */
    computerUseSource?: ComputerUseAgentSource
  }>
  activeRunId?: string
  pendingRunIds: string[]
  /** Pion-owned follow-ups remain removable until explicitly dispatched. */
  localFollowUps?: QueuedBackendMessage[]
  /** Display-only snapshots advance independently of SDK lifecycle events. */
  queueRevision?: number
  /** Enter/priority steering is delivered immediately and hidden from the queue card. */
  directSteering?: string[]
  /** Follow-ups promoted to steering are completed with the active run. */
  companionRunIds?: string[]
  /** Last raw queue snapshot emitted by the Pi subprocess. */
  rawQueue?: { steering: string[]; followUp: string[] }
  localQueueDispatchPromise?: Promise<void>
  /** Actual prompt RPC receipt slot, shared by direct/queued/recovery paths. */
  promptDispatch?: { promise: Promise<unknown>; runId: string; settledGeneration?: number }
  /** Actual steering RPC receipts must also close before automatic follow-ups. */
  steeringDispatchPromises?: Set<Promise<unknown>>
  /** Actual control RPC receipts (including abort), retained until fulfillment/rejection. */
  controlDispatchPromises?: Set<Promise<unknown>>
  /** Native model/thinking writers block runtime replacement and shutdown, independently of Send/FIFO. */
  modelControlPromises?: Set<Promise<unknown>>
  /** Last settled run identity, including failed and aborted runs, for late RPC ownership. */
  queueSettledRunId?: string
  /** Reject an old settled receipt after independent lifecycle work begins. */
  queueSettledGeneration?: number
  /** A local follow-up has been removed from the queue and is awaiting settle. */
  localQueueDispatching?: boolean
  startPromise: Promise<void>
}

export type SessionCompletedListener = (info: SessionCompletionNotice, assertSource: () => void) => void
export type ToolPermissionRequestedListener = (request: ToolPermissionRequest, context?: NotificationSessionContext) => void
export type RunCompletedListener = (run: RunOperation) => void | Promise<void>

