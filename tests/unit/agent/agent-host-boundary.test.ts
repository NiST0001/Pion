import { mkdir, mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { ProviderAuthUi } from '../../../src/main/agent/provider-auth-ui'
import { PendingRequestStore } from '../../../src/main/agent/pending-requests'
import { RunStore } from '../../../src/main/run-store'
import { ToolPermissionStore } from '../../../src/main/tool-permissions'

vi.mock('electron', () => { throw new Error('agent domain must not load Electron') })
vi.mock('node:fs/promises', async (original) => {
  const actual = await original<typeof import('node:fs/promises')>()
  return {
    ...actual,
    readFile: vi.fn(actual.readFile), mkdir: vi.fn(actual.mkdir),
    writeFile: vi.fn(actual.writeFile), rename: vi.fn(actual.rename)
  }
})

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

  it.each(['ENOENT', 'EACCES'])('propagates host path %s and recovers only through an explicit valid root', async (code) => {
    const root = await mkdtemp(join(tmpdir(), 'pion-permission-host-'))
    const project = join(root, 'project')
    const failure = Object.assign(new Error('host profile unavailable'), { code })
    let available = false
    const store = new ToolPermissionStore(() => {
      if (!available) throw failure
      return root
    })
    try {
      for (const operation of [readFile, mkdir, writeFile, rename]) vi.mocked(operation).mockClear()
      await expect(store.getPolicy(project)).rejects.toBe(failure)
      expect(Object.values(store.getPolicySnapshot(project).rules)).toEqual(['deny', 'deny', 'deny', 'deny', 'deny'])
      await expect(store.setPolicy(project, { read: 'allow' })).rejects.toBe(failure)
      for (const operation of [readFile, mkdir, writeFile, rename]) expect(operation).not.toHaveBeenCalled()

      available = true
      const recovered = await store.getPolicy(project)
      expect(recovered.rules.read).toBe('allow')
      expect(readFile).toHaveBeenCalledWith(join(root, 'pion-tool-permissions.json'), 'utf8')
      const updated = await store.setPolicy(project, { shell: 'deny' })
      const saved = JSON.parse(await readFile(join(root, 'pion-tool-permissions.json'), 'utf8'))
      expect(saved.projects[updated.cwd].shell).toBe('deny')
      expect(store.getPolicySnapshot(project).rules.shell).toBe('deny')
    } finally {
      await store.shutdown()
      await rm(root, { recursive: true, force: true })
    }
  })

  it('routes authentication links exclusively through the injected host while retaining URL and operation gates', async () => {
    const openExternal = vi.fn().mockResolvedValue(undefined)
    const operation = { id: 'operation', controller: new AbortController() }
    let current: typeof operation | null = operation
    const ui = new ProviderAuthUi({
      pendingRequests: new PendingRequestStore({ pushToolPermissionRequests() {}, pushExtensionUiRequests() {} }),
      getCwd: () => undefined, getOperation: () => current, pushState() {}, openExternal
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
    current = { ...operation }
    ui.handleEvent(operation, 'fixture', 'Fixture', 'oauth', { type: 'auth_url', url: 'https://example.invalid/late' })
    expect(openExternal).toHaveBeenCalledTimes(2)
    ui.setState(null)
    await expect(ui.openUrl('https://example.invalid/login')).rejects.toThrow('已过期')
  })
})
