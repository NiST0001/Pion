import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../src/main/agent/agent-bridge'
import { ProviderAuthUi } from '../../src/main/agent/provider-auth-ui'
import { PendingRequestStore } from '../../src/main/agent/pending-requests'
import { RunStore } from '../../src/main/run-store'
import { ToolPermissionStore } from '../../src/main/tool-permissions'

vi.mock('electron', () => { throw new Error('agent domain must not load Electron') })

describe('explicit agent host services', () => {
  it('constructs and reads status without touching system services; missing host has no fallback', () => {
    const userDataPath = vi.fn(() => '/fixture/profile')
    const sdkAgentDirPath = vi.fn(() => '/fixture/sdk-agent')
    const writeClipboardText = vi.fn()
    const openExternal = vi.fn().mockResolvedValue(undefined)
    const bridge = new AgentBridge(new RunStore('/fixture/runs.json'), undefined, undefined, undefined, undefined, {
      userDataPath, sdkAgentDirPath, writeClipboardText, openExternal
    })
    expect(bridge.getStatus().phase).toBe('stopped')
    expect(bridge.getModelProviderAuthState()).toBeNull()
    expect(userDataPath).not.toHaveBeenCalled()
    expect(sdkAgentDirPath).not.toHaveBeenCalled()
    expect(openExternal).not.toHaveBeenCalled()
    expect(writeClipboardText).not.toHaveBeenCalled()
    const missing = new AgentBridge(new RunStore('/fixture/other-runs.json')) as unknown as { hostUserData(): string }
    expect(() => missing.hostUserData()).toThrow('宿主服务尚未接线')
  })

  it('propagates host path ENOENT without initializing a permission policy', async () => {
    const failure = Object.assign(new Error('host profile unavailable'), { code: 'ENOENT' })
    const store = new ToolPermissionStore(() => { throw failure })
    await expect(store.getPolicy('/fixture/project')).rejects.toBe(failure)
    expect(Object.values(store.getPolicySnapshot('/fixture/project').rules)).toEqual(['deny', 'deny', 'deny', 'deny', 'deny'])
  })

  it('routes authentication links exclusively through the injected host while retaining URL and operation gates', async () => {
    const openExternal = vi.fn().mockResolvedValue(undefined)
    const operation = { id: 'operation', controller: new AbortController() }
    let current: string | undefined = operation.id
    const ui = new ProviderAuthUi({
      pendingRequests: new PendingRequestStore({ pushToolPermissionRequests() {}, pushExtensionUiRequests() {} }),
      getCwd: () => undefined, getOperationId: () => current, pushState() {}, openExternal
    })
    expect(ui.getState()).toBeNull()
    expect(openExternal).not.toHaveBeenCalled()
    ui.handleEvent(operation, 'fixture', 'Fixture', 'oauth', { type: 'auth_url', url: 'javascript:alert(1)' })
    expect(openExternal).not.toHaveBeenCalled()
    ui.handleEvent(operation, 'fixture', 'Fixture', 'oauth', { type: 'auth_url', url: 'https://example.invalid/login' })
    expect(openExternal).toHaveBeenCalledWith('https://example.invalid/login')
    await expect(ui.openUrl('https://example.invalid/unrelated')).rejects.toThrow('链接无效')
    await ui.openUrl('https://example.invalid/login')
    expect(openExternal).toHaveBeenCalledTimes(2)
    current = 'new-operation'
    ui.handleEvent(operation, 'fixture', 'Fixture', 'oauth', { type: 'auth_url', url: 'https://example.invalid/late' })
    expect(openExternal).toHaveBeenCalledTimes(2)
    ui.setState(null)
    await expect(ui.openUrl('https://example.invalid/login')).rejects.toThrow('已过期')
  })
})
