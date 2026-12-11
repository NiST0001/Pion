import { describe, expect, it } from 'vitest'
import { createNativeP4AuthController, type NativeP4AuthController, type NativeP4AuthSourceSnapshot } from '../../../../src/host/native/business/auth'
import type { NativeP4AuthState } from '../../../../src/shared/desktop-protocol/native-p4-auth'
import { parseNativeP4ModelsArgs } from '../../../../src/shared/desktop-protocol/native-p4-models'

function fixture(withExternal = true) {
  let resolve!: () => void
  let cancelled = 0
  let replies = 0
  let begins = 0
  const completion = new Promise<void>(done => { resolve = done })
  let snapshot: NativeP4AuthSourceSnapshot = { receipt: {}, state: null, challenge: null }
  const controller = createNativeP4AuthController({
    assertOwner() {},
    ...(withExternal ? { openExternal: async (_url: string, assertOwner: () => void) => { assertOwner() } } : {}),
    readProviders: () => [{ id: 'exact-provider', authMethods: [{ type: 'oauth', interactive: true }, { type: 'api_key', interactive: true }] }],
    begin(_kind, provider, authType, operationId) {
      begins++
      snapshot = { receipt: {}, state: { operationId, providerId: provider, providerName: 'Display label', authType,
        phase: 'waiting', message: 'waiting', startedAt: 1, links: [{ url: 'https://example.invalid/login', label: 'login' }] },
        challenge: { receipt: {}, requestId: 'original-request', method: 'input', title: 'Code', secret: true } }
      return { completion, read: () => snapshot, cancel() { cancelled++ }, reply() { replies++ } }
    }
  })
  return { controller, resolve, snapshot: () => snapshot, begins: () => begins, cancelled: () => cancelled, replies: () => replies }
}

describe('native global provider authentication', () => {
  it('keeps ordinary state snapshots lazy and public', () => {
    const f = fixture()
    expect(f.controller.read().phase).toBe('idle')
    expect(f.begins()).toBe(0)
    const state = f.controller.begin('login', 'exact-provider', 'oauth')
    if (!('scope' in state)) throw new Error('Expected auth state from the healthy source')
    expect(state.scope).toBe('global')
    expect(state.challenge?.secret).toBe(true)
    expect(JSON.stringify(state)).not.toContain('https://')
    expect(JSON.stringify(state)).not.toContain('receipt')
  })
  it('orders reply and observer samples even when a synchronous push precedes the begin reply', async () => {
    let finish!: () => void
    const completion = new Promise<void>(resolve => { finish = resolve })
    const samples: NativeP4AuthState[] = []
    const controller: NativeP4AuthController = createNativeP4AuthController({
      assertOwner() {},
      readProviders: () => [{ id: 'provider', authMethods: [] }],
      changed: () => { samples.push(controller.read()) },
      begin: () => {
        samples.push(controller.read())
        return { completion, read: () => { throw new Error('Logout has no challenge source') }, cancel() {}, reply() {} }
      }
    })
    const idle = controller.read()
    const started = controller.begin('logout', 'provider', 'oauth')
    expect(samples[0].operationId).toBeNull()
    expect(samples[0].revision!).toBeGreaterThan(idle.revision!)
    if (!('scope' in started)) throw new Error('Expected auth state')
    expect(started.revision!).toBeGreaterThan(samples[0].revision!)
    expect(() => controller.cancel(started.operationId!)).toThrow('Logout cannot be cancelled')
    expect(controller.read().actualPending).toBe(true)
    finish()
    await completion
    expect(samples[1]).toMatchObject({ phase: 'completed', actualPending: false })
    expect(samples[1].revision!).toBeGreaterThan(started.revision!)
  })
  it('holds the actual service Promise after cancel and retirement', async () => {
    const f = fixture()
    const state = f.controller.begin('login', 'exact-provider', 'oauth')
    if (!('scope' in state)) throw new Error('Expected auth state')
    expect(f.controller.cancel(state.operationId!)).toMatchObject({ actualPending: true })
    expect(() => f.controller.begin('logout', 'exact-provider', 'oauth')).toThrow('pending')
    let closed = false
    const shutdown = f.controller.shutdown().then(() => { closed = true })
    await Promise.resolve()
    expect(closed).toBe(false)
    expect(f.cancelled()).toBeGreaterThan(0)
    expect(() => f.controller.read()).toThrow('retired')
    f.resolve()
    await shutdown
    expect(closed).toBe(true)
  })
  it('rejects replaced original challenge receipts despite an identical id', () => {
    const f = fixture()
    f.controller.begin('login', 'exact-provider', 'oauth')
    f.snapshot().challenge!.receipt = {}
    expect(() => f.controller.reply(f.controller.read().operationId!, 'original-request', 'private code')).toThrow('expired')
    expect(f.replies()).toBe(0)
  })
  it('does not project explicit sensitive replies into future state', () => {
    const f = fixture()
    f.controller.begin('login', 'exact-provider', 'oauth')
    f.controller.reply(f.controller.read().operationId!, 'original-request', 'private code')
    expect(f.replies()).toBe(1)
    expect(JSON.stringify(f.controller.read())).not.toContain('private code')
  })
  it('allows OAuth with a manually copyable link when the URL port is absent', async () => {
    const f = fixture(false)
    expect(f.controller.read().openUrlAvailability).toBe('unsupported')
    const state = f.controller.begin('login', 'exact-provider', 'oauth')
    if (!('scope' in state)) throw new Error('Expected auth state')
    expect(state.links[0].label).toBe('https://example.invalid/login')
    expect(f.begins()).toBe(1)
    await expect(f.controller.openUrl(state.operationId!, state.links[0].id)).rejects.toThrow('unsupported')
    f.resolve(); await f.controller.shutdown()
  })
  it('routes API-key prompts through the original global challenge without requiring a URL port', async () => {
    const f = fixture(false)
    expect(f.controller.read().providers?.[0]).toMatchObject({ oauthInteractive: true, apiKeyInteractive: true })
    const state = f.controller.begin('login', 'exact-provider', 'api_key')
    if (!('scope' in state)) throw new Error('Expected auth state')
    expect(state).toMatchObject({ authType: 'api_key', actualPending: true, scope: 'global' })
    expect(state.challenge?.secret).toBe(true)
    expect(state.links).toEqual([])
    // Synthetic fixture input; no credential files or real authentication.
    f.controller.reply(state.operationId!, 'original-request', 'fixture-only-response')
    expect(f.replies()).toBe(1)
    expect(JSON.stringify(f.controller.read())).not.toContain('fixture-only-response')
    expect(f.controller.cancel(state.operationId!)).toMatchObject({ actualPending: true })
    let closed = false
    const shutdown = f.controller.shutdown().then(() => { closed = true })
    await Promise.resolve()
    expect(closed).toBe(false)
    f.resolve()
    await shutdown
    expect(closed).toBe(true)
  })
  it('rejects an API-key challenge whose original facade switched auth type', () => {
    const f = fixture(false)
    f.controller.begin('login', 'exact-provider', 'api_key')
    f.snapshot().state!.authType = 'oauth'
    expect(() => f.controller.reply(f.controller.read().operationId!, 'original-request', 'fixture-only-response')).toThrow('expired')
    expect(f.replies()).toBe(0)
  })
  it('retains the original source guard across cached reads and rejects replacement at eventual helper completion', async () => {
    let finish!: () => void
    const helper = new Promise<void>(resolve => { finish = resolve })
    let guard!: () => void
    let source!: NativeP4AuthSourceSnapshot
    const controller = createNativeP4AuthController({ assertOwner() {},
      readProviders: () => [{ id: 'provider', authMethods: [{ type: 'oauth', interactive: true }] }],
      openExternal: async (_url, assertCurrent) => { guard = assertCurrent; guard(); await helper; guard() },
      begin(_operation, providerId, authType, operationId) {
        source = { receipt: {}, state: { operationId, providerId, providerName: 'Provider', authType, phase: 'waiting', message: '', startedAt: 1,
          links: [{ url: 'https://example.invalid/login', label: 'Login' }] }, challenge: null }
        return { completion: new Promise<void>(() => {}), read: () => source, cancel() {}, reply() {} }
      } })
    const state = controller.begin('login', 'provider', 'oauth')
    if (!('scope' in state)) throw new Error('Expected auth state')
    const work = controller.openUrl(state.operationId!, state.links[0].id)
    const failed = expect(work).rejects.toThrow('expired')
    await Promise.resolve()
    controller.read()
    expect(() => guard()).not.toThrow()
    source.receipt = {} // Same public ids/URL retain no authority after original event receipt changes.
    expect(() => guard()).toThrow('expired')
    finish(); await failed
  })
  it('keeps exact auth types distinct from provider display labels', () => {
    const f = fixture()
    expect(() => f.controller.begin('login', 'Display label', 'oauth')).toThrow('unavailable')
    expect(parseNativeP4ModelsArgs('login', { provider: 'exact-provider', authType: 'api_key' })).toEqual({ provider: 'exact-provider', authType: 'api_key' })
    expect(() => parseNativeP4ModelsArgs('login', { provider: 'exact-provider', authType: 'display-label' })).toThrow()
    expect(() => parseNativeP4ModelsArgs('cancelAuth', {})).toThrow()
    expect(() => parseNativeP4ModelsArgs('openAuthUrl', { operationId: 'a', linkId: 'b', url: 'https://example.invalid' })).toThrow()
  })
})
