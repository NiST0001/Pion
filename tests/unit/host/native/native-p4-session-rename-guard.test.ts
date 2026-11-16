import { describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'

function fixture() {
  const path = '/sdk/session.jsonl'
  const backend = { key: 'session', cwd: '/project', client: { setSessionName: vi.fn(async () => {}) },
    capability: { quarantined: false }, controlDispatchPromises: new Set<Promise<unknown>>() }
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: new Map([['session', backend]]), backendKeysBySessionPath: new Map([[path, 'session']]),
    sessionManagers: new Map(), sessionManagerSignatures: new Map(), getActiveBackend: () => backend,
    assertHistoryAvailable: vi.fn(), invalidateNotificationName: vi.fn(), backendStillOwned: () => true,
    scheduleCapabilityApplications: vi.fn(), quarantineCapabilityBackend: vi.fn(), refreshSidebarSessions: vi.fn(async () => {})
  })
  const assertCurrent = vi.fn((own?: Promise<unknown>) => {
    if ([...backend.controlDispatchPromises].some(work => work !== own)) throw new Error('Other actual control pending')
  })
  return { path, bridge, backend, assertCurrent }
}

describe('native rename actual SDK invocation guard', () => {
  it('recognizes only its actual capability-control Promise and retains positive completion', async () => {
    const f = fixture(), committed = vi.fn()
    await f.bridge.renameSession('Retained name', f.path, { assertCurrent: f.assertCurrent,
      beforeMutation: f.assertCurrent, committed })
    expect(f.backend.client.setSessionName).toHaveBeenCalledTimes(1)
    expect(f.backend.client.setSessionName).toHaveBeenCalledWith('Retained name')
    expect(committed).toHaveBeenCalledOnce()
    expect(f.bridge.quarantineCapabilityBackend).not.toHaveBeenCalled()
    expect(f.backend.controlDispatchPromises.size).toBe(0)
  })
  it('retires before invocation without quarantining an SDK operation that never started', async () => {
    const f = fixture(), committed = vi.fn()
    let current = true
    f.bridge.invalidateNotificationName.mockImplementation(() => { current = false })
    const check = (own?: Promise<unknown>) => { f.assertCurrent(own); if (!current) throw new Error('Selection retired') }
    await expect(f.bridge.renameSession('Retired name', f.path, { assertCurrent: check,
      beforeMutation: check, committed })).rejects.toThrow('Selection retired')
    expect(f.backend.client.setSessionName).not.toHaveBeenCalled()
    expect(committed).not.toHaveBeenCalled()
    expect(f.bridge.quarantineCapabilityBackend).not.toHaveBeenCalled()
    expect(f.backend.controlDispatchPromises.size).toBe(0)
  })
})
