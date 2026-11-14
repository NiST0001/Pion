import { contextBridge, ipcRenderer } from 'electron'
import { IPC, IPC_EVENTS } from '../shared/ipc'
import type { SubagentSessionList, SubagentSessionSnapshot } from '../shared/subagent-sessions'
import type { BranchDeleteResult } from '../shared/branches'
import type { GitCommitTreePage } from '../shared/git-commit-tree'
import type { McpStatusSnapshot, McpStatusTarget } from '../shared/mcp'
import type { PiChangelog, SessionCommandInfo } from '../shared/slash-command-protocol'
import type { UsageOverview, UsageOverviewQuery } from '../shared/usage-overview'
import type {
  AgentCapabilities,
  AgentMode,
  AgentStatus,
  ExtensionUiRequest,
  ExtensionUiResponse,
  GitCommitResult,
  GitConflictContent,
  GitDiffScope,
  GitFileDiff,
  GitSelectionRequest,
  GitSnapshotUpdate,
  GitWorkspaceSnapshot,
  ImageContent,
  BranchInfo,
  ModelProviderAuthState,
  ModelProviderAuthType,
  ModelProviderInfo,
  PionApi,
  PluginCatalogItem,
  PluginInstallResult,
  PluginUninstallResult,
  ProjectMeta,
  ProjectToolPermissionPolicy,
  ProjectTrustInfo,
  RunCheckpointStatus,
  RunOperation,
  RunRecoveryCandidate,
  RunTelemetryQuery,
  RunTelemetryUpdate,
  SessionEntriesPage,
  StartVerificationOptions,
  SessionHistoryIndex,
  SessionInfo,
  SessionMeta,
  SessionTaskRun,
  SkillInfo,
  SlashCommandInfo,
  ToolPermissionRequest,
  ToolPermissionResolution,
  ToolPermissionRules,
  TreeNodeLite,
  VerificationLogUpdate,
  VerificationPlan,
  VerificationPolicy,
  VerificationRun,
  VerificationSnapshotUpdate,
  WireEventInput
} from '../shared/types'
import type { WorkflowSnapshot, WorkflowUpdate } from '../shared/workflows'

function subscribe<T>(channel: string, listener: (payload: T) => void): () => void {
  const wrapped = (_event: Electron.IpcRendererEvent, payload: T): void => listener(payload)
  ipcRenderer.on(channel, wrapped)
  return () => ipcRenderer.off(channel, wrapped)
}

const api: PionApi = {
  getSessionOrganization: () => ipcRenderer.invoke(IPC.SessionOrganizationGet),
  updateSessionOrganization: (change) => ipcRenderer.invoke(IPC.SessionOrganizationUpdate, change),
  getUsageOverview: (query?: UsageOverviewQuery) => (query === undefined
    ? ipcRenderer.invoke(IPC.UsageOverview)
    : ipcRenderer.invoke(IPC.UsageOverview, query)) as Promise<UsageOverview>,
  getUsageBackgroundCollection: () => ipcRenderer.invoke(IPC.GetUsageBackgroundCollection) as Promise<boolean>,
  setUsageBackgroundCollection: (enabled: boolean) => ipcRenderer.invoke(IPC.SetUsageBackgroundCollection, enabled) as Promise<boolean>,
  computerUse: {
    getState: () => ipcRenderer.invoke(IPC.ComputerUseGetState),
    start: (consent) => ipcRenderer.invoke(IPC.ComputerUseStart, consent),
    capture: (request) => ipcRenderer.invoke(IPC.ComputerUseCapture, request),
    act: (request) => ipcRenderer.invoke(IPC.ComputerUseAct, request),
    stop: () => ipcRenderer.invoke(IPC.ComputerUseStop),
    onState: (listener) => subscribe<import('../shared/computer-use').ComputerUseStatus>(IPC_EVENTS.ComputerUseState, listener)
  },
  openTerminal: (cwd, cols, rows) => ipcRenderer.invoke(IPC.TerminalOpen, cwd, cols, rows),
  writeTerminal: (id, data) => ipcRenderer.invoke(IPC.TerminalWrite, id, data),
  resizeTerminal: (id, cols, rows) => ipcRenderer.invoke(IPC.TerminalResize, id, cols, rows),
  closeTerminal: (id) => ipcRenderer.invoke(IPC.TerminalClose, id),
  onTerminalData: (listener) => subscribe<import('../shared/terminal').TerminalUpdate>(IPC_EVENTS.TerminalData, listener),
  // agent lifecycle
  startAgent: (cwd) => ipcRenderer.invoke(IPC.AgentStart, cwd),
  stopAgent: () => ipcRenderer.invoke(IPC.AgentStop),
  send: (message, images) => ipcRenderer.invoke(IPC.AgentSend, message, images),
  queue: (message, images) => ipcRenderer.invoke(IPC.AgentQueue, message, images),
  sendQueuedMessage: (request) => ipcRenderer.invoke(IPC.AgentSendQueued, request),
  removeQueuedMessage: (request) => ipcRenderer.invoke(IPC.AgentRemoveQueued, request),
  editQueuedMessage: (request) => ipcRenderer.invoke(IPC.AgentEditQueued, request),
  migrateSessionToProject: (cwd) => ipcRenderer.invoke(IPC.AgentMigrateProject, cwd),
  abort: () => ipcRenderer.invoke(IPC.AgentAbort),
  getRunCheckpoint: () =>
    ipcRenderer.invoke(IPC.AgentRunCheckpoint) as Promise<RunCheckpointStatus | null>,
  rollbackRunCheckpoint: () =>
    ipcRenderer.invoke(IPC.AgentRollbackCheckpoint) as Promise<RunCheckpointStatus>,
  getRunTelemetry: (query?: RunTelemetryQuery) =>
    ipcRenderer.invoke(IPC.AgentRunTelemetry, query) as Promise<RunOperation[]>,
  getRunRecoveryCandidates: (query?: RunTelemetryQuery) =>
    ipcRenderer.invoke(IPC.AgentRunRecovery, query) as Promise<RunRecoveryCandidate[]>,
  resumeRun: (runId) => ipcRenderer.invoke(IPC.AgentResumeRun, runId) as Promise<RunOperation>,
  discardRunRecovery: (runId) =>
    ipcRenderer.invoke(IPC.AgentDiscardRunRecovery, runId) as Promise<RunOperation>,
  restoreRecoveredCheckpoint: (runId) =>
    ipcRenderer.invoke(IPC.AgentRestoreRecoveredCheckpoint, runId) as Promise<RunCheckpointStatus>,

  // verification
  discoverVerification: (cwd, force) =>
    ipcRenderer.invoke(IPC.VerificationDiscover, cwd, force) as Promise<VerificationPlan>,
  listVerificationRuns: (cwd, sessionPath) =>
    ipcRenderer.invoke(IPC.VerificationRuns, cwd, sessionPath) as Promise<VerificationRun[]>,
  startVerification: (cwd, options?: StartVerificationOptions) =>
    ipcRenderer.invoke(IPC.VerificationStart, cwd, options) as Promise<VerificationRun>,
  rerunVerification: (runId) =>
    ipcRenderer.invoke(IPC.VerificationRerun, runId) as Promise<VerificationRun>,
  cancelVerification: (runId) =>
    ipcRenderer.invoke(IPC.VerificationCancel, runId) as Promise<VerificationRun>,
  getVerificationPolicy: (cwd) =>
    ipcRenderer.invoke(IPC.VerificationPolicyGet, cwd) as Promise<VerificationPolicy>,
  setVerificationPolicy: (cwd, updates) =>
    ipcRenderer.invoke(IPC.VerificationPolicySet, cwd, updates) as Promise<VerificationPolicy>,

  // bounded multi-agent workflows
  listWorkflows: (cwd) =>
    ipcRenderer.invoke(IPC.WorkflowList, cwd) as Promise<WorkflowSnapshot[]>,
  createWorkflow: (request) =>
    ipcRenderer.invoke(IPC.WorkflowCreate, request) as Promise<WorkflowSnapshot>,
  startWorkflow: (id) => ipcRenderer.invoke(IPC.WorkflowStart, id) as Promise<WorkflowSnapshot>,
  approveWorkflowPlan: (id) =>
    ipcRenderer.invoke(IPC.WorkflowApprovePlan, id) as Promise<WorkflowSnapshot>,
  repairWorkflow: (id) => ipcRenderer.invoke(IPC.WorkflowRepair, id) as Promise<WorkflowSnapshot>,
  waiveWorkflowTests: (id) =>
    ipcRenderer.invoke(IPC.WorkflowWaiveTests, id) as Promise<WorkflowSnapshot>,
  resumeWorkflow: (id) => ipcRenderer.invoke(IPC.WorkflowResume, id) as Promise<WorkflowSnapshot>,
  cancelWorkflow: (id) => ipcRenderer.invoke(IPC.WorkflowCancel, id) as Promise<WorkflowSnapshot>,
  mergeWorkflow: (id) => ipcRenderer.invoke(IPC.WorkflowMerge, id) as Promise<WorkflowSnapshot>,
  cleanupWorkflow: (id) => ipcRenderer.invoke(IPC.WorkflowCleanup, id) as Promise<WorkflowSnapshot>,

  // session management
  getState: () => ipcRenderer.invoke(IPC.AgentState),
  getSessionCommandInfo: (target) => ipcRenderer.invoke(IPC.AgentSessionCommandInfo, target) as Promise<SessionCommandInfo>,
  copyLastAssistantText: (target) => ipcRenderer.invoke(IPC.AgentCopyLastAssistantText, target) as Promise<boolean>,
  getPiChangelog: () => ipcRenderer.invoke(IPC.AgentPiChangelog) as Promise<PiChangelog>,
  exportSessionForCommand: (target, outputPath) => ipcRenderer.invoke(IPC.AgentExportForCommand, target, outputPath) as Promise<string>,
  newSession: () => ipcRenderer.invoke(IPC.AgentNewSession),
  forkAt: (entryId) => ipcRenderer.invoke(IPC.AgentFork, entryId),
  revertMessage: (request) => ipcRenderer.invoke(IPC.AgentRevertMessage, request),
  switchSession: (sessionPath) => ipcRenderer.invoke(IPC.AgentSwitchSession, sessionPath),
  deleteSession: (sessionPath) => ipcRenderer.invoke(IPC.AgentDeleteSession, sessionPath),
  copySession: (sessionPath) => ipcRenderer.invoke(IPC.AgentCopySession, sessionPath),
  getSessionForkMessages: (sessionPath) =>
    ipcRenderer.invoke(IPC.AgentSessionForkMessages, sessionPath),
  forkSession: (sessionPath, entryId) =>
    ipcRenderer.invoke(IPC.AgentForkSession, sessionPath, entryId),
  getEntries: () => ipcRenderer.invoke(IPC.AgentEntries),
  getHistoryIndex: (sessionPath) =>
    ipcRenderer.invoke(IPC.AgentHistoryIndex, sessionPath) as Promise<SessionHistoryIndex | null>,
  getSessionTaskHistory: (sessionPath) =>
    ipcRenderer.invoke(IPC.AgentTaskHistory, sessionPath) as Promise<SessionTaskRun[]>,
  getRunningSessionPaths: () =>
    ipcRenderer.invoke(IPC.AgentRunningSessions) as Promise<string[]>,
  getUnreadSessionPaths: () =>
    ipcRenderer.invoke(IPC.AgentUnreadSessions) as Promise<string[]>,
  getEntriesPage: (before, limit, sessionPath) =>
    ipcRenderer.invoke(IPC.AgentEntriesPage, before, limit, sessionPath) as Promise<SessionEntriesPage | null>,
  getTree: () => ipcRenderer.invoke(IPC.AgentTree),

  // commands, modes, model & thinking
  getCommands: () => ipcRenderer.invoke(IPC.AgentCommands) as Promise<SlashCommandInfo[]>,
  getPluginCatalog: () => ipcRenderer.invoke(IPC.PluginsCatalog) as Promise<PluginCatalogItem[]>,
  getInstalledPlugins: () => ipcRenderer.invoke(IPC.PluginsInstalled) as Promise<string[]>,
  installPlugin: (source) => ipcRenderer.invoke(IPC.PluginsInstall, source) as Promise<PluginInstallResult>,
  uninstallPlugin: (source) =>
    ipcRenderer.invoke(IPC.PluginsUninstall, source) as Promise<PluginUninstallResult>,
  setMode: (mode: AgentMode) => ipcRenderer.invoke(IPC.AgentSetMode, mode),
  setYoloMode: (enabled: boolean) => ipcRenderer.invoke(IPC.AgentSetYolo, enabled),
  setSubagentsMode: (enabled: boolean, sessionId: string) => ipcRenderer.invoke(IPC.AgentSetSubagents, enabled, sessionId),
  getTheme: () => ipcRenderer.invoke(IPC.GetTheme),
  setTheme: (theme) => ipcRenderer.invoke(IPC.SetTheme, theme),
  getQuestionSettings: () => ipcRenderer.invoke(IPC.GetQuestionSettings),
  setQuestionSettings: (settings) => ipcRenderer.invoke(IPC.SetQuestionSettings, settings),
  getCapabilitySettings: (cwd) => ipcRenderer.invoke(IPC.GetCapabilitySettings, cwd),
  updateCapabilitySettings: (request) => ipcRenderer.invoke(IPC.UpdateCapabilitySettings, request),
  getSubagentSettings: () => ipcRenderer.invoke(IPC.GetSubagentSettings),
  setSubagentSettings: (settings) => ipcRenderer.invoke(IPC.SetSubagentSettings, settings),
  getAvailableModels: () => ipcRenderer.invoke(IPC.AgentModels),
  getSubagentModels: () => ipcRenderer.invoke(IPC.AgentSubagentModels),
  setModelProviderEnabled: (providerId, enabled) => ipcRenderer.invoke(IPC.AgentSetModelProviderEnabled, providerId, enabled) as Promise<ModelProviderInfo[]>,
  listModelProviders: () =>
    ipcRenderer.invoke(IPC.AgentModelProviders) as Promise<ModelProviderInfo[]>,
  loginModelProvider: (providerId, authType: ModelProviderAuthType) =>
    ipcRenderer.invoke(IPC.AgentLoginModelProvider, providerId, authType) as Promise<ModelProviderInfo[]>,
  logoutModelProvider: (providerId) =>
    ipcRenderer.invoke(IPC.AgentLogoutModelProvider, providerId) as Promise<ModelProviderInfo[]>,
  getModelProviderAuthState: () =>
    ipcRenderer.invoke(IPC.AgentModelProviderAuthState) as Promise<ModelProviderAuthState | null>,
  cancelModelProviderAuth: () => ipcRenderer.invoke(IPC.AgentCancelModelProviderAuth),
  openModelProviderAuthUrl: (url) => ipcRenderer.invoke(IPC.AgentOpenModelProviderAuthUrl, url),
  addModelProvider: (input) => ipcRenderer.invoke(IPC.AgentAddModelProvider, input),
  getSkills: () => ipcRenderer.invoke(IPC.AgentSkills) as Promise<SkillInfo[]>,
  getCapabilities: () => ipcRenderer.invoke(IPC.AgentCapabilities) as Promise<AgentCapabilities>,
  listSubagentSessions: () => ipcRenderer.invoke(IPC.AgentSubagentSessions) as Promise<SubagentSessionList>,
  getSubagentSession: (id, backendId) => ipcRenderer.invoke(IPC.AgentSubagentSession, id, backendId) as Promise<SubagentSessionSnapshot | null>,
  onSubagentSessions: (listener) => subscribe<SubagentSessionList>(IPC_EVENTS.SubagentSessions, listener),
  getMcpStatus: (target: McpStatusTarget) => ipcRenderer.invoke(IPC.AgentMcpStatus, target) as Promise<McpStatusSnapshot>,
  setModel: (provider, modelId) => ipcRenderer.invoke(IPC.AgentSetModel, provider, modelId),
  getThinkingLevels: () => ipcRenderer.invoke(IPC.AgentThinkingLevels),
  setThinkingLevel: (level) => ipcRenderer.invoke(IPC.AgentSetThinking, level),

  // agent settings
  setAutoCompaction: (enabled) => ipcRenderer.invoke(IPC.AgentSetAutoCompaction, enabled),
  setAutoRetry: (enabled) => ipcRenderer.invoke(IPC.AgentSetAutoRetry, enabled),
  compactNow: (customInstructions) => ipcRenderer.invoke(IPC.AgentCompact, customInstructions),
  renameSession: (name, sessionPath) => ipcRenderer.invoke(IPC.AgentRenameSession, name, sessionPath),
  setSteeringMode: (mode) => ipcRenderer.invoke(IPC.AgentSetSteeringMode, mode),
  setFollowUpMode: (mode) => ipcRenderer.invoke(IPC.AgentSetFollowUpMode, mode),

  // app settings
  getCompletionNotificationsEnabled: () => ipcRenderer.invoke(IPC.GetCompletionNotifications) as Promise<boolean>,
  setCompletionNotificationsEnabled: (enabled) => ipcRenderer.invoke(IPC.SetCompletionNotifications, enabled),
  getToolPermissionPolicy: (cwd) =>
    ipcRenderer.invoke(IPC.ToolPermissionPolicyGet, cwd) as Promise<ProjectToolPermissionPolicy>,
  setToolPermissionPolicy: (cwd, updates: Partial<ToolPermissionRules> | null) =>
    ipcRenderer.invoke(IPC.ToolPermissionPolicySet, cwd, updates) as Promise<ProjectToolPermissionPolicy>,
  getPendingToolPermissionRequests: () =>
    ipcRenderer.invoke(IPC.ToolPermissionPending) as Promise<ToolPermissionRequest[]>,
  resolveToolPermission: (requestId, resolution: ToolPermissionResolution) =>
    ipcRenderer.invoke(IPC.ToolPermissionResolve, requestId, resolution) as Promise<ProjectToolPermissionPolicy | null>,
  getPendingExtensionUiRequests: () =>
    ipcRenderer.invoke(IPC.ExtensionUiPending) as Promise<ExtensionUiRequest[]>,
  resolveExtensionUiRequest: (requestId, response: ExtensionUiResponse) =>
    ipcRenderer.invoke(IPC.ExtensionUiResolve, requestId, response) as Promise<void>,

  // window
  minimizeWindow: () => ipcRenderer.send(IPC.WindowControl, 'minimize'),
  toggleMaximizeWindow: () => ipcRenderer.send(IPC.WindowControl, 'toggle-maximize'),
  closeWindow: () => ipcRenderer.send(IPC.WindowControl, 'close'),
  getWindowEffects: () => ipcRenderer.invoke(IPC.GetWindowEffects),
  setWindowEffects: (enabled) => ipcRenderer.invoke(IPC.SetWindowEffects, enabled),
  onWindowEffects: (listener) => subscribe<import('../shared/window-effects').WindowEffectsState>(IPC_EVENTS.WindowEffects, listener),
  openExternalLink: (url) => ipcRenderer.invoke(IPC.OpenExternalLink, url),
  getWindowState: () => ipcRenderer.invoke(IPC.WindowState),

  // projects
  listProjects: () => ipcRenderer.invoke(IPC.ProjectsList),
  getProjectTrust: (cwd) =>
    ipcRenderer.invoke(IPC.ProjectTrustGet, cwd) as Promise<ProjectTrustInfo>,
  setProjectTrust: (cwd, decision) =>
    ipcRenderer.invoke(IPC.ProjectTrustSet, cwd, decision) as Promise<ProjectTrustInfo>,
  listBranches: (cwd) => ipcRenderer.invoke(IPC.BranchesList, cwd) as Promise<BranchInfo[]>,
  deleteBranch: (request) => ipcRenderer.invoke(IPC.BranchDelete, request) as Promise<BranchDeleteResult>,
  createBranch: (cwd, name) => ipcRenderer.invoke(IPC.BranchCreate, cwd, name) as Promise<BranchInfo>,
  renameBranch: (cwd, oldName, newName) =>
    ipcRenderer.invoke(IPC.BranchRename, cwd, oldName, newName) as Promise<BranchInfo>,
  getGitStatus: (cwd) => ipcRenderer.invoke(IPC.GitStatus, cwd) as Promise<GitWorkspaceSnapshot>,
  getGitCommitTree: (cwd, cursor) => ipcRenderer.invoke(IPC.GitCommitTree, cwd, cursor) as Promise<GitCommitTreePage>,
  getGitDiff: (cwd, path, scope: GitDiffScope) =>
    ipcRenderer.invoke(IPC.GitDiff, cwd, path, scope) as Promise<GitFileDiff>,
  stageGitPaths: (cwd, snapshotId, paths) =>
    ipcRenderer.invoke(IPC.GitStagePaths, cwd, snapshotId, paths) as Promise<GitWorkspaceSnapshot>,
  unstageGitPaths: (cwd, snapshotId, paths) =>
    ipcRenderer.invoke(IPC.GitUnstagePaths, cwd, snapshotId, paths) as Promise<GitWorkspaceSnapshot>,
  discardGitPaths: (cwd, snapshotId, paths) =>
    ipcRenderer.invoke(IPC.GitDiscardPaths, cwd, snapshotId, paths) as Promise<GitWorkspaceSnapshot>,
  applyGitSelection: (request: GitSelectionRequest) =>
    ipcRenderer.invoke(IPC.GitApplySelection, request) as Promise<GitWorkspaceSnapshot>,
  commitGit: (cwd, snapshotId, message) =>
    ipcRenderer.invoke(IPC.GitCommit, cwd, snapshotId, message) as Promise<GitCommitResult>,
  readGitConflict: (cwd, path) =>
    ipcRenderer.invoke(IPC.GitConflictRead, cwd, path) as Promise<GitConflictContent>,
  resolveGitConflict: (cwd, snapshotId, path, strategy, content) =>
    ipcRenderer.invoke(IPC.GitConflictResolve, cwd, snapshotId, path, strategy, content) as Promise<GitWorkspaceSnapshot>,
  continueGitOperation: (cwd, snapshotId) =>
    ipcRenderer.invoke(IPC.GitOperationContinue, cwd, snapshotId) as Promise<GitWorkspaceSnapshot>,
  abortGitOperation: (cwd, snapshotId) =>
    ipcRenderer.invoke(IPC.GitOperationAbort, cwd, snapshotId) as Promise<GitWorkspaceSnapshot>,
  addProject: (cwd) => ipcRenderer.invoke(IPC.ProjectsAdd, cwd),
  removeProject: (cwd) => ipcRenderer.invoke(IPC.ProjectsRemove, cwd),
  listSessions: (cwd) => ipcRenderer.invoke(IPC.AgentSessions, cwd),

  // misc
  getStderr: () => ipcRenderer.invoke(IPC.AgentStderr),
  readClipboardImage: () => ipcRenderer.invoke(IPC.ClipboardImage) as Promise<ImageContent | null>,
  pickWorkspace: () => ipcRenderer.invoke(IPC.PickWorkspace),
  defaultWorkspace: () => ipcRenderer.invoke(IPC.DefaultWorkspace),

  // events
  onEvent: (listener) => subscribe<WireEventInput>(IPC_EVENTS.AgentEvent, listener),
  onStatus: (listener) => subscribe<AgentStatus>(IPC_EVENTS.AgentStatus, listener),
  onMcpStatus: (listener) => subscribe<McpStatusSnapshot>(IPC_EVENTS.AgentMcpStatus, listener),
  onRunCheckpoint: (listener) =>
    subscribe<RunCheckpointStatus | null>(IPC_EVENTS.AgentRunCheckpoint, listener),
  onRunTelemetry: (listener) =>
    subscribe<RunTelemetryUpdate>(IPC_EVENTS.AgentRunTelemetry, listener),
  onVerificationRuns: (listener) =>
    subscribe<VerificationSnapshotUpdate>(IPC_EVENTS.VerificationRuns, listener),
  onVerificationLog: (listener) =>
    subscribe<VerificationLogUpdate>(IPC_EVENTS.VerificationLog, listener),
  onWorkflowUpdate: (listener) =>
    subscribe<WorkflowUpdate>(IPC_EVENTS.WorkflowUpdated, listener),
  onGitSnapshot: (listener) =>
    subscribe<GitSnapshotUpdate>(IPC_EVENTS.GitSnapshot, listener),
  onState: (listener) => subscribe<SessionInfo | null>(IPC_EVENTS.AgentState, listener),
  onSessions: (listener) => subscribe<SessionMeta[]>(IPC_EVENTS.AgentSessions, listener),
  onRunningSessionPaths: (listener) =>
    subscribe<string[]>(IPC_EVENTS.AgentRunningSessions, listener),
  onUnreadSessions: (listener) =>
    subscribe<string[]>(IPC_EVENTS.AgentUnreadSessions, listener),
  onTree: (listener) =>
    subscribe<{ tree: TreeNodeLite[]; leafId: string | null } | null>(IPC_EVENTS.AgentTree, listener),
  onProjects: (listener) => subscribe<ProjectMeta[]>(IPC_EVENTS.Projects, listener),
  onToolPermissionRequests: (listener) =>
    subscribe<ToolPermissionRequest[]>(IPC_EVENTS.ToolPermissionRequests, listener),
  onExtensionUiRequests: (listener) =>
    subscribe<ExtensionUiRequest[]>(IPC_EVENTS.ExtensionUiRequests, listener),
  onModelProviderAuthState: (listener) =>
    subscribe<ModelProviderAuthState | null>(IPC_EVENTS.ModelProviderAuthState, listener),
  onWindowState: (listener) => subscribe<boolean>(IPC_EVENTS.WindowState, listener)
}

contextBridge.exposeInMainWorld('pion', api)
