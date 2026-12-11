import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import type { BackendRecord } from '../../../src/main/agent/types'
import { stopWithProcessExitBarrier } from '../../../src/main/process-exit'

vi.mock('../../../src/main/process-exit', () => ({ prepareProcessStart: vi.fn(), stopWithProcessExitBarrier: vi.fn() }))

describe('final A/B actual operation ownership', () => {
  it('releases a settled capability rejection even with the legacy closeUnknown tag', async () => {
    const backend = { client: {}, capability: {} } as BackendRecord
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      backendStillOwned: () => true, scheduleCapabilityApplications: vi.fn()
    }) as { capabilityControl<T>(backend: BackendRecord, operation: () => Promise<T>): Promise<T> }
    const failure = Object.assign(new Error('setter rejected'), { closeUnknown: true })
    await expect(bridge.capabilityControl(backend, async () => { throw failure })).rejects.toBe(failure)
    expect(backend.controlDispatchPromises?.size).toBe(0)
    expect(backend.capability).not.toHaveProperty('quarantined')
    await expect(bridge.capabilityControl(backend, async () => 'next explicit choice')).resolves.toBe('next explicit choice')
  })

  it('keeps the real capability operation pending until settlement', async () => {
    const backend = { client: {}, capability: {} } as BackendRecord
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      backendStillOwned: () => true, scheduleCapabilityApplications: vi.fn()
    }) as { capabilityControl<T>(backend: BackendRecord, operation: () => Promise<T>): Promise<T> }
    let finish!: () => void
    const actual = new Promise<void>(resolve => { finish = resolve })
    const result = bridge.capabilityControl(backend, () => actual)
    await Promise.resolve()
    expect(backend.controlDispatchPromises?.size).toBe(1)
    finish()
    await result
    expect(backend.controlDispatchPromises?.size).toBe(0)
  })

  it('does not turn a settled tagged RPC failure into a second process quarantine', async () => {
    vi.mocked(stopWithProcessExitBarrier).mockResolvedValueOnce(undefined)
    const closedRpc = Promise.reject(Object.assign(new Error('RPC rejected'), { closeUnknown: true }))
    const release = vi.fn()
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      pendingWriterOperations: () => [closedRpc], releaseStoppedBackend: release, retainStoppingBackend: vi.fn()
    }) as { stopBackendWriter(backend: BackendRecord): Promise<void> }
    const backend = { client: {} } as BackendRecord
    await expect(bridge.stopBackendWriter(backend)).resolves.toBeUndefined()
    expect(release).toHaveBeenCalledExactlyOnceWith(backend)
  })

  it('allows an owned runtime while another source owns New or rewind work', () => {
    const backend = { capability: {} } as BackendRecord
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      nativeBackendRunning: () => true,
      newSessionInFlight: new Promise<void>(() => {}), messageRevertInFlight: true, providerReloading: true
    }) as { nativeBackendAvailable(backend: BackendRecord): boolean }
    expect(bridge.nativeBackendAvailable(backend)).toBe(true)
    backend.capability!.applyPromise = new Promise<void>(() => {})
    expect(bridge.nativeBackendAvailable(backend)).toBe(false)
  })
})
