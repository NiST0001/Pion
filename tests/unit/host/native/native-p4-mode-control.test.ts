import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../../src/main/agent/backend-pool'
import { newBackendCapabilityState } from '../../../../src/main/agent/capability-state'
import type { BackendRecord } from '../../../../src/main/agent/types'

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
function harness() {
  const pool = new BackendPool()
  const target = { cwd: '/fixture/project', sessionPath: '/fixture/A.jsonl', sessionId: 'A', selectionRevision: 1 }
  const state = { sessionFile: target.sessionPath, sessionId: 'A', isStreaming: false, isCompacting: false, pendingMessageCount: 0 }
  const source = '/fixture/native-plan.ts'
  const client = { getState: vi.fn(async () => state), getCommands: vi.fn(async () => [{ name: 'plan', source: 'extension', sourceInfo: { path: source, source: 'cli', scope: 'temporary', origin: 'top-level' } }]), prompt: vi.fn(async () => undefined) }
  const capability = { ...newBackendCapabilityState(1), state: 'applied', appliedRevision: 1, planCommandPath: source }
  const backend = { key: 'A', cwd: target.cwd, sessionPath: target.sessionPath, phase: 'running', client, capability,
    liveState: { backendId: 'backend-A', revision: 9 }, pendingRunIds: [], localFollowUps: [] }
  pool.add(backend as unknown as BackendRecord)
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: pool, activeKey: 'A', activeCwd: target.cwd, activeSessionPath: target.sessionPath,
    historyRevision: 3, sessionSelectionGeneration: 1,
    sessionInfoSnapshots: new WeakMap([[backend, { client, cwd: target.cwd, capability, capabilityEpoch: capability.epoch,
      revision: 3, sessionPath: target.sessionPath, info: { sessionFile: target.sessionPath, sessionId: 'A' } }]]),
    desiredModes: new Map(), yoloSessions: new Set(), policyPipes: new Map(),
    win: { isDestroyed: () => false, webContents: { id: 1, isDestroyed: () => false, mainFrame: {} } },
    getProjectTrust: vi.fn(() => ({ decision: 'trusted' })), capabilityHasPendingInteraction: vi.fn(() => false),
    scheduleCapabilityApplications: vi.fn(), pushSessionInfo: vi.fn(),
    dispatchNextLocalFollowUp: vi.fn(),
    ensureActiveBackend: vi.fn(() => { throw new Error('unexpected startup') }),
    authService: vi.fn(() => { throw new Error('unexpected authentication') })
  })
  let current = true
  const lease = () => bridge.captureNativeModeControl(target, () => { if (!current) throw new Error('UI retired') })!
  return { bridge, backend, client, state, target, lease, retire() { current = false } }
}
describe('native exact existing mode controls (source only)', () => {
  it('reads background metadata without RPC and refuses inactive setters', () => {
    const h = harness(); h.bridge.activeKey = 'B'
    const lease = h.lease()
    expect(lease.read()).toEqual({ backendId: 'backend-A', mode: null, yolo: false, subagents: false, active: false })
    expect(() => lease.setYolo(true)).toThrow('inactive')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.getCommands).not.toHaveBeenCalled()
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
    expect(h.bridge.authService).not.toHaveBeenCalled()
  })
  it('switches YOLO both ways while streaming without relaxing Plan admission or refreshing the session', async () => {
    const h = harness()
    h.state.isStreaming = true
    Object.assign(h.backend, { busy: true, activeRunId: 'live' })
    h.bridge.capabilityHasPendingInteraction.mockReturnValue(true)
    const lease = h.lease()
    expect(() => lease.assertMutable('plan')).toThrow('idle')
    for (const enabled of [true, false]) {
      lease.assertMutable('yolo')
      await lease.setYolo(enabled)
      expect(lease.read()).toMatchObject({ backendId: 'backend-A', yolo: enabled })
    }
    expect(h.backend).toMatchObject({ busy: true, activeRunId: 'live' })
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect(h.bridge.pushSessionInfo).not.toHaveBeenCalled()
    expect(h.client.getState).not.toHaveBeenCalled()
  })
  it('retains unknown task source instead of manufacturing an authoritative empty list', () => {
    const h = harness(), scope = h.bridge.cachedNativeTaskScope(h.target, () => {})!
    expect(h.bridge.readNativeTaskSnapshot(scope)).toBeUndefined()
    h.backend.capability.epoch = {}
    expect(h.bridge.readNativeTaskSnapshot(scope)).toBeUndefined()
    expect(h.client.getState).not.toHaveBeenCalled()
  })
  it('holds control admission throughout preflight and rejects ABA before commands', async () => {
    const h = harness(), wait = deferred<typeof h.state>()
    h.client.getState.mockReturnValueOnce(wait.promise)
    const lease = h.lease(), pending = lease.setPlan(true)
    await Promise.resolve(); await Promise.resolve()
    expect((h.backend as any).controlDispatchPromises.size).toBe(1)
    expect(() => lease.setYolo(true)).toThrow('unavailable')
    h.bridge.sessionSelectionGeneration += 2
    wait.resolve(h.state)
    await expect(pending).rejects.toThrow('inactive')
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect((h.backend as any).controlDispatchPromises.size).toBe(0)
  })
  it.each(['queue', 'interaction', 'capability', 'control'] as const)('refuses %s occupancy before any state RPC', kind => {
    const h = harness()
    if (kind === 'queue') h.backend.localFollowUps.push({} as never)
    if (kind === 'interaction') h.bridge.capabilityHasPendingInteraction.mockReturnValue(true)
    if (kind === 'capability') h.backend.capability.state = 'pending'
    if (kind === 'control') Object.assign(h.backend, { controlDispatchPromises: new Set([new Promise(() => {})]) })
    expect(() => h.lease().setPlan(true)).toThrow('idle')
    expect(h.client.getState).not.toHaveBeenCalled()
  })
  it('rejects SDK preflight identity mismatches before invoking a command', async () => {
    const h = harness(); h.state.sessionId = 'other'
    await expect(h.lease().setPlan(true)).rejects.toThrow('unverified')
    expect(h.client.prompt).not.toHaveBeenCalled()
  })
  it('records a late successful command as a backend fact while retiring its UI result', async () => {
    const h = harness(), rpc = deferred<undefined>()
    h.client.prompt.mockReturnValueOnce(rpc.promise)
    const pending = h.lease().setPlan(true)
    for (let i = 0; i < 20; i++) await Promise.resolve()
    expect(h.client.prompt).toHaveBeenCalledExactlyOnceWith('/plan start')
    expect((h.backend as any).controlDispatchPromises.size).toBe(2)
    h.retire()
    rpc.resolve(undefined)
    await expect(pending).rejects.toThrow('UI retired')
    expect(h.bridge.desiredModes.get('A')).toBe('plan')
    expect((h.backend as any).modePrimed).toBe('plan')
    expect((h.backend as any).controlDispatchPromises.size).toBe(0)
  })
  it('wakes FIFO only after the outer control Promise actually settles', async () => {
    const h = harness(), rpc = deferred<undefined>()
    h.client.prompt.mockReturnValueOnce(rpc.promise)
    const pending = h.lease().setPlan(true)
    for (let i = 0; i < 20; i++) await Promise.resolve()
    Object.assign(h.backend, { queueAutoReady: true })
    expect(h.bridge.dispatchNextLocalFollowUp).not.toHaveBeenCalled()
    rpc.resolve(undefined); await pending
    expect((h.backend as any).controlDispatchPromises.size).toBe(0)
    expect(h.bridge.dispatchNextLocalFollowUp).toHaveBeenCalledExactlyOnceWith(h.backend)
  })
  it('checks captured selection at the actual prompt boundary', async () => {
    const h = harness(), wait = deferred<Awaited<ReturnType<typeof h.client.getCommands>>>()
    h.client.getCommands.mockReturnValueOnce(wait.promise)
    const pending = h.lease().setPlan(true)
    for (let i = 0; i < 8; i++) await Promise.resolve()
    h.retire()
    wait.resolve([])
    await expect(pending).rejects.toThrow('UI retired')
    expect(h.client.prompt).not.toHaveBeenCalled()
  })
})
