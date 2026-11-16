import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../../src/main/agent/backend-pool'
import { newBackendCapabilityState } from '../../../../src/main/agent/capability-state'
import { createNativeP4CommandSource } from '../../../../src/host/native/business/command-source'
import { createNativeP4CommandsDomain } from '../../../../src/host/native/business/commands'
import type { BackendRecord } from '../../../../src/main/agent/types'

vi.mock('electron', async original => ({ ...await original<typeof import('electron')>(), app: { getPath: () => '/fixture/profile' } }))

function harness() {
  const target = { cwd: '/fixture/project', sessionPath: '/fixture/A.jsonl', sessionId: 'A', selectionRevision: 1 }
  const state = { sessionFile: target.sessionPath, sessionId: 'A', messageCount: 1, isStreaming: false, isCompacting: false, pendingMessageCount: 0 }
  const entries = { entries: [{ id: 'leaf-A', parentId: null, type: 'message', message: { role: 'user', content: 'hi' } }], leafId: 'leaf-A' }
  const client = { getState: vi.fn(async () => state), getEntries: vi.fn(async () => entries), compact: vi.fn(async (): Promise<void> => {}) }
  const capability = { ...newBackendCapabilityState(1), state: 'applied', appliedRevision: 1 }
  const backend = { key: 'A', cwd: target.cwd, sessionPath: target.sessionPath, phase: 'running', client, capability,
    liveState: { backendId: 'actual-A', revision: 9 }, pendingRunIds: [], localFollowUps: [] }
  const pool = new BackendPool(); pool.add(backend as unknown as BackendRecord)
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: pool, activeKey: 'A', activeCwd: target.cwd, activeSessionPath: target.sessionPath,
    historyRevision: 3, sessionSelectionGeneration: 1, sessionOperationsInFlight: 0,
    win: { isDestroyed: () => false, webContents: { id: 1, isDestroyed: () => false, mainFrame: {} } },
    getProjectTrust: vi.fn(() => ({ decision: 'trusted' })), capabilityHasPendingInteraction: vi.fn(() => false),
    runStore: { hasUnsettledSessionRuns: () => false }, scheduleCapabilityApplications: vi.fn(), refresh: vi.fn(async () => undefined),
    ensureActiveBackend: vi.fn(() => { throw new Error('unexpected startup') }),
    authService: vi.fn(() => { throw new Error('unexpected authentication') })
  })
  const prepare = () => bridge.prepareNativeCommandLease(target, () => {})
  return { target, state, entries, client, capability, backend, bridge, prepare }
}

describe('native command exact existing-client receipts (source only)', () => {
  it('capture is cache-only and explicit prepare returns SDK leaf and actual backend ID', async () => {
    const h = harness()
    expect(h.bridge.captureNativeCommandLease(h.target, () => {})).toBeNull()
    expect(h.client.getState).not.toHaveBeenCalled()
    const lease = await h.prepare()
    expect(lease?.scope).toEqual({ ...h.target, backendId: 'actual-A', revision: 9, leafId: 'leaf-A' })
    expect(h.bridge.captureNativeCommandLease(h.target, () => {})?.scope).toEqual(lease?.scope)
    expect(h.bridge.ensureActiveBackend).not.toHaveBeenCalled()
    expect(h.bridge.authService).not.toHaveBeenCalled()
  })
  it('rejects a foreign SDK header and incomplete branch without publishing a receipt', async () => {
    const h = harness(); h.state.sessionId = 'B'
    await expect(h.prepare()).rejects.toThrow('header')
    expect(h.bridge.captureNativeCommandLease(h.target, () => {})).toBeNull()
    h.state.sessionId = 'A'; h.entries.leafId = 'missing'
    await expect(h.prepare()).rejects.toThrow()
  })
  it.each(['selection', 'revision', 'epoch', 'frame'] as const)('retires cached %s identities', async kind => {
    const h = harness(); const lease = (await h.prepare())!
    if (kind === 'selection') h.bridge.sessionSelectionGeneration += 2
    if (kind === 'revision') h.backend.liveState.revision++
    if (kind === 'epoch') h.capability.epoch = {}
    if (kind === 'frame') h.bridge.win.webContents.mainFrame = {}
    expect(() => lease.assertCurrent()).toThrow('retired')
    expect(h.bridge.captureNativeCommandLease(h.target, () => {})).toBeNull()
  })
  it.each(['control', 'queue', 'checkpoint', 'compacting'] as const)('blocks compact with %s pending', async kind => {
    const h = harness(); const lease = (await h.prepare())!
    if (kind === 'control') Object.assign(h.backend, { controlDispatchPromises: new Set([new Promise(() => {})]) })
    if (kind === 'queue') h.backend.localFollowUps.push({} as never)
    if (kind === 'checkpoint') Object.assign(h.backend, { checkpointCreatePromise: new Promise(() => {}) })
    if (kind === 'compacting') Object.assign(h.backend, { compacting: true })
    expect(() => lease.compact(undefined)).toThrow('idle')
    expect(h.client.compact).not.toHaveBeenCalled()
  })
  it('retires compact admission when its captured control collection is replaced, even by an empty set', async () => {
    const h = harness(), lease = (await h.prepare())!
    Object.assign(h.backend, { controlDispatchPromises: new Set() })
    expect(() => lease.compact(undefined)).toThrow('idle')
    expect(h.client.compact).not.toHaveBeenCalled()
  })
  it('keeps the original compact Promise occupied through a replaced control collection during preflight', async () => {
    const h = harness(), lease = (await h.prepare())!
    let finish!: (state: typeof h.state) => void
    h.client.getState.mockReturnValueOnce(new Promise(resolve => { finish = resolve }))
    const pending = lease.compact(undefined)
    const observed = expect(pending).rejects.toThrow('idle')
    await Promise.resolve()
    const original = (h.backend as any).controlDispatchPromises as Set<Promise<unknown>>
    const unknown = new Promise<void>(() => {})
    const replacement = new Set([unknown])
    Object.assign(h.backend, { controlDispatchPromises: replacement })
    expect(original.has(pending)).toBe(true)
    expect(replacement.has(unknown)).toBe(true)
    finish(h.state)
    await observed
    expect(original.size).toBe(0)
    expect(replacement.has(unknown)).toBe(true)
    expect(h.client.compact).not.toHaveBeenCalled()
  })
  it('keeps the exact cached fence usable by its own export while preserving other host barriers', async () => {
    const h = harness(), lease = (await h.prepare())!
    Object.assign(h.bridge, { sessionCommandExportInFlight: true })
    expect(() => lease.assertCurrent()).toThrow('正在导出')
    Object.assign(h.backend, { sessionExportPending: true })
    expect(() => lease.assertCurrent()).not.toThrow()
    Object.assign(h.bridge, { sessionMigrationInFlight: true })
    expect(() => lease.assertCurrent()).toThrow('host mutation pending')
    Object.assign(h.bridge, { sessionMigrationInFlight: false })
    h.backend.liveState.revision++
    expect(() => lease.assertCurrent()).toThrow('retired')
  })
  it('retains a newly supplied compact operation guard across the cached lease wrapper and queued invocation', async () => {
    const h = harness()
    await h.prepare()
    const lease = h.bridge.captureNativeCommandLease(h.target, () => {})!
    let current = true
    const work = lease.compact(undefined, () => { if (!current) throw new Error('New operation retired') })
    const observed = expect(work).rejects.toThrow('New operation retired')
    current = false
    await observed
    expect(h.client.compact).not.toHaveBeenCalled()
    expect((h.backend as any).controlDispatchPromises.size).toBe(0)
  })
  it('retains the real compact Promise and refuses late selection changes', async () => {
    const h = harness(); let finish!: () => void
    h.client.compact.mockImplementation(() => new Promise<void>(resolve => { finish = resolve }))
    const lease = (await h.prepare())!, work = lease.compact('trim')
    for (let i = 0; i < 30; i++) await Promise.resolve()
    expect(h.client.compact).toHaveBeenCalledExactlyOnceWith('trim')
    expect((h.backend as any).controlDispatchPromises.size).toBe(2)
    h.bridge.sessionSelectionGeneration += 2; finish()
    await expect(work).rejects.toThrow('retired')
    expect((h.backend as any).controlDispatchPromises.size).toBe(0)
    expect(h.bridge.refresh).not.toHaveBeenCalled()
  })
  it('checks source construction/list locally and rejects absent clipboard before SDK reads', async () => {
    const h = harness(), connection = {}, selection = {}
    const receipt = { connection, selection, ownerId: 1, selectionEpoch: 1, target: h.target, assertCurrent() {} }
    const source = createNativeP4CommandSource({ connection, bridge: h.bridge, currentSelection: () => receipt, clipboardAvailable: false })
    const domain = createNativeP4CommandsDomain(source)
    const context = { target: h.target, ownerId: 1, assertCurrent() {} } as any
    await domain.execute('list', {}, context)
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(await domain.execute('execute', { rawSlash: '/copy' }, context)).toMatchObject({ status: 'unsupported' })
    expect(h.client.getState).not.toHaveBeenCalled()
    let originalIntentCurrent = true
    const prepareContext = { ...context, assertCurrent() { if (!originalIntentCurrent) throw new Error('Old intent') } }
    const prepared = await domain.execute('prepare', {}, prepareContext) as any
    expect(prepared.scope.leafId).toBe('leaf-A')
    // Advancing the business request high-water keeps the original selection
    // receipt usable; it retires the old request, not the prepared backend fact.
    originalIntentCurrent = false
    expect(source.captureExisting(context)?.scope.leafId).toBe('leaf-A')
    source.retire()
    expect(source.captureExisting(context)).toBeNull()
  })
})
