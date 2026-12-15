/** Shared service event names used by the Node host and native pipe.
 * Keep the wire literals stable; request methods are defined in desktop-protocol/agent.ts.
 */
export const IPC_EVENTS = {
  SubagentSessions: 'pion:subagent-sessions',
  AgentEvent: 'pion:agent-event',
  AgentStatus: 'pion:agent-status',
  AgentMcpStatus: 'pion:agent-mcp-status',
  AgentRunCheckpoint: 'pion:agent-run-checkpoint',
  AgentRunTelemetry: 'pion:agent-run-telemetry',
  AgentState: 'pion:agent-state',
  VerificationRuns: 'pion:verification-runs',
  VerificationLog: 'pion:verification-log',
  GitSnapshot: 'pion:git-snapshot',
  CreationProjectChanged: 'pion:creation-project-changed',
  CreationRenderProgress: 'pion:creation-render-progress',
  AgentSessions: 'pion:agent-sessions',
  AgentRunningSessions: 'pion:agent-running-sessions',
  AgentUnreadSessions: 'pion:agent-unread-sessions',
  AgentTree: 'pion:agent-tree',
  ToolPermissionRequests: 'pion:tool-permission-requests',
  ExtensionUiRequests: 'pion:extension-ui-requests',
  ModelProviderAuthState: 'pion:model-provider-auth-state',
  TerminalData: 'pion:terminal-data'
} as const
