import type { NativeSessionPreferencesLease } from '../../../host/native/business/preferences'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { RpcClient, SettingsManager } from '@earendil-works/pi-coding-agent'
import type { BridgeRuntime, CapturedClient } from './runtime'

type PreferencesPort = Pick<BridgeRuntime,
  | 'assertHistoryAvailable' | 'capabilityControl' | 'client' | 'dispatchNextLocalFollowUp'
  | 'existingNativeBackend' | 'getActiveBackend' | 'getProjectTrust' | 'nativeBackendRunning' | 'refresh'
  | 'sdkPaths' | 'setAutoCompaction' | 'setAutoRetry' | 'setFollowUpMode' | 'setSteeringMode' | 'win'
>

/** Read and write the existing SDK client selected by native, which can differ from the active key. */
export function captureNativeSessionPreferences(
  bridge: PreferencesPort,
  target: NativeConversationTarget,
  assertCurrent: () => void
): NativeSessionPreferencesLease | null {
  assertCurrent()
  const backend = bridge.existingNativeBackend(target, candidate => bridge.nativeBackendRunning(candidate) && !candidate.capability?.applyPromise)
  if (!backend?.liveState) return null
  const client = backend.client, live = backend.liveState, backendId = live.backendId
  const cwd = backend.cwd, path = backend.sessionPath, win = bridge.win, frame = win?.webContents.mainFrame
  const guard = () => {
    assertCurrent()
    if (bridge.win !== win || win?.isDestroyed?.() || win?.webContents.isDestroyed?.() || win?.webContents.mainFrame !== frame
      || frame?.detached || !bridge.nativeBackendRunning(backend) || backend.client !== client || backend.liveState !== live
      || backend.cwd !== cwd || backend.sessionPath !== path || backend.capability?.applyPromise) throw new Error('Session preferences retired')
  }
  let acknowledgedRetry: boolean | undefined
  return { backendId, assertCurrent: guard,
    read: async () => {
      guard()
      const state = await client.getState(); guard()
      if (state.sessionId !== target.sessionId || state.sessionFile !== path) throw new Error('Session preferences identity changed')
      // Retry is absent from Pi get_state. Read it through the SDK settings
      // authority, then retain a successful setter ACK within this captured lease.
      let autoRetry = acknowledgedRetry
      if (autoRetry === undefined) {
        const settings = SettingsManager.create(cwd, bridge.sdkPaths().agentDir,
          { projectTrusted: bridge.getProjectTrust(cwd).decision === 'trusted' })
        if (!settings.drainErrors().length) autoRetry = settings.getRetryEnabled()
      }
      guard()
      return { active: true, backendId, autoCompaction: state.autoCompactionEnabled,
        ...(autoRetry === undefined ? {} : { autoRetry }),
        steeringMode: state.steeringMode, followUpMode: state.followUpMode,
        sessionId: state.sessionId, sessionFile: state.sessionFile, sessionName: state.sessionName,
        messageCount: state.messageCount, ...(state.model ? { model: { provider: state.model.provider, id: state.model.id } } : {}) }
    },
    set: async patch => {
      guard()
      const captured = { client, assertCurrent: guard }
      if (patch.autoCompaction !== undefined) await bridge.setAutoCompaction(patch.autoCompaction, captured)
      else if (patch.autoRetry !== undefined) { await bridge.setAutoRetry(patch.autoRetry, captured); acknowledgedRetry = patch.autoRetry }
      else if (patch.steeringMode !== undefined) await bridge.setSteeringMode(patch.steeringMode, captured)
      else if (patch.followUpMode !== undefined) await bridge.setFollowUpMode(patch.followUpMode, captured)
      guard()
    }
  }
}

async function applySetting(
  bridge: PreferencesPort,
  captured: CapturedClient | undefined, write: (client: RpcClient) => Promise<unknown>, refresh = true
): Promise<void> {
  captured?.assertCurrent()
  const client = captured?.client ?? bridge.client
  if (!client) throw new Error('agent 未启动')
  await write(client)
  captured?.assertCurrent()
  if (!captured && refresh) await bridge.refresh()
}

export function setAutoCompaction(bridge: PreferencesPort, enabled: boolean, captured?: CapturedClient): Promise<void> {
  return applySetting(bridge, captured, client => client.setAutoCompaction(enabled))
}

export function setAutoRetry(bridge: PreferencesPort, enabled: boolean, captured?: CapturedClient): Promise<void> {
  return applySetting(bridge, captured, client => client.setAutoRetry(enabled), false)
}

export function setSteeringMode(bridge: PreferencesPort, mode: 'all' | 'one-at-a-time', captured?: CapturedClient): Promise<void> {
  return applySetting(bridge, captured, client => client.setSteeringMode(mode))
}

export function setFollowUpMode(bridge: PreferencesPort, mode: 'all' | 'one-at-a-time', captured?: CapturedClient): Promise<void> {
  return applySetting(bridge, captured, client => client.setFollowUpMode(mode))
}

export async function compactNow(
  bridge: PreferencesPort,
  customInstructions?: string,
  guard?: { assertCurrent(): void; assertIdle(ownControl?: boolean): void; ownsBackend(): boolean }
): Promise<void> {
  guard?.assertCurrent(); guard?.assertIdle()
  bridge.assertHistoryAvailable()
  const client = bridge.client
  if (!client) throw new Error('agent 未启动')
  const owner = bridge.getActiveBackend()!
  await bridge.capabilityControl(owner, () => client.compact(customInstructions?.trim() || undefined),
    undefined, guard ? () => {
      guard.assertCurrent(); guard.assertIdle(!!owner.capability)
      if (!guard.ownsBackend() || bridge.getActiveBackend() !== owner || owner.client !== client) throw new Error('Native compact target retired')
    } : undefined)
  // A successful compaction changes the branch receipt; ownership stays captured.
  if (guard && !guard.ownsBackend()) throw new Error('Native compact owner retired')
  const backend = bridge.getActiveBackend()
  if (
    backend
    && !backend.busy
    && !backend.compacting
    && backend.queueAutoReady === true
    && !backend.runCompletionPromise
    && (backend.localFollowUps?.length ?? 0) > 0
  ) {
    bridge.dispatchNextLocalFollowUp(backend)
  }
  await bridge.refresh()
  if (guard && !guard.ownsBackend()) throw new Error('Native compact owner retired')
}
