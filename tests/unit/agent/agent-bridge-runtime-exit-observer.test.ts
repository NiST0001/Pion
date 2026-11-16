import { EventEmitter } from 'node:events'
import { expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../src/main/agent/backend-pool'
import { LiveSessionProjection } from '../../../src/main/agent/live-session-state'
import type { BackendRecord } from '../../../src/main/agent/types'

class Child extends EventEmitter {
  exitCode: number | null = null
  signalCode: string | null = null
  stdio: { closed: boolean }[]
  constructor(pipes: number) {
    super()
    this.stdio = Array.from({ length: pipes }, () => ({ closed: false }))
  }
  exit() { this.exitCode = 0; this.emit('exit', 0, null) }
  close() { this.stdio.forEach(pipe => { pipe.closed = true }); this.emit('close', 0, null) }
}
function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(done => { resolve = done })
  return { promise, resolve }
}
function fixture(pipes: number) {
  const child = new Child(pipes)
  const client = { process: child as Child | null, stop: vi.fn(async () => {}) }
  const backend = { key: 'fixture', cwd: '/fixture/project', client, liveState: new LiveSessionProjection(),
    usageBackendId: 'usage-old' } as unknown as BackendRecord
  const pool = new BackendPool()
  pool.add(backend)
  const markBackendGone = vi.fn(), revokeBackend = vi.fn()
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: pool, subagentSessionStore: { markBackendGone }, computerUseAgent: { revokeBackend }
  }) as AgentBridge
  const internal = bridge as unknown as { observeSubagentProcessExit(backend: BackendRecord): void }
  const observe = () => internal.observeSubagentProcessExit(backend)
  return { child, client, backend, pool, markBackendGone, revokeBackend, observe }
}
async function flush() { for (let i = 0; i < 10; i++) await Promise.resolve() }

it.each([3, 4])('observes the captured %i-pipe child through exit, every pipe close and owned operations', async pipes => {
  const h = fixture(pipes), rpc = deferred(), stop = deferred()
  h.backend.runCompletionPromise = rpc.promise
  h.backend.historyStop = { client: h.backend.client, promise: stop.promise }
  h.observe()
  expect(h.child.listenerCount('exit')).toBe(1)
  expect(h.child.listenerCount('close')).toBe(1)
  expect(h.markBackendGone).not.toHaveBeenCalled()
  // SDK stop may clear its handle before this captured child actually exits.
  h.client.process = null
  h.child.exit()
  expect(h.revokeBackend).toHaveBeenCalledExactlyOnceWith('usage-old')
  expect(h.markBackendGone).toHaveBeenCalledExactlyOnceWith(h.backend.liveState!.backendId, false)
  h.child.stdio.slice(0, -1).forEach(pipe => { pipe.closed = true })
  await flush()
  expect(h.markBackendGone).toHaveBeenCalledTimes(1)
  h.child.close()
  await flush()
  expect(h.markBackendGone).toHaveBeenCalledTimes(1)
  rpc.resolve()
  await flush()
  expect(h.markBackendGone).toHaveBeenCalledTimes(1)
  stop.resolve()
  await flush()
  expect(h.markBackendGone).toHaveBeenLastCalledWith(h.backend.liveState!.backendId, true)
  expect(h.markBackendGone).toHaveBeenCalledTimes(2)
  expect(h.client.stop).not.toHaveBeenCalled()
})

it('late old-child closure retires only its captured backend and leaves the replacement intact', async () => {
  const h = fixture(4), pending = deferred()
  h.backend.runCompletionPromise = pending.promise
  h.observe()
  const replacement = { ...h.backend, client: { ...h.client, process: new Child(4) },
    liveState: new LiveSessionProjection(), usageBackendId: 'usage-new' } as unknown as BackendRecord
  h.pool.delete(h.backend.key)
  h.pool.add(replacement)
  const oldId = h.backend.liveState!.backendId
  expect(replacement.liveState!.backendId).not.toBe(oldId)
  h.child.exit(); h.child.close()
  await flush()
  expect(h.markBackendGone).toHaveBeenCalledExactlyOnceWith(oldId, false)
  pending.resolve()
  await flush()
  expect(h.markBackendGone.mock.calls).toEqual([[oldId, false], [oldId, true]])
  expect(h.revokeBackend).toHaveBeenCalledExactlyOnceWith('usage-old')
  expect(h.pool.get(replacement.key)).toBe(replacement)
  expect(replacement.client.stop).not.toHaveBeenCalled()
})

it.each([2, 5])('rejects an unreviewed %i-pipe process layout', async pipes => {
  const h = fixture(pipes)
  h.observe()
  expect(h.child.listenerCount('exit')).toBe(0)
  expect(h.child.listenerCount('close')).toBe(0)
  h.child.exit(); h.child.close()
  await flush()
  expect(h.markBackendGone).not.toHaveBeenCalled()
  expect(h.revokeBackend).not.toHaveBeenCalled()
})

it('retains unknown closure when an owned operation reports closeUnknown', async () => {
  const h = fixture(4)
  h.backend.runCompletionPromise = Promise.reject(Object.assign(new Error('unknown operation close'), { closeUnknown: true }))
  h.observe()
  h.child.exit(); h.child.close()
  await flush()
  expect(h.markBackendGone).toHaveBeenCalledExactlyOnceWith(h.backend.liveState!.backendId, false)
})
