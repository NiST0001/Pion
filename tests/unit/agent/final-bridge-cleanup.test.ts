import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import type { BackendRecord } from '../../../src/main/agent/types'
import type { ToolReceiptArchive } from '../../../src/main/agent/tool-receipt-archive'
import { stopWithProcessExitBarrier } from '../../../src/main/process-exit'

vi.mock('../../../src/main/process-exit', () => ({ prepareProcessStart: vi.fn(), stopWithProcessExitBarrier: vi.fn() }))

interface ReceiptBridge {
  configureToolReceiptArchive(archive: ToolReceiptArchive): void
  prepareToolReceipt(backend: BackendRecord, id: string): boolean
}
const create = () => Object.create(AgentBridge.prototype) as ReceiptBridge
const backend = () => ({ client: {}, nativeToolReceipts: new Map() }) as unknown as BackendRecord

describe('queued payload restoration', () => {
  it('keeps the original media format and size without the old count/combined-size rejection', () => {
    const data = 'a'.repeat(1024 * 1024)
    const images = Array.from({ length: 33 }, () => ({ type: 'image' as const, mimeType: 'image/webp', data }))
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      queuedMessageTarget: () => ({ backend: {}, items: [], index: -1, retainedEdit: true,
        run: { id: 'original', prompt: { message: 'original', images } } })
    }) as AgentBridge
    const restored = bridge.editQueuedMessage({ runId: 'original', cwd: '/work', backendId: 'backend', queueRevision: 1 }, 7)
    expect(restored.images).toEqual(images)
    expect(restored.images).not.toBe(images)
  })
})

describe('provider runtime refresh scope', () => {
  it('retires only idle runtimes on the changed provider', async () => {
    const make = (key: string, busy = false) => ({ key, client: {}, cwd: `/work/${key}`,
      phase: 'running', busy, pendingRunIds: [] }) as unknown as BackendRecord
    const idle = make('idle'), busy = make('busy', true), other = make('other')
    const records = new Map([idle, busy, other].map(record => [record.key, record]))
    const snapshots = new WeakMap([idle, busy, other].map(record => [record,
      { info: { provider: record === other ? 'beta' : 'alpha' } }]))
    const stopBackend = vi.fn(async (key: string) => { records.delete(key) })
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      backendPool: records, sessionInfoSnapshots: snapshots, stopBackend,
      capabilityHasPendingInteraction: () => false, getActiveBackend: () => records.get('other'),
      readBackendModels: async () => []
    }) as { reloadBackendsAfterProviderMutation(provider: string): Promise<unknown> }
    await bridge.reloadBackendsAfterProviderMutation('alpha')
    expect(stopBackend).toHaveBeenCalledExactlyOnceWith('idle')
    expect(records.get('busy')).toBe(busy)
    expect(records.get('other')).toBe(other)
  })
})

describe('settled writer failures', () => {
  it.each([false, true])('releases only a positively exited and closed original child (%s)', async closed => {
    const failure = new Error('SDK stop returned an error')
    vi.mocked(stopWithProcessExitBarrier).mockRejectedValueOnce(failure)
    const release = vi.fn(), quarantine = vi.fn()
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      pendingWriterOperations: () => [], releaseStoppedBackend: release, retainStoppingBackend: quarantine
    }) as { stopBackendWriter(backend: BackendRecord): Promise<void> }
    const record = { client: { process: { exitCode: closed ? 1 : null, signalCode: null,
      stdio: [{ closed }, { closed }, { closed }] } } } as unknown as BackendRecord
    await expect(bridge.stopBackendWriter(record)).rejects.toThrow('SDK stop returned an error')
    expect(release).toHaveBeenCalledTimes(closed ? 1 : 0)
  })
})

describe('complete run projections', () => {
  it('keeps the full tool count in completion notices beyond the former 80-tool window', () => {
    const run = { tools: Array.from({ length: 81 }, (_, id) => ({ toolCallId: String(id) })), agentStartedAt: 1 }
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      notificationSessionContext: () => ({}), notificationRun: () => run
    }) as { sessionCompletionNotice(record: BackendRecord): { toolCount?: number } }
    expect(bridge.sessionCompletionNotice(backend()).toolCount).toBe(81)
  })

  it('passes an unbounded query to recovery storage and retains explicit caller limits', async () => {
    const list = vi.fn(() => [])
    const bridge = Object.assign(Object.create(AgentBridge.prototype), { runStore: { list } }) as AgentBridge
    await expect(bridge.getRunRecoveryCandidates()).resolves.toEqual([])
    expect(list).toHaveBeenLastCalledWith({})
    await bridge.getRunRecoveryCandidates({ limit: 2 })
    expect(list).toHaveBeenLastCalledWith({ limit: 2 })
  })
})

describe('history UI deadlines and independent command reads', () => {
  it('ends only the UI wait while retaining the original writer Promise', async () => {
    vi.useFakeTimers()
    try {
      let finish!: () => void
      const original = new Promise<void>(resolve => { finish = resolve })
      const record = { client: {}, historyStop: { client: {}, promise: original } } as unknown as BackendRecord
      const retain = vi.fn()
      const bridge = Object.assign(Object.create(AgentBridge.prototype), {
        stopBackendWriter: vi.fn(() => original), retainStoppingBackend: retain
      }) as { stopHistoryWriter(record: BackendRecord): Promise<void> }
      const result = bridge.stopHistoryWriter(record).catch(error => error)
      await vi.advanceTimersByTimeAsync(5_001)
      expect(await result).toMatchObject({ message: expect.stringContaining('Timed out') })
      expect((await result).closeUnknown).toBeUndefined()
      expect(retain).not.toHaveBeenCalled()
      expect(record.historyStop!.promise).toBe(original)
      finish()
      await original
    } finally { vi.useRealTimers() }
  })

  it('retains each real read through shutdown without a same-kind busy gate', async () => {
    let finish!: () => void
    const original = new Promise<string>(resolve => { finish = () => resolve('first') })
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      retire: vi.fn(), toolPermissionStore: { shutdown: vi.fn(async () => {}) }
    }) as { withSessionCommandRead<T>(read: () => Promise<T>): Promise<T>; shutdownServices(): Promise<void> }
    const first = bridge.withSessionCommandRead(() => original)
    await expect(bridge.withSessionCommandRead(async () => 'second')).resolves.toBe('second')
    let closed = false
    const shutdown = bridge.shutdownServices().then(() => { closed = true })
    await Promise.resolve(); await Promise.resolve()
    expect(closed).toBe(false)
    finish()
    await expect(first).resolves.toBe('first')
    await shutdown
    expect(closed).toBe(true)
  })
})

describe('completed receipt failures stay source-local', () => {
  it.each(['lookup', 'transaction'])('admits new sources after %s failure and retains exact replay identities', failure => {
    const bridge = create(), first = backend(), second = backend()
    const archive: ToolReceiptArchive = {
      has: vi.fn(() => { if (failure === 'lookup') throw new Error('query failed'); return false }),
      remember: vi.fn(() => { throw new Error('transaction failed') }), forget: vi.fn(), close: vi.fn()
    }
    bridge.configureToolReceiptArchive(archive)
    if (failure === 'transaction') {
      for (let i = 0; i < 384; i++) first.nativeToolReceipts!.set(`prior-${i}`, {
        name: 'read', state: 'ended', usageConsumed: true, rootId: `prior-${i}`, runId: 'run', backendId: 'backend'
      })
    }
    for (let i = 0; i < 700; i++) expect(bridge.prepareToolReceipt(first, `call-${i}`)).toBe(true)
    for (let i = 0; i < 700; i++) expect(bridge.prepareToolReceipt(first, `call-${i}`)).toBe(false)
    expect(bridge.prepareToolReceipt(second, 'call-0')).toBe(true)
    expect(bridge.prepareToolReceipt(second, 'call-0')).toBe(false)
    if (failure === 'transaction') expect(first.nativeToolReceipts!.size).toBe(384)
  })
})
