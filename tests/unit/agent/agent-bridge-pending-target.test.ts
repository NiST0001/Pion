import { resolve } from 'node:path'
import { expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { parseAgentRequest } from '../../../src/shared/desktop-protocol/agent'

it('locates the owned pending backend across A/B and rejects revoked receipts', async () => {
  const source = (name: string) => {
    const cwd = resolve(`project-${name}`)
    const sessionPath = resolve(`sdk/${name}.jsonl`)
    const state = { sessionId: `session-${name}`, sessionFile: sessionPath }
    const client = { getState: vi.fn(async () => state) }
    const backend = { key: name, phase: 'running', cwd, sessionPath, client, liveState: { backendId: name } }
    const scope = { backend, client, generation: 0 }
    const request = { cwd, sessionPath, timeoutAt: Date.now() + 60_000 }
    return { state, backend, client, pending: { scope, backendKey: name, request } }
  }
  const a = source('a'), b = source('b')
  const permissions = new Map([['pa', a.pending]])
  const questions = new Map([['qb', b.pending]])
  const bridge: AgentBridge = Object.assign(Object.create(AgentBridge.prototype), {
    host: { nativeScopedEvents: true }, activeKey: a.backend.key,
    backendPool: new Map([[a.backend.key, a.backend], [b.backend.key, b.backend]]),
    pendingRequests: { getToolPermission: (id: string) => permissions.get(id), getExtensionUi: (id: string) => questions.get(id) },
  })
  const click = (kind: 'permission' | 'question', requestId: string, backend: typeof a.backend) => ({
    kind, requestId, cwd: backend.cwd, sessionPath: backend.sessionPath,
  })
  const lookup = (input: ReturnType<typeof click>) => bridge.nativePendingTarget(input, () => {}, async () => {})
  const jump = click('question', 'qb', b.backend)
  expect(parseAgentRequest(JSON.stringify({ kind: 'request', id: 1, method: 'pending.target', params: jump })).params).toEqual(jump)
  expect(() => parseAgentRequest(JSON.stringify({ kind: 'request', id: 1, method: 'pending.target',
    params: { ...jump, sessionId: 'peer-guessed-id' } }))).toThrow()
  await expect(lookup(click('question', 'qb', a.backend))).rejects.toThrow('identity unavailable')
  await expect(lookup(jump)).resolves.toEqual({ cwd: b.backend.cwd, sessionPath: b.backend.sessionPath, sessionId: b.state.sessionId })
  expect(a.client.getState).not.toHaveBeenCalled()
  await expect(lookup(click('permission', 'pa', a.backend))).resolves.toMatchObject({ sessionId: a.state.sessionId })

  let finish!: (state: typeof b.state) => void
  b.client.getState.mockImplementationOnce(() => new Promise(resolveState => { finish = resolveState }))
  const inFlight = lookup(jump)
  // A replacement at the same scope and even with the same ID cannot revive this flight.
  questions.set('qb', { ...b.pending })
  finish(b.state)
  await expect(inFlight).rejects.toThrow('identity unavailable')
  questions.delete('qb')
  await expect(lookup(jump)).rejects.toThrow('identity unavailable')
  expect(b.client.getState).toHaveBeenCalledTimes(2)
})
