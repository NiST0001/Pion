import { resolve } from 'node:path'
import { SettingsManager, hasTrustRequiringProjectResources } from '@earendil-works/pi-coding-agent'
import type { ProjectTrustInfo } from '../../../shared/types'
import type { BridgeRuntime } from './runtime'

type ProjectTrustPort = Pick<BridgeRuntime,
  | 'activeCwd' | 'activeKey' | 'activeSessionPath' | 'assertHistoryAvailable' | 'backendPool'
  | 'desiredModes' | 'ensureActiveBackend' | 'getActiveBackend' | 'getProjectTrust' | 'newSessionKey'
  | 'pushRunCheckpoint' | 'pushSessionInfo' | 'sdkPaths' | 'setStatus' | 'stopBackend' | 'trustStore'
>

export function getProjectTrust(bridge: ProjectTrustPort, cwd: string): ProjectTrustInfo {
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

    const entry = bridge.trustStore().getEntry(normalizedCwd)
    if (entry) {
      return {
        cwd: normalizedCwd,
        requiresTrust: true,
        decision: entry.decision ? 'trusted' : 'untrusted',
        source: resolve(entry.path) === normalizedCwd ? 'saved' : 'inherited',
        decisionPath: entry.path
      }
    }

    const settings = SettingsManager.create(normalizedCwd, bridge.sdkPaths().agentDir, {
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

export async function setProjectTrust(bridge: ProjectTrustPort, cwd: string, decision: boolean | null): Promise<ProjectTrustInfo> {
  bridge.assertHistoryAvailable()
  if (decision !== true && decision !== false && decision !== null) {
    throw new Error('无效的项目信任设置')
  }
  const normalizedCwd = resolve(cwd)
  const affected = [...bridge.backendPool.values()]
    .filter((backend) => resolve(backend.cwd) === normalizedCwd)
  for (const backend of affected) {
    const state = await backend.client.getState()
    if (state.isStreaming) throw new Error('项目中仍有 Agent 正在运行，请先等待完成或中止运行')
  }

  const active = bridge.activeCwd ? resolve(bridge.activeCwd) === normalizedCwd : false
  const activeSessionPath = active ? bridge.activeSessionPath : undefined
  const activeBackend = active ? bridge.getActiveBackend() : null
  const desiredMode = activeBackend ? bridge.desiredModes.get(activeBackend.key) : undefined

  bridge.trustStore().set(normalizedCwd, decision)
  for (const backend of affected) await bridge.stopBackend(backend.key)

  const trust = bridge.getProjectTrust(normalizedCwd)
  if (active) {
    bridge.activeCwd = normalizedCwd
    bridge.activeSessionPath = activeSessionPath
    bridge.activeKey = activeSessionPath ?? bridge.newSessionKey(normalizedCwd)
    if (desiredMode) bridge.desiredModes.set(bridge.activeKey, desiredMode)
    bridge.setStatus({ phase: 'ready', error: undefined, cwd: normalizedCwd })
    bridge.pushRunCheckpoint()
    if (trust.decision !== 'ask') {
      void bridge.ensureActiveBackend()
        .then(() => bridge.pushSessionInfo())
        .catch(() => {
          // ensureActiveBackend already publishes the active startup error
        })
    } else {
      void bridge.pushSessionInfo()
    }
  }
  return trust
}
