import { BridgeRuntime } from './agent-bridge/runtime'

export { projectAgentDisplay } from './agent-bridge/display-projection'

/** Explicit host API. Session writers, credentials and pending receipts stay inside the bridge. */
export type AgentBridge = Pick<BridgeRuntime,
  // subagent sessions
  | 'getSubagentSessions' | 'getSubagentSession' | 'disposeSubagentSessions'
  // receipts
  | 'configureToolReceiptArchive' | 'captureNativeGeneratedImageClaim'
  // worktrees
  | 'withNativeGitMutation' | 'withProjectWritersStopped' | 'withProjectRename' | 'deleteProjectSession'
  | 'deleteBranch' | 'listBranches' | 'createBranch' | 'renameBranch'
  // runtime
  | 'configureQuestionSettings' | 'configureNativeGeneratedImageObserver' | 'attachOwnedPolicyPipe'
  | 'configureUsageLedger' | 'assertWorktreeMutationAvailable' | 'assertNativeGitMutationReady'
  | 'withSessionOperation' | 'bind' | 'unbind' | 'getStatus' | 'retire' | 'shutdownServices'
  // capabilities
  | 'configureCapabilitySettings' | 'notifyPluginResourcesChanged' | 'getCapabilitySettings'
  | 'updateCapabilitySettings'
  // notifications
  | 'getMcpStatus' | 'getRunningSessionPaths' | 'getUnreadSessionPaths' | 'getRunTelemetry'
  | 'activeNativeMetrics' | 'onSessionCompleted' | 'onToolPermissionRequested'
  | 'assertNativeNotificationRequest' | 'onRunCompleted' | 'getModelProviderAuthState'
  // permissions
  | 'loadToolPermissions' | 'getToolPermissionExtensionPath' | 'getPendingToolPermissionRequests'
  | 'getPendingExtensionUiRequests' | 'getToolPermissionPolicy' | 'readNativeToolPermissionPolicy'
  | 'setNativeToolPermissionPolicy' | 'setToolPermissionPolicy' | 'resolveToolPermission'
  | 'resolveExtensionUiRequest'
  // providers
  | 'openModelProviderAuthUrl' | 'cancelModelProviderAuth' | 'getModelProviders'
  | 'setModelProviderEnabled' | 'captureNativeProviderAuthPort' | 'loginModelProvider'
  | 'logoutModelProvider' | 'addModelProvider'
  // runs
  | 'getRunCheckpoint' | 'rollbackRunCheckpoint' | 'getRunRecoveryCandidates' | 'discardRunRecovery'
  | 'resumeRun' | 'restoreRecoveredCheckpoint'
  // project trust
  | 'getProjectTrust' | 'setProjectTrust'
  // backend start
  | 'start'
  // session transfer
  | 'migrateSessionToProject' | 'retainSessionFileResources' | 'deleteSession'
  // follow ups
  | 'queuedMessageImage' | 'editQueuedMessage' | 'moveQueuedMessage' | 'removeQueuedMessage'
  | 'sendQueuedMessage'
  // backend stop
  | 'stop'
  // send
  | 'send' | 'queue' | 'startVerificationRepair' | 'abort' | 'abortNativeConversation' | 'getStderr'
  // sessions
  | 'newSession' | 'switchSession' | 'getSessionHistorySnapshot' | 'renameSession' | 'listSidebarMetadata'
  | 'streamSidebarMetadata' | 'listSessions'
  // branch publication
  | 'forkAt' | 'copySession' | 'getSessionForkMessages' | 'forkSession'
  // session intent
  | 'captureNativeSessionIntent' | 'captureNativeRewindIntent'
  // rewind
  | 'revertMessage'
  // history
  | 'getEntries' | 'getHistoryIndex' | 'getSessionTaskHistory' | 'getEntriesPage' | 'getTree'
  | 'getCommands'
  // modes
  | 'setYoloMode' | 'setSubagentsMode' | 'setMode' | 'captureNativeModeControl'
  // models
  | 'readNativeExistingSubagentModels' | 'captureNativeModelControl' | 'getModels' | 'getSubagentModels'
  | 'setModel' | 'getSkills' | 'getCapabilities' | 'getThinkingLevels' | 'setThinkingLevel'
  // tasks
  | 'cachedNativeTaskScope' | 'editNativeTask' | 'readNativeTaskSnapshot'
  // commands
  | 'importDesktopSession' | 'captureNativeCommandLease' | 'prepareNativeCommandLease'
  | 'getSessionCommandInfo' | 'copyLastAssistantText' | 'getPiChangelog' | 'exportSessionForCommand'
  // preferences
  | 'captureNativeSessionPreferences' | 'setAutoCompaction' | 'setAutoRetry' | 'setSteeringMode'
  | 'setFollowUpMode' | 'compactNow'
  // conversation
  | 'prepareNativeNewConversation' | 'captureNativeConversationSend' | 'dispatchNativePrepared'
  | 'prepareNativeConversation' | 'nativePendingTarget'
  // session info
  | 'readNativeRuntimeDiagnostics' | 'getNativeConversationState' | 'getSessionInfo'
>

export const AgentBridge: {
  new (...args: ConstructorParameters<typeof BridgeRuntime>): AgentBridge
  readonly prototype: AgentBridge
} = BridgeRuntime
