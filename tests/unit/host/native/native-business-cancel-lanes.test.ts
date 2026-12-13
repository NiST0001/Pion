import { describe, expect, it, vi } from 'vitest'
import { createNativeBusinessService } from '../../../../src/host/native/business/registry'
import { createNativeP4ModelsDomain } from '../../../../src/host/native/business/models'
import { createNativeP4AuthController, type NativeP4AuthSourceSnapshot } from '../../../../src/host/native/business/auth'
import type { NativeBusinessContext, NativeBusinessDomain } from '../../../../src/host/native/business/types'
import { DEFAULT_SUBAGENT_SETTINGS } from '../../../../src/shared/subagents'

function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(done => { resolve = done })
  return { promise, resolve }
}
const target = { cwd: '/project', sessionPath: '/project/session.jsonl', sessionId: 'session', selectionRevision: 1 }
const request = (domain: string, operation: string, intentRevision: number, args: unknown = {}, scope: typeof target | null = target) =>
  JSON.stringify({ domain, operation, intentRevision, args, target: scope })
const compose = (domains: NativeBusinessDomain[]) => createNativeBusinessService({ domains, ownerId: 1, assertCurrent() {}, assertTarget() {} })

describe('native host-derived cancellation lanes', () => {
  it('admits cancel during the original start Promise and preserves its guard/high water and shutdown slot', async () => {
    const start = deferred(), entered = deferred()
    let original!: NativeBusinessContext
    const adapter: NativeBusinessDomain = { domain: 'workflows', operations: ['verification.start', 'verification.cancel', 'verification.list'],
      execute: vi.fn(async (op, _args, context) => {
        if (op === 'verification.start') { original = context; entered.resolve(); await start.promise; context.assertCurrent() }
        return { accepted: op }
      }) }
    const service = compose([adapter])
    const running = service.request(request('workflows', 'verification.start', 10))
    await entered.promise
    await expect(service.request(request('workflows', 'verification.cancel', 11, { id: 'run', expectedRevision: 1 }))).resolves.toMatchObject({ payload: { accepted: 'verification.cancel' } })
    // Control high water never retires the original start scope.
    expect(() => original.assertCurrent()).not.toThrow()
    await expect(service.request(request('workflows', 'verification.list', 12))).resolves.toMatchObject({ payload: { accepted: 'verification.list' } })
    expect(() => original.assertCurrent()).not.toThrow()
    expect(() => service.request(request('workflows', 'verification.cancel', 11))).toThrow('Stale')
    expect(service.operationPending).toBe(true)
    start.resolve(); await running
    await service.shutdown()
  })

  it('keeps an ordinary model read scope alive while global cached auth state uses its own lane', async () => {
    const hold = deferred(), entered = deferred()
    let original!: NativeBusinessContext
    const models = createNativeP4ModelsDomain({
      captureExisting: (_target, context) => {
        original = context
        return { backendId: 'backend', assertCurrent: context.assertCurrent,
          read: async () => { entered.resolve(); await hold.promise; context.assertCurrent(); return { models: [], thinkingLevels: [], selected: null, thinking: null } },
          setModel: async () => {}, setThinking: async () => {} }
      },
      readProviders: async () => null, readSubagentModels: async () => null, setProviderVisible: async () => {},
      subagents: { get: async () => ({ ...DEFAULT_SUBAGENT_SETTINGS }) }, setSubagentSettings: async patch => ({ ...DEFAULT_SUBAGENT_SETTINGS, ...patch })
    })
    const service = compose([models])
    const reading = service.request(request('models', 'snapshot', 1))
    await entered.promise
    await expect(service.request(request('models', 'authState', 2, {}, null))).resolves.toMatchObject({ payload: { availability: 'unsupported' } })
    expect(() => original.assertCurrent()).not.toThrow()
    expect(() => service.request(request('models', 'snapshot', 3))).toThrow('pending')
    hold.resolve(); await expect(reading).resolves.toMatchObject({ payload: { backendId: 'backend' } })
    await service.shutdown()
  })

  it('admits cached auth reads and cancel/reply control while an owned OAuth opener holds its actual Promise', async () => {
    const sdk = deferred(), opener = deferred(), opened = deferred()
    let source!: NativeP4AuthSourceSnapshot
    const cancelSdk = vi.fn(), cancelExternal = vi.fn(), reply = vi.fn()
    const auth = createNativeP4AuthController({ assertOwner() {}, cancelExternal,
      readProviders: () => [{ id: 'provider', authMethods: [{ type: 'oauth', interactive: true }] }],
      openExternal: (_url, guard) => { guard(); opened.resolve(); return opener.promise },
      begin(_operation, providerId, authType, operationId) {
        source = { receipt: {}, state: { operationId, providerId, providerName: 'Provider', authType, phase: 'waiting', message: '', startedAt: 1,
          links: [{ url: 'https://example.invalid/login', label: 'Login' }] },
          challenge: { receipt: {}, requestId: 'challenge', method: 'input', title: 'Code', secret: true } }
        return { completion: sdk.promise, read: () => source, cancel: cancelSdk, reply }
      } })
    const models = createNativeP4ModelsDomain({ auth, captureExisting: () => null, readProviders: async () => null,
      readSubagentModels: async () => null, setProviderVisible: async () => {},
      subagents: { get: async () => ({ ...DEFAULT_SUBAGENT_SETTINGS }) }, setSubagentSettings: async patch => ({ ...DEFAULT_SUBAGENT_SETTINGS, ...patch }) })
    const service = compose([models])
    const send = (operation: string, n: number, args: unknown = {}) => service.request(request('models', operation, n, args, null))
    const login = await send('login', 1, { provider: 'provider', authType: 'oauth' })
    const state = login.payload as ReturnType<typeof auth.read>
    const opening = send('openAuthUrl', 2, { operationId: state.operationId, linkId: state.links[0].id })
    await opened.promise
    await expect(send('authState', 3)).resolves.toMatchObject({ payload: { actualPending: true, phase: 'waiting' } })
    expect(() => send('openAuthUrl', 4, { operationId: state.operationId, linkId: state.links[0].id })).toThrow('pending')
    await expect(send('replyAuth', 4, { operationId: state.operationId, requestId: 'challenge', value: 'PRIVATE' })).resolves.toMatchObject({ payload: { actualPending: true } })
    expect(reply).toHaveBeenCalledTimes(1)
    await expect(send('cancelAuth', 5, { operationId: state.operationId })).resolves.toMatchObject({ payload: { actualPending: true, phase: 'cancelling' } })
    await send('cancelAuth', 6, { operationId: state.operationId })
    expect(cancelSdk).toHaveBeenCalledTimes(1); expect(cancelExternal).toHaveBeenCalledTimes(1)
    // Neither a completed cancel RPC nor a cached read proves SDK/helper close.
    expect(auth.read().actualPending).toBe(true)
    await expect(send('logout', 7, { provider: 'provider' })).rejects.toThrow('pending')
    let closed = false
    const closing = service.shutdown().then(() => { closed = true })
    const completed = expect(opening).resolves.toMatchObject({ operation: 'openAuthUrl', payload: { operationCompleted: true } })
    sdk.resolve(); await Promise.resolve(); expect(closed).toBe(false)
    opener.resolve(); await completed; await closing
    expect(cancelSdk).toHaveBeenCalledTimes(1); expect(cancelExternal).toHaveBeenCalledTimes(1)
  })
})
