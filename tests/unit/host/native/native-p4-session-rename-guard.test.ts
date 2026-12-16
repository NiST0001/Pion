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
  it('names the selected running writer while another session is active', async () => {
    const { bridge, path, backend } = fixture()
    const target = { cwd: backend.cwd, sessionPath: path, sessionId: 'selected', selectionRevision: 2 }
    const other = { client: { setSessionName: vi.fn() } }
    Object.assign(bridge, { win: { webContents: { id: 1 } }, activeSessionPath: '/sdk/other.jsonl', getActiveBackend: () => other })
    Object.assign(backend, { sessionPath: path, phase: 'running', busy: true })
    const state = { sessionId: target.sessionId, sessionFile: path, isStreaming: true, pendingMessageCount: 1 }
    Object.assign(backend.client, { getState: async () => state })
    const capture = () => bridge.captureNativeSessionIntent(target, 1, () => {})
    const hooks = { beforeMutation: vi.fn(), committed: vi.fn() }
    const lease = capture()
    expect(lease.noActiveWriter).toBe(true)
    await lease.rename('后台标题', hooks)
    expect(backend.client.setSessionName).toHaveBeenCalledExactlyOnceWith('后台标题')
    expect(other.client.setSessionName).not.toHaveBeenCalled()
    expect(hooks.committed).toHaveBeenCalledOnce()
    state.sessionId = 'replacement'
    await expect(capture().rename('过期标题', hooks)).rejects.toThrow('identity changed')
    expect(hooks.beforeMutation).toHaveBeenCalledOnce()
  })

  it('recognizes only its actual capability-control Promise and retains positive completion', async () => {
    const f = fixture(), committed = vi.fn()
    await f.bridge.renameSession('Retained name', f.path, { source: { cwd: f.backend.cwd, sessionId: 'selected' }, assertCurrent: f.assertCurrent,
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
    await expect(f.bridge.renameSession('Retired name', f.path, { source: { cwd: f.backend.cwd, sessionId: 'selected' }, assertCurrent: check,
      beforeMutation: check, committed })).rejects.toThrow('Selection retired')
    expect(f.backend.client.setSessionName).not.toHaveBeenCalled()
    expect(committed).not.toHaveBeenCalled()
    expect(f.bridge.quarantineCapabilityBackend).not.toHaveBeenCalled()
    expect(f.backend.controlDispatchPromises.size).toBe(0)
  })
})
