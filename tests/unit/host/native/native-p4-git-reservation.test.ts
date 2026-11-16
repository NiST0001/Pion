import { AsyncLocalStorage } from 'node:async_hooks'
import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'

function fixture() {
  const lease = {}, scope = new AsyncLocalStorage<object>()
  const backend = { phase: 'running', busy: true, historyMutation: true, cwd: '/project', sessionPath: '/sdk/session.jsonl',
    pendingRunIds: [] as string[], rawQueue: { steering: [], followUp: [] } }
  const release = vi.fn()
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: Object.assign(new Map([['backend', backend]]), { pendingStartCount: 0 }),
    nativeGitMutationScope: scope, nativeGitMutationLease: lease,
    nativeGitReservedBackends: new WeakMap([[lease, new Set([backend])]]), branchDeletionInFlight: true,
    toolPermissionStore: { getPolicySnapshot: () => ({ rules: { write: 'allow', shell: 'allow', external: 'allow' } }),
      beginExecution: vi.fn(async () => ({ leaseId: 'native-git-policy', release })) },
    getProjectTrust: () => ({ decision: 'trusted' }), getPendingToolPermissionRequests: () => [], getPendingExtensionUiRequests: () => [],
    assertWorktreeMutationAvailable: vi.fn(), runStore: { hasUnsettledCwdRuns: () => false, hasUnsettledSessionRuns: () => false }
  })
  return { bridge, backend, lease, scope, release }
}

describe('native Git original deletion reservation', () => {
  it('excludes only its own backend reservation markers from actual idle', () => {
    const f = fixture()
    f.scope.run(f.lease, () => expect(() => f.bridge.assertNativeGitMutationReady('/project')).not.toThrow())
    expect(() => f.bridge.assertNativeGitMutationReady('/project')).toThrow('backends')
    f.backend.pendingRunIds.push('actual-run')
    f.scope.run(f.lease, () => expect(() => f.bridge.assertNativeGitMutationReady('/project')).toThrow('backends'))
  })
  it('keeps the Bridge and policy execution lease until the original operation settles', async () => {
    const f = fixture()
    f.bridge.nativeGitMutationLease = undefined
    f.bridge.assertNativeGitMutationReady = vi.fn()
    let finish!: () => void
    const original = new Promise<void>(resolve => { finish = resolve })
    const work = f.bridge.withNativeGitMutation('/project', () => original)
    await Promise.resolve(); await Promise.resolve()
    expect(f.bridge.nativeGitMutationLease).toBeDefined()
    expect(f.release).not.toHaveBeenCalled()
    finish()
    await work
    expect(f.release).toHaveBeenCalledOnce()
    expect(f.bridge.nativeGitMutationLease).toBeUndefined()
  })
})
