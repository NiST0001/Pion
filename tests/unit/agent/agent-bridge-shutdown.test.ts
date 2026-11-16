import { EventEmitter } from 'node:events'
import { expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../src/main/agent/backend-pool'
import type { BackendRecord } from '../../../src/main/agent/types'

class Child extends EventEmitter {
  exitCode: number | null = null
  signalCode: string | null = null
  stdio = [{ closed: false }, { closed: false }, { closed: false }]
  exit() { this.exitCode = 0; this.emit('exit', 0, null) }
  close() { this.stdio.forEach(pipe => { pipe.closed = true }); this.emit('close', 0, null) }
}
function fixture(child: Child | null) {
  const pool = new BackendPool()
  const client = { process: child, stop: vi.fn(async () => { client.process = null }) }
  const backend = { key: 'fixture', cwd: '/fixture/project', client, phase: 'running', startPromise: Promise.resolve() } as unknown as BackendRecord
  pool.add(backend)
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: pool, backendKeysBySessionPath: new Map(), sessionSelectionGeneration: 0,
    hostServicesClosing: true, pendingRequests: { getToolPermissionRequests: () => [], clearAll: vi.fn() },
    revokeComputerUseAgent: vi.fn(), cancelModelProviderAuth: vi.fn(), markSubagentBackendGone: vi.fn(),
    interruptBackendRuns: vi.fn(async () => {}), pushRunningSessionPaths: vi.fn(), setStatus: vi.fn(),
    pushRunCheckpoint: vi.fn(), runStore: { flush: vi.fn(async () => {}) },
    toolPermissionStore: { shutdown: vi.fn(async () => {}) }
  }) as AgentBridge
  return { bridge, client, backend, pool }
}

it('permanent host shutdown waits for actual child exit and stdio after SDK stop clears its handle', async () => {
  const child = new Child(), h = fixture(child)
  child.stdio.push({ closed: false })
  const stopped = h.bridge.stop()
  expect(h.bridge.stop()).toBe(stopped)
  let done = false
  void stopped.then(() => { done = true })
  for (let i = 0; i < 20; i++) await Promise.resolve()
  expect(h.client.stop).toHaveBeenCalledOnce()
  expect(done).toBe(false)
  child.exit()
  await Promise.resolve()
  expect(done).toBe(false)
  child.stdio.slice(0, 3).forEach(pipe => { pipe.closed = true })
  await Promise.resolve()
  expect(done).toBe(false)
  child.close()
  await stopped
  expect(done).toBe(true)
})

it('does not erase an older unknown process when a new process in the same cwd closes', async () => {
  const child = new Child(), h = fixture(child)
  const internal = h.bridge as unknown as {
    quarantineBackendStop(backend: BackendRecord): void
    stoppedBackendReservations: Map<BackendRecord, unknown>
  }
  const old = { ...h.backend, key: 'older-process' }
  internal.quarantineBackendStop(old)
  const stopped = h.bridge.stop()
  for (let i = 0; i < 20; i++) await Promise.resolve()
  child.exit(); child.close()
  await expect(stopped).resolves.toBeUndefined()
  expect(internal.stoppedBackendReservations.has(old)).toBe(true)
  expect(internal.stoppedBackendReservations.has(h.backend)).toBe(false)
  await expect(h.bridge.shutdownServices()).rejects.toThrow('未核验')
})

it('rechecks unknown receipts arriving during ingress drain before declaring stores closed', async () => {
  const child = new Child(), h = fixture(child)
  const stopped = h.bridge.stop()
  for (let i = 0; i < 20; i++) await Promise.resolve()
  child.exit(); child.close()
  await stopped
  const internal = h.bridge as unknown as { quarantineBackendStop(backend: BackendRecord): void }
  internal.quarantineBackendStop({ ...h.backend, key: 'late-old-owner' })
  await expect(h.bridge.shutdownServices()).rejects.toThrow('未核验')
})

it('retains the same failed permanent stop instead of clearing a lost writer receipt on retry', async () => {
  const h = fixture(null)
  const stopped = h.bridge.stop()
  await expect(stopped).rejects.toThrow(/unknown|未核验/)
  expect(h.bridge.stop()).toBe(stopped)
  await expect(h.bridge.stop()).rejects.toThrow(/unknown|未核验/)
  expect(h.client.stop).not.toHaveBeenCalled()
})
