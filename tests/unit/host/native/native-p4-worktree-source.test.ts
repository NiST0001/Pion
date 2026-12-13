import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../../src/main/agent/backend-pool'
import type { BackendRecord } from '../../../../src/main/agent/types'
import { createNativeP4WorktreeSource } from '../../../../src/host/native/business/worktree-source'


function harness() {
  const rules = { read: 'allow', write: 'ask', shell: 'ask', network: 'ask', external: 'ask' }
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: new BackendPool(),
    toolPermissionStore: { getPolicySnapshot: vi.fn(() => ({ rules })), load: vi.fn(() => { throw new Error('unexpected load') }) },
    runStore: { hasUnsettledCwdRuns: vi.fn(() => false), hasUnsettledSessionRuns: vi.fn(() => false) },
    getProjectTrust: vi.fn(() => ({ decision: 'trusted' })),
    getPendingToolPermissionRequests: vi.fn(() => []), getPendingExtensionUiRequests: vi.fn(() => []),
    ensureActiveBackend: vi.fn(() => { throw new Error('unexpected SDK startup') }),
    createBranch: vi.fn(), deleteBranch: vi.fn()
  })
  return { bridge, rules }
}

describe('native worktree pure source admission (source only)', () => {
  it.each(['write', 'shell', 'external'] as const)('rejects current %s deny independently', category => {
    const { bridge, rules } = harness()
    rules[category] = 'deny'
    expect(() => bridge.assertNativeGitMutationReady('/fixture/project')).toThrow('policy')
    expect(bridge.toolPermissionStore.getPolicySnapshot).toHaveBeenCalledWith('/fixture/project')
    expect(bridge.ensureActiveBackend).not.toHaveBeenCalled()
    expect(bridge.toolPermissionStore.load).not.toHaveBeenCalled()
  })
  it('requires trust and ignores unrelated backend activity for a loaded ask policy', () => {
    const { bridge } = harness()
    expect(() => bridge.assertNativeGitMutationReady('/fixture/project')).not.toThrow()
    bridge.getProjectTrust.mockReturnValue({ decision: 'untrusted' })
    expect(() => bridge.assertNativeGitMutationReady('/fixture/project')).toThrow('untrusted')
    bridge.getProjectTrust.mockReturnValue({ decision: 'trusted' })
    bridge.backendPool.add({ key: 'background', cwd: '/fixture/other', phase: 'running',
      pendingRunIds: [], promptDispatch: {} } as unknown as BackendRecord)
    expect(() => bridge.assertNativeGitMutationReady('/fixture/project')).not.toThrow()
  })
  it.each(['hostServicesClosing', 'stopping'])('rejects Git mutation during %s', field => {
    const { bridge } = harness()
    bridge[field] = true
    expect(() => bridge.assertNativeGitMutationReady('/fixture/project')).toThrow('宿主正在关闭')
  })
  it('keeps legacy helpers disabled without actual filesystem instrumentation', () => {
    const { bridge } = harness()
    const external = vi.fn()
    const port = createNativeP4WorktreeSource({ bridge, assertExternalIdle: external,
      assertCurrent() {}, terminal: { kind: 'disabled' } })
    expect(port.terminal.kind).toBe('disabled')
    expect(() => port.assertReady('/fixture/project')).toThrow('scope was not injected')
    expect(bridge.createBranch).not.toHaveBeenCalled()
    expect(bridge.deleteBranch).not.toHaveBeenCalled()
    expect(external).not.toHaveBeenCalled()
  })
})
