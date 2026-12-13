import { IPC_EVENTS } from '../ipc'

export const NATIVE_DISPLAY_INVALIDATED = 'pion:display-invalidated'

/** Fixed host event sources only; payload content never grants a recovery domain. */
export function nativeDisplayInvalidationDomains(channel: string): number {
  switch (channel) {
    case IPC_EVENTS.AgentEvent:
    case IPC_EVENTS.AgentStatus:
    case IPC_EVENTS.AgentRunTelemetry:
    case IPC_EVENTS.AgentState:
    case IPC_EVENTS.AgentSessions:
    case IPC_EVENTS.AgentRunningSessions:
    case IPC_EVENTS.AgentUnreadSessions:
    case IPC_EVENTS.AgentTree:
      return 1
    case IPC_EVENTS.ToolPermissionRequests: return 2
    case IPC_EVENTS.ExtensionUiRequests: return 4
    case IPC_EVENTS.ModelProviderAuthState: return 8
    default: return 0
  }
}
