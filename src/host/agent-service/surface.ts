import type { AgentBridge } from '../../main/agent/agent-bridge'
import { IPC_EVENTS } from '../../shared/ipc'
import type { AgentHostWindow } from '../agent-host'
import type { ConnectionOwner } from '../connection-owner'
import type { HostEventSink } from '../event-sink'
import type { NativeP4AuthController } from '../native/business/auth'
import type { NativeP4SessionSelectionReceipt } from '../native/business/session-source'
import { createLiveToolSummaries } from '../native/conversation/tool-summary'

export type AgentEventSink = (channel: string, value: unknown) => void

// Native views read run/checkpoint records from their existing Store owners;
// Run telemetry is projected by Bridge before it reaches the native surface.
const eventChannels = new Set<string>([IPC_EVENTS.AgentEvent, IPC_EVENTS.AgentStatus,
  IPC_EVENTS.AgentState, IPC_EVENTS.AgentSessions, IPC_EVENTS.AgentRunningSessions,
  IPC_EVENTS.AgentUnreadSessions, IPC_EVENTS.ToolPermissionRequests, IPC_EVENTS.ExtensionUiRequests,
  IPC_EVENTS.GitSnapshot, IPC_EVENTS.VerificationRuns, IPC_EVENTS.VerificationLog,
  IPC_EVENTS.ModelProviderAuthState])

interface SurfacePorts {
  readOnly: boolean
  owner: ConnectionOwner
  bridge: AgentBridge
  publish: AgentEventSink
  documentClosed(): boolean
  currentAuth(): NativeP4AuthController | undefined
  currentSelection(): NativeP4SessionSelectionReceipt | null
  conflictReadback(): boolean
}

/** The window, frame and event sinks share one private connection identity. */
export function createAgentSurface({
  readOnly, owner, bridge, publish, documentClosed, currentAuth, currentSelection, conflictReadback
}: SurfacePorts): {
  surface: AgentHostWindow
  events: HostEventSink
  toolSummaries: ReturnType<typeof createLiveToolSummaries>
  publishNativeAuth(): void
} {
  const toolSummaries = createLiveToolSummaries()
  const publishNativeAuth = () => {
    const auth = currentAuth()
    if (readOnly || !owner.isCurrent || !auth) return
    try { publish(IPC_EVENTS.ModelProviderAuthState, auth.read()) }
    catch { /* only current, complete source projections can enter G1 */ }
  }
  const frame = { get detached() { return !owner.isCurrent } }
  const surface: AgentHostWindow = {
    isDestroyed: () => !owner.isCurrent,
    webContents: { id: 1, mainFrame: frame, isDestroyed: () => !owner.isCurrent,
      send(channel: string, ...args: unknown[]) {
        // Native telemetry is a batched wakeup. Sample the current backend now.
        if (channel === IPC_EVENTS.AgentRunTelemetry && owner.isCurrent && !readOnly && !documentClosed()) {
          const sample = bridge.activeNativeMetrics()
          if (sample) publish(channel, sample)
          return
        }
        // Coalesce child activity on the native side. Read only the open child's text.
        if (channel === IPC_EVENTS.SubagentSessions) {
          if (owner.isCurrent && !readOnly && !documentClosed()) publish(channel, null)
          return
        }
        // Native auth exclusively publishes controller-whitelisted global state.
        // The legacy facade contains raw URLs and never crosses this G1 path.
        if (channel === IPC_EVENTS.ModelProviderAuthState) { publishNativeAuth(); return }
        if (channel === IPC_EVENTS.ExtensionUiRequests && Array.isArray(args[0])) {
          args[0] = args[0].filter(request => request?.source !== 'provider-auth')
        }
        if (owner.isCurrent && eventChannels.has(channel)) {
          if (!readOnly && !documentClosed() && channel === IPC_EVENTS.AgentEvent && args.length === 1) {
            toolSummaries.observe(args[0], currentSelection())
          }
          publish(channel, args.length === 1 ? args[0] : args)
        }
      } }
  }
  const events: HostEventSink = {
    isAlive: () => owner.isCurrent && !surface.isDestroyed() && !surface.webContents.isDestroyed()
      && surface.webContents.mainFrame === frame && !frame.detached,
    send: (channel, payload) => {
      if (channel === IPC_EVENTS.GitSnapshot && conflictReadback()) return
      if (events.isAlive() && eventChannels.has(channel)) publish(channel, payload)
    }
  }
  return { surface, events, toolSummaries, publishNativeAuth }
}
