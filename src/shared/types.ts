/**
 * Oneiron IPC contract shared by main process, preload, and renderer.
 *
 * Deliberately free of pi SDK imports so the renderer bundle stays decoupled
 * from server-side types. The main process adapts pi's `JsonAgentSessionEvent`
 * wire format into the `WireEvent` subset defined here.
 */

/** Exact identity of one unsent Oneiron-local prompt, shared by queue mutations. */
export interface QueuedMessageEditRequest {
  runId: string
  cwd: string
  sessionFile?: string
  /** Optional paired native fence; legacy Electron callers retain run/cwd/path targeting. */
  backendId?: string
  queueRevision?: number
}

/** Only synchronous pre-mutation queue target/budget validation may throw this. */
export class QueuedMessageTargetError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'QueuedMessageTargetError'
  }
}

export interface QueuedMessageEditResult {
  runId: string
  text: string
  images: ImageContent[]
}

/** Fixed display codes only; raw admission diagnostics stay in the main process. */
export const QUEUE_ADMISSION_ERROR_MESSAGES = {
  'admission-failed': '发送准备失败，消息保持未发送；可手动发送或取回编辑。'
} as const
export interface QueuedMessageAdmissionError {
  runId: string
  code: keyof typeof QUEUE_ADMISSION_ERROR_MESSAGES
}

/** Keep one whitelisted error per unambiguous local run, never match message text. */
export function projectQueueAdmissionErrors(value: unknown, runIds: readonly (string | null)[]): QueuedMessageAdmissionError[] {
  if (!Array.isArray(value)) return []
  const ids = new Set<string>(), repeated = new Set<string>()
  for (const id of runIds) {
    if (typeof id !== 'string' || id.length === 0) continue
    if (ids.has(id)) repeated.add(id)
    ids.add(id)
  }
  const errors = new Map<string, QueuedMessageAdmissionError>()
  for (let index = 0; index < Math.min(value.length, runIds.length); index++) {
    const entry = value[index] as Partial<QueuedMessageAdmissionError> | null
    if (entry && typeof entry.runId === 'string' && ids.has(entry.runId) && !repeated.has(entry.runId)
      && entry.code === 'admission-failed') errors.set(entry.runId, { runId: entry.runId, code: entry.code })
  }
  return [...errors.values()]
}

export interface QueuedMessagesSnapshot {
  steering: string[]
  followUp: string[]
  nativeFollowUpCount: number
  /** Parallel to followUp; native or unsupported entries have null identity. */
  followUpRunIds?: (string | null)[]
  /** Parallel to followUp. Only identified, unsent local runs have preview slots. */
  followUpImageCounts?: number[]
  admissionErrors?: QueuedMessageAdmissionError[]
  /** Main-owned queue revision, independent of root SDK event revisions. */
  queueScope?: { backendId: string; revision: number; cwd: string; sessionPath?: string }
}

export type { SubagentSettings } from './subagents'
export type {
  DurableRunCheckpoint,
  GitCommitResult,
  GitConflictContent,
  GitDiffHunk,
  GitDiffLine,
  GitDiffLineKind,
  GitDiffScope,
  GitFileDiff,
  GitFileKind,
  GitFileStatus,
  GitOperation,
  GitSelectionRequest,
  GitSnapshotUpdate,
  GitWorkspaceSnapshot,
  RunCompactionMetric,
  RunOperation,
  RunOperationState,
  RunPromptImage,
  RunPromptPayload,
  RunRecoveryCandidate,
  RunTelemetryQuery,
  RunTelemetryUpdate,
  RunToolTiming,
  StartVerificationOptions,
  TokenUsage,
  VerificationCommand,
  VerificationKind,
  VerificationLogUpdate,
  VerificationPlan,
  VerificationPolicy,
  VerificationRun,
  VerificationRunState,
  VerificationSnapshotUpdate,
  VerificationStepResult
} from './operations'

// ---------------------------------------------------------------------------
// Agent lifecycle
// ---------------------------------------------------------------------------

/** ready means a workspace/session is selected but its backend is not running. */
export type AgentPhase = 'stopped' | 'ready' | 'starting' | 'running' | 'error'

export type AgentMode = 'build' | 'plan'

export interface AgentStatus {
  phase: AgentPhase
  /** Human-readable error when phase === 'error' */
  error?: string
  /** Working directory the agent subprocess runs in */
  cwd?: string
}

export type RunCheckpointState = 'ready' | 'rolled-back' | 'unavailable'

/** Snapshot created immediately before an idle session starts a new run. */
export interface RunCheckpointStatus {
  id: string
  cwd: string
  createdAt: number
  state: RunCheckpointState
  /** Whether non-ignored workspace content differs from the snapshot. */
  hasChanges: boolean
  changedFileCount: number
  error?: string
}

export interface LiveSessionState {
  backendId: string
  revision: number
  cwd: string
  sessionPath?: string
  /** Current root activity for the native status grip, independent of transcript replay. */
  activity?: { kind: 'thinking' | 'replying' | 'preparingTool' | 'briefing' | 'dispatching' | 'delegated' | 'collecting' }
    | { kind: 'tool'; name: string; count: number }
  events: WireEventInput[]
  truncated?: boolean
}

export interface SessionInfo {
  liveState?: LiveSessionState
  provider?: string
  model?: string
  modelId?: string
  thinkingLevel?: string
  isStreaming: boolean
  isCompacting?: boolean
  sessionFile?: string
  sessionId: string
  sessionName?: string
  autoCompactionEnabled?: boolean
  /** True when this session auto-approves every tool-permission prompt. */
  yolo?: boolean
  /** Per-runtime opt-in; reset when the session backend is recreated. */
  subagentsEnabled?: boolean
  steeringMode?: 'all' | 'one-at-a-time'
  followUpMode?: 'all' | 'one-at-a-time'
  messageCount: number
  pendingMessageCount?: number
  queuedMessages?: QueuedMessagesSnapshot
}

// ---------------------------------------------------------------------------
// Wire events (subset of pi's JsonAgentSessionEvent consumed by the UI)
// ---------------------------------------------------------------------------

export interface WireTextPart {
  type: 'text'
  text?: string
}

export interface WireToolCall {
  type: 'toolCall'
  id: string
  name: string
  arguments: Record<string, unknown>
}

/** Loosely-typed content part (text / thinking / toolCall / …). */
export type WireContentPart = Record<string, unknown> & { type: string }

export interface ImageContent {
  type: 'image'
  /** Base64-encoded image bytes without the data URL prefix. */
  data: string
  mimeType: string
}

export interface WireMessage {
  role: 'user' | 'assistant' | 'toolResult' | (string & {})
  content?: string | WireContentPart[]
  errorMessage?: string
  [key: string]: unknown
}

/** Normalize only an actual SDK message clock; never synthesize append time. */
export function messageTimestamp(message: WireMessage | undefined | null): number | undefined {
  const raw = message?.timestamp
  const timestamp = typeof raw === 'number' ? raw
    : typeof raw === 'string' && raw.trim() !== ''
      ? (/^\d+(?:\.\d+)?$/.test(raw) ? Number(raw) : Date.parse(raw)) : undefined
  return timestamp !== undefined && Number.isFinite(timestamp) && timestamp > 0
    ? timestamp : undefined
}

export interface WireAssistantMessageEvent {
  type: string
  delta?: string
  content?: string
  error?: WireMessage
}

export type WireEvent =
  | { type: 'agent_start' }
  | { type: 'agent_settled' }
  | { type: 'agent_end'; messages: WireMessage[]; willRetry: boolean }
  | { type: 'message_start'; message: WireMessage }
  | { type: 'message_end'; message: WireMessage }
  | { type: 'message_update'; usage: unknown; assistantMessageEvent: WireAssistantMessageEvent }
  | { type: 'tool_execution_start'; toolCallId: string; parentToolCallId?: string; toolName: string; args: unknown }
  | { type: 'tool_execution_update'; toolCallId: string; parentToolCallId?: string; toolName: string; partialResult: unknown }
  | { type: 'tool_execution_end'; toolCallId: string; parentToolCallId?: string; toolName: string; result: unknown; isError: boolean }
  | ({ type: 'queue_update' } & Omit<QueuedMessagesSnapshot, 'nativeFollowUpCount'> & { nativeFollowUpCount?: number })
  | { type: 'compaction_start'; reason: string }
  | { type: 'compaction_end'; reason: string; result: unknown; aborted: boolean; willRetry: boolean; errorMessage?: string }
  | { type: 'session_info_changed'; name?: string }
  | { type: 'thinking_level_changed'; level: string }
  | { type: 'entry_appended'; entry: WireEntry }

/** pi emits more event types than modelled here; unmodelled ones flow through
 *  this widened type and are ignored by the reducer's default branch. */
export type WireEventInput = (WireEvent | ({ type: string } & Record<string, unknown>)) & {
  _pionLive?: Omit<LiveSessionState, 'events' | 'truncated'>
}

// ---------------------------------------------------------------------------
// Session entries (wire format of pi's SessionEntry, used for replay)
// ---------------------------------------------------------------------------

export interface WireEntry {
  type: string
  id: string
  parentId: string | null
  timestamp: string
  /** Present when type === 'message' */
  message?: WireMessage
  /** Present when type === 'compaction' */
  summary?: string
  /** Compaction metadata retained for exact realtime/history reconciliation. */
  firstKeptEntryId?: string
  tokensBefore?: number
  /** Present when type === 'custom' */
  customType?: string
  data?: unknown
  [key: string]: unknown
}

/** A bounded history window. Older windows are requested only when needed. */
export interface SessionEntriesPage {
  /** Entries within physical branch offsets [start, end), oldest first.
   * The implicit latest window may omit a non-displayable metadata suffix;
   * end still covers that suffix, and entries remain bounded by the limit.
   */
  entries: WireEntry[]
  /** Tool results for calls in the page, including results outside its bounds. */
  toolResults: WireEntry[]
  /** Latest tasks on the selected branch, independent of the visible window.
   * Omitted by older callers; [] explicitly means no active tasks.
   */
  taskSnapshot?: SessionTask[]
  start: number
  end: number
  total: number
  leafId: string | null
  mode: AgentMode
}

export const TASK_STATUSES = ['pending', 'in_progress', 'completed', 'deleted', 'blocked', 'waiting', 'cancelled'] as const
export function isTaskStatus(status: unknown): status is typeof TASK_STATUSES[number] {
  return TASK_STATUSES.some(value => value === status)
}

/** One normalized native/legacy task persisted in a session transcript. */
export interface SessionTask {
  id: number | string
  title: string
  status: typeof TASK_STATUSES[number]
  blockedBy?: number[]
  reason?: string
  activeForm?: string
  description?: string
}

/** A task plan attributed to one user-message run. */
export interface SessionTaskRun {
  key: string
  entryId?: string
  ordinal: number
  prompt: string
  timestamp?: string
  tasks: SessionTask[]
}

/** Undo only conversation context; project files are never restored by this operation. */
export interface MessageRevertRequest {
  sessionPath: string
  sessionId: string
  entryId: string
  expectedLeafId: string | null
}

export interface MessageRevertResult {
  sessionPath: string
  sessionId: string
  entryId: string
  previousLeafId: string | null
  leafId: string
  text: string
  images: ImageContent[]
}

/** One user-message marker in the selected persisted branch. */
export interface HistoryLandmark {
  entryId: string
  /** Zero-based position in the selected branch's entries. */
  entryIndex: number
  ordinal: number
  snippet: string
  responseSnippet?: string
  /** SDK message clock, distinct from the entry append clock below.
   * Display-only identity bridge; never a substitute for entryId on mutations.
   */
  messageTimestamp?: number
  timestamp: string
}

export interface SessionHistoryIndex {
  sessionPath: string
  /** Latest persisted branch selection; older hosts may omit it. */
  leafId?: string | null
  totalEntries: number
  landmarks: HistoryLandmark[]
}

/** Flattened tree node for the branch view. */
export interface TreeNodeLite {
  id: string
  parentId: string | null
  kind: 'user' | 'assistant' | 'compaction' | 'other'
  snippet: string
  label?: string
  children: TreeNodeLite[]
}

// ---------------------------------------------------------------------------
// Tool results
// ---------------------------------------------------------------------------

/** Shape of AgentToolResult on the wire. */
export interface ToolResultPayload {
  content?: Array<{ type: string; text?: string; data?: string; mimeType?: string }>
  details?: ToolDetails
  [key: string]: unknown
}

export interface ToolDetails {
  /** edit tool: display-oriented diff + unified patch */
  diff?: string
  patch?: string
  firstChangedLine?: number
  /** bash tool */
  truncation?: unknown
  fullOutputPath?: string
  [key: string]: unknown
}

// ---------------------------------------------------------------------------
// Projects & sessions
// ---------------------------------------------------------------------------

export interface ProjectMeta {
  cwd: string
  name: string
  addedAt: number
  lastUsedAt: number
}

export type ProjectTrustDecision = 'trusted' | 'untrusted' | 'ask'
export type ProjectTrustSource = 'not-required' | 'saved' | 'inherited' | 'default'

/** Effective Pi project-resource trust for one working directory. */
export interface ProjectTrustInfo {
  cwd: string
  requiresTrust: boolean
  decision: ProjectTrustDecision
  source: ProjectTrustSource
  decisionPath?: string
  error?: string
}

export const TOOL_PERMISSION_CATEGORIES = ['read', 'write', 'shell', 'network', 'external'] as const
export type ToolPermissionCategory = typeof TOOL_PERMISSION_CATEGORIES[number]

export function isToolPermissionCategory(value: unknown): value is ToolPermissionCategory {
  return typeof value === 'string' && TOOL_PERMISSION_CATEGORIES.some(category => category === value)
}
export type ToolPermissionDecision = 'allow' | 'ask' | 'deny'
export type ToolPermissionRisk = 'outside-workspace' | 'sensitive-path' | 'destructive-command'
export type ToolPermissionResolution = 'allow-once' | 'allow-session' | 'allow-project' | 'deny'

export interface ToolPermissionRules {
  read: ToolPermissionDecision
  write: ToolPermissionDecision
  shell: ToolPermissionDecision
  network: ToolPermissionDecision
  external: ToolPermissionDecision
}

/** Effective project-scoped tool policy applied by Oneiron's global Pi extension. */
export interface ProjectToolPermissionPolicy {
  cwd: string
  source: 'default' | 'saved'
  rules: ToolPermissionRules
}

/** One Pi tool call waiting for an explicit user decision. */
export interface ToolPermissionRequest {
  id: string
  cwd: string
  sessionPath?: string
  toolName: string
  category: ToolPermissionCategory
  policyCategories: ToolPermissionCategory[]
  summary: string
  detail: string
  risks: ToolPermissionRisk[]
  subagent?: boolean
  canRemember: boolean
  createdAt: number
  timeoutAt: number | null
}

export type ExtensionUiMethod = 'select' | 'confirm' | 'input' | 'editor'

/** Interactive Pi extension UI request projected into a native Oneiron dialog. */
export interface ExtensionUiRequest {
  id: string
  cwd: string
  sessionPath?: string
  method: ExtensionUiMethod
  title: string
  options?: string[]
  message?: string
  placeholder?: string
  prefill?: string
  /** Provider auth prompts use the same native interaction channel above settings. */
  source?: 'extension' | 'provider-auth'
  scope?: 'workspace' | 'global'
  secret?: boolean
  /** Native AI question only; null deadline still supports explicit cancellation. */
  question?: boolean
  createdAt: number
  timeoutAt: number | null
}

export type ExtensionUiResponse =
  | { value: string }
  | { customAnswer: string }
  | { confirmed: boolean }
  | { cancelled: true }

export interface BranchInfo {
  /** Display name of the Git branch. */
  name: string
  /** Worktree directory used by this branch. */
  cwd: string
  /** Underlying Git branch name, when available. */
  gitBranch?: string
  /** Whether this is the project's primary worktree. */
  isMain: boolean
}

export interface SessionMeta {
  /** Project working directory that owns this session. */
  projectCwd?: string
  /** Absolute path of the .jsonl file */
  path: string
  id: string
  name?: string
  timestamp: string
  mtime: number
  /** First user message snippet */
  preview: string
  messageCount: number
  /** SDK reported usage across the whole persisted file, including branches;
   * not context occupancy or live/remote billing. Absent means unknown. */
  totalTokens?: number
  /** Main-owned sidebar discovery revision, shared with its later token totals;
   * not an SDK entry id, timestamp, or persisted session revision. */
  sidebarRevision?: number
  /** Renderer-only projection shown while Pi persists a new first message. */
  optimistic?: boolean
}

export interface ForkMessageOption {
  entryId: string
  text: string
}

export interface DeleteSessionResult {
  /** Whether the deleted session was active and a fresh session was created. */
  activeSessionChanged: boolean
  cancelled?: boolean
}

export interface ModelOption {
  provider: string
  id: string
  name?: string
  contextWindow?: number
  reasoning?: boolean
}

export type ModelProviderApi =
  | 'openai-completions'
  | 'openai-responses'
  | 'anthropic-messages'
  | 'google-generative-ai'

/** User-authored provider configuration persisted to Pi models.json/auth.json. */
export interface AddModelProviderInput {
  providerId: string
  baseUrl: string
  api: ModelProviderApi
  /** Literal key, $ENV reference, !command, or blank for a keyless local endpoint. */
  apiKey?: string
  modelIds: string[]
  contextWindow: number
  maxTokens: number
  reasoning: boolean
  imageInput: boolean
  authHeader: boolean
}

export type ModelProviderAuthType = 'api_key' | 'oauth'

/** One authentication method exposed by Pi's canonical provider registry. */
export interface ModelProviderAuthMethod {
  type: ModelProviderAuthType
  name: string
  loginLabel?: string
  interactive: boolean
  subscription?: boolean
}

/** Non-secret provider/auth metadata read from Pi's ModelRuntime. */
export interface ModelProviderInfo {
  /** Oneiron model-list visibility only; absent means visible. Not SDK/auth enablement. */
  enabled?: boolean
  id: string
  name: string
  modelCount: number
  configured: boolean
  configuredSource?: string
  configuredLabel?: string
  storedCredentialType?: ModelProviderAuthType
  authMethods: ModelProviderAuthMethod[]
}

export interface ModelProviderAuthLink {
  url: string
  label?: string
}

export type ModelProviderAuthPhase = 'starting' | 'waiting' | 'success' | 'error' | 'cancelled'

/** Live, non-secret projection of a Pi provider login flow. */
export interface ModelProviderAuthState {
  operationId: string
  providerId: string
  providerName: string
  authType: ModelProviderAuthType
  phase: ModelProviderAuthPhase
  message: string
  url?: string
  links?: ModelProviderAuthLink[]
  userCode?: string
  startedAt: number
}

export interface SkillInfo {
  name: string
  description?: string
  /** Owning package/source, e.g. npm:pi-subagents or auto. */
  source?: string
}

export interface ToolInfo {
  name: string
  label?: string
  description?: string
  /** Owning package/source; built-in tools use a renderer-provided label. */
  source?: string
}

export interface AgentCapabilities {
  skills: SkillInfo[]
  /** Extension/custom tools; built-in tools remain listed by the renderer. */
  tools: ToolInfo[]
}

export interface PluginCatalogItem {
  name: string
  description: string
  type: string
  source: string
  packageUrl: string
  npmUrl?: string
  downloads?: number
}

export interface PluginInstallResult {
  source: string
  output: string
}

export interface PluginUninstallResult {
  source: string
  output: string
}

export type SlashCommandSource = 'builtin' | 'pion' | 'extension' | 'prompt' | 'skill'

export interface SlashCommandInfo {
  /** Command name without the leading slash. */
  name: string
  description?: string
  source: SlashCommandSource
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Extract plain text from a wire message's content (string or parts array). */
export function messageText(message: WireMessage | undefined | null): string {
  if (!message) return ''
  const content = message.content
  if (typeof content === 'string') return content
  if (Array.isArray(content)) {
    return content
      .filter((part) => part.type === 'text' && typeof part.text === 'string')
      .map((part) => part.text as string)
      .join('')
  }
  return ''
}

/** Extract image parts from a user message for chat replay and rendering. */
export function messageImages(message: WireMessage | undefined | null): ImageContent[] {
  if (!message || !Array.isArray(message.content)) return []
  return message.content.flatMap((part) => {
    if (
      part.type !== 'image'
      || typeof part.data !== 'string'
      || typeof part.mimeType !== 'string'
    ) return []
    return [{ type: 'image' as const, data: part.data, mimeType: part.mimeType }]
  })
}

/** Extract thinking text from an assistant wire message. */
export function messageThinking(message: WireMessage | undefined | null): string {
  if (!message || !Array.isArray(message.content)) return ''
  return message.content
    .filter((part) => part.type === 'thinking')
    .map((part) => typeof part.thinking === 'string'
      ? part.thinking
      : typeof part.text === 'string' ? part.text : '')
    .join('')
}

/** Extract tool calls from an assistant wire message. */
export function messageToolCalls(message: WireMessage | undefined | null): WireToolCall[] {
  if (!message || !Array.isArray(message.content)) return []
  return contentToolCalls(message.content)
}

export function contentToolCalls(content: WireContentPart[]): WireToolCall[] {
  return content
    .filter((part) => part.type === 'toolCall')
    .map((part) => part as unknown as WireToolCall)
}
