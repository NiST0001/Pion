import { AsyncLocalStorage } from 'node:async_hooks'
import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'

function fixture() {
  const scope = new AsyncLocalStorage<object>()
  const release = vi.fn()
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    nativeGitMutationScope: scope,
    toolPermissionStore: { getPolicySnapshot: () => ({ rules: { write: 'allow', shell: 'allow', external: 'allow' } }),
      beginExecution: vi.fn(async () => ({ leaseId: 'native-git-policy', release })) },
    getProjectTrust: () => ({ decision: 'trusted' })
  })
  return { bridge, scope, release }
}

describe('native Git original deletion reservation', () => {
  it('reuses the original policy lease for the nested worktree helper', async () => {
    const f = fixture()
    await f.bridge.withNativeGitMutation('/project', () => f.bridge.withNativeGitMutation('/project', async () => {
      expect(f.scope.getStore()).toBe(f.bridge.nativeGitMutationLease)
      expect(f.release).not.toHaveBeenCalled()
    }))
    expect(f.bridge.toolPermissionStore.beginExecution).toHaveBeenCalledOnce()
    expect(f.release).toHaveBeenCalledOnce()
  })
  it('keeps the Bridge and policy execution lease until the original operation settles', async () => {
    const f = fixture()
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
