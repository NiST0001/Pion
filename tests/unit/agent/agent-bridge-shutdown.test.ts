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
function fixture(child: Child | null, hostServicesClosing = true) {
  const pool = new BackendPool()
  const client = { process: child, stop: vi.fn(async () => { client.process = null }) }
  const backend = { key: 'fixture', cwd: '/fixture/project', client, phase: 'running', startPromise: Promise.resolve() } as unknown as BackendRecord
  pool.add(backend)
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: pool, backendKeysBySessionPath: new Map(), sessionSelectionGeneration: 0,
    hostServicesClosing, pendingRequests: { getToolPermissionRequests: () => [], clearAll: vi.fn() },
    pushSessionInfo: vi.fn(async () => {}),
    clearBackendToolPermissionRequests: vi.fn(), clearBackendExtensionUiRequests: vi.fn(),
    cancelModelProviderAuth: vi.fn(), markSubagentBackendGone: vi.fn(),
    interruptBackendRuns: vi.fn(async () => {}), pushRunningSessionPaths: vi.fn(), setStatus: vi.fn(),
    pushRunCheckpoint: vi.fn(), runStore: { flush: vi.fn(async () => {}) },
    toolPermissionStore: { shutdown: vi.fn(async () => {}) }
  }) as AgentBridge
  return { bridge, client, backend, pool }
}

it.each([false, true])('allows explicit workspace restart after confirmed shutdown (stop rejected: %s)', async rejected => {
  const child = new Child(), h = fixture(child, false)
  if (rejected) h.client.stop.mockRejectedValueOnce(new Error('ordinary stop error'))
  const start = () => h.bridge.withSessionOperation(() => h.bridge.start(h.backend.cwd))
  const stopped = h.bridge.stop()
  await expect(start()).rejects.toThrow('宿主正在关闭')
  child.exit(); child.close()
  if (rejected) await expect(stopped).rejects.toMatchObject({ closeUnknown: false })
  else await stopped
  expect(h.pool.size).toBe(0)
  await expect(start()).resolves.toBeUndefined()
  expect(h.client.stop).toHaveBeenCalledOnce()
  h.bridge.retire()
  await expect(start()).rejects.toThrow('宿主正在关闭')
})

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
  await expect(h.bridge.start(h.backend.cwd)).rejects.toThrow('宿主正在关闭')
})

it('does not erase an older unknown process when a new process in the same cwd closes', async () => {
  const child = new Child(), h = fixture(child)
  const old = { ...h.backend, key: 'older-process', client: { process: null, stop: vi.fn() } } as unknown as BackendRecord
  h.pool.add(old)
  const stopped = h.bridge.stop()
  child.exit(); child.close()
  await expect(stopped).rejects.toMatchObject({ closeUnknown: true })
  expect(h.pool.get(old.key)).toBe(old)
  expect(old.historyStopFailed).toBe(true)
  expect(h.pool.get(h.backend.key)).toBeUndefined()
  expect(old.client.stop).not.toHaveBeenCalled()
})

it('retains the original process mismatch when the captured child closes during replacement', async () => {
  const child = new Child(), h = fixture(child, false)
  const replacement = new Child()
  h.client.stop.mockImplementationOnce(async () => {
    h.client.process = replacement
    child.exit(); child.close()
  })
  await expect(h.bridge.stop()).rejects.toMatchObject({ closeUnknown: true })
  expect(h.pool.get(h.backend.key)).toBe(h.backend)
  expect(h.backend.historyStopFailed).toBe(true)
  expect(h.client.process).toBe(replacement)
  expect(h.client.stop).toHaveBeenCalledOnce()
  await expect(h.bridge.start(h.backend.cwd)).rejects.toThrow('宿主正在关闭')
})

it('retains the same failed permanent stop instead of clearing a lost writer receipt on retry', async () => {
  const h = fixture(null)
  const stopped = h.bridge.stop()
  await expect(stopped).rejects.toThrow(/unknown|未核验/)
  expect(h.bridge.stop()).toBe(stopped)
  await expect(h.bridge.stop()).rejects.toThrow(/unknown|未核验/)
  expect(h.client.stop).not.toHaveBeenCalled()
})
