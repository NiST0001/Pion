import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { capabilityNeedsApplication, markCapabilityResourcesChanged, newBackendCapabilityState } from '../../../src/main/agent/capability-state'
import type { BackendRecord } from '../../../src/main/agent/types'

function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(accept => { resolve = accept })
  return { promise, resolve }
}
async function gap() { for (let i = 0; i < 30; i++) await Promise.resolve() }

/** No SDK factory, transport, filesystem, credentials or model requests. */
function harness() {
  const capability = { ...newBackendCapabilityState(7), state: 'applied' as const, appliedRevision: 7 }
  const backend = { key: 'existing', cwd: '/project', phase: 'running', client: {}, busy: false,
    pendingRunIds: [], localFollowUps: [{ runId: 'fifo' }], queueAutoReady: true,
    capability } as unknown as BackendRecord
  const order: string[] = []
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: new Map([[backend.key, backend]]),
    capabilitySettings: { getSnapshot: vi.fn(() => ({ revision: 7 })) },
    win: { webContents: { mainFrame: {} } },
    capabilityHasPendingInteraction: vi.fn(() => false),
    pushSessionInfo: vi.fn(async () => undefined),
    ensureActiveBackend: vi.fn(() => { throw new Error('unexpected SDK startup') }),
    dispatchNextLocalFollowUp: vi.fn(() => order.push('fifo')),
    applyCapabilitySettings: vi.fn(async (_backend: BackendRecord, generation: number) => {
      order.push('reload')
      const state = backend.capability!
      state.appliedRevision = state.requestedRevision
      state.appliedResourceGeneration = generation
      state.state = generation === state.resourceGeneration ? 'applied' : 'pending'
    })
  })
  return { bridge, backend, order }
}

describe('plugin resource refresh reuses capability application admission', () => {
  it('coalesces creation module toggles with plugin changes at the next idle application', async () => {
    const { bridge, backend, order } = harness()
    bridge.notifyPluginResourcesChanged('creation')
    bridge.notifyPluginResourcesChanged()
    bridge.notifyPluginResourcesChanged('creation')
    expect(capabilityNeedsApplication(backend)).toBe(true)
    await gap()
    expect(backend.capability).toMatchObject({ state: 'applied', appliedResourceGeneration: 3, appliedRevision: 7 })
    expect(order).toEqual(['reload', 'fifo'])
  })

  it('marks same-preference revisions pending without discarding the actual receipt', () => {
    const { backend } = harness()
    const state = backend.capability!
    const receipt = { runtimeId: 'actual-old-runtime' }
    state.notice = receipt as typeof state.notice
    markCapabilityResourcesChanged(state)
    expect(state.requestedRevision).toBe(7)
    expect(state.appliedRevision).toBe(7)
    expect(state.notice).toBe(receipt)
    expect(capabilityNeedsApplication(backend)).toBe(true)
  })

  it.each(['busy', 'promptDispatch', 'checkpointCreatePromise', 'runCompletionPromise', 'controlDispatchPromises'] as const)(
    'waits for actual %s closure and reloads before FIFO', async blocker => {
      const { bridge, backend, order } = harness()
      const pending = deferred()
      Object.assign(backend, { [blocker]: blocker === 'busy' ? true
        : blocker === 'controlDispatchPromises' ? new Set([pending.promise])
          : blocker === 'promptDispatch' ? { promise: pending.promise } : pending.promise })
      bridge.notifyPluginResourcesChanged()
      await gap()
      expect(backend.capability?.state).toBe('pending')
      expect(bridge.applyCapabilitySettings).not.toHaveBeenCalled()
      expect(bridge.dispatchNextLocalFollowUp).not.toHaveBeenCalled()
      Object.assign(backend, { [blocker]: blocker === 'busy' ? false : undefined })
      pending.resolve()
      bridge.scheduleCapabilityApplications() // Existing reliable closure hook.
      await gap()
      expect(order).toEqual(['reload', 'fifo'])
      expect(backend.capability).toMatchObject({ state: 'applied', appliedRevision: 7, appliedResourceGeneration: 1 })
      expect(bridge.ensureActiveBackend).not.toHaveBeenCalled()
    })

  it('preserves a new resource generation arriving inside an ongoing reload', async () => {
    const { bridge, backend, order } = harness()
    const pending = deferred()
    const apply = bridge.applyCapabilitySettings.getMockImplementation()!
    bridge.applyCapabilitySettings.mockImplementationOnce(async (target: BackendRecord, generation: number) => {
      await pending.promise
      await apply(target, generation)
    })
    bridge.notifyPluginResourcesChanged()
    await gap()
    expect(backend.capability?.applyPromise).toBeDefined()
    bridge.notifyPluginResourcesChanged()
    await gap()
    expect(bridge.applyCapabilitySettings).toHaveBeenCalledOnce()
    pending.resolve()
    await gap()
    expect(bridge.applyCapabilitySettings.mock.calls.map((call: unknown[]) => call[1])).toEqual([1, 2])
    expect(order).toEqual(['reload', 'reload', 'fifo'])
    expect(backend.capability).toMatchObject({ resourceGeneration: 2, appliedResourceGeneration: 2, state: 'applied' })
  })

  it('with zero retained backends registers no SDK work or passive catalogue fetch', async () => {
    const { bridge } = harness()
    bridge.backendPool.clear()
    expect(bridge.notifyPluginResourcesChanged()).toBeUndefined()
    await gap()
    expect(bridge.applyCapabilitySettings).not.toHaveBeenCalled()
    expect(bridge.ensureActiveBackend).not.toHaveBeenCalled()
  })

  it('keeps retired/stopping backends outside application', async () => {
    const { bridge, backend } = harness()
    backend.phase = 'error'
    bridge.notifyPluginResourcesChanged()
    await gap()
    expect(bridge.applyCapabilitySettings).not.toHaveBeenCalled()
    backend.phase = 'running'
    bridge.stopping = true
    bridge.notifyPluginResourcesChanged()
    await gap()
    expect(bridge.applyCapabilitySettings).not.toHaveBeenCalled()
  })

  it('keeps a failed generation pending without a retry loop until an explicit intent', async () => {
    const { bridge, backend } = harness()
    bridge.applyCapabilitySettings.mockRejectedValueOnce(new Error('closed pre-invoke failure'))
    bridge.notifyPluginResourcesChanged()
    await gap()
    expect(backend.capability?.state).toBe('failed')
    expect(capabilityNeedsApplication(backend)).toBe(true)
    bridge.scheduleCapabilityApplications()
    await gap()
    expect(bridge.applyCapabilitySettings).toHaveBeenCalledTimes(1)
    bridge.retryKnownCapabilityApplication(backend)
    await gap()
    expect(bridge.applyCapabilitySettings).toHaveBeenCalledTimes(2)
    expect(capabilityNeedsApplication(backend)).toBe(false)
  })
})
