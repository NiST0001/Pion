import { afterEach, describe, expect, it, vi } from 'vitest'
import { ProviderAuthUi } from '../../../../src/main/agent/provider-auth-ui'
import { PendingRequestStore } from '../../../../src/main/agent/pending-requests'
import type { ProviderAuthOperation } from '../../../../src/main/agent/types'
import type { ModelProviderAuthType } from '../../../../src/shared/types'
import { createNativeP4AuthSourcePorts } from '../../../../src/host/native/business/auth-source'
import { createNativeP4AuthController } from '../../../../src/host/native/business/auth'
import { createNativeP4ModelsDomain } from '../../../../src/host/native/business/models'
import { createNativeBusinessService } from '../../../../src/host/native/business/registry'

function fixture(autoOpenExternal: boolean | null = false) {
  const operation: ProviderAuthOperation = { id: 'original-operation', controller: new AbortController() }
  const pending = new PendingRequestStore({ pushToolPermissionRequests() {}, pushExtensionUiRequests() {} })
  const openExternal = vi.fn(async () => {})
  const sourceObserver = vi.fn()
  let currentOperation: ProviderAuthOperation = operation
  const ui = new ProviderAuthUi({ pendingRequests: pending, getCwd: () => undefined,
    getOperation: () => currentOperation, pushState() {}, openExternal, autoOpenExternal: autoOpenExternal ?? undefined, sourceObserver })
  let finish!: () => void
  const originalPromise = new Promise<void>(resolve => { finish = resolve })
  let alive = true
  const assertOwner = () => { if (!alive) throw new Error('retired') }
  const readProviders = vi.fn(() => [{ id: 'exact', authMethods: [{ type: 'oauth', interactive: true }] }])
  const canonical = {
    login: vi.fn((_provider: string, _authType: ModelProviderAuthType) => originalPromise),
    logout: vi.fn((_provider: string, _authType: ModelProviderAuthType) => originalPromise)
  }

  const ports = createNativeP4AuthSourcePorts({ assertOwner, readProviders, getCurrentOperation: () => currentOperation,
    begin(kind, provider, authType, operationId, register) {
      operation.id = operationId
      register({ operation, ui })
      // Registration precedes every callback and canonical service invocation.
      ui.setState({ operationId, providerId: provider, providerName: 'Display', authType,
        phase: 'waiting', message: 'waiting', startedAt: 1 })
      return canonical[kind](provider, authType)
    }
  })
  return { operation, pending, ui, ports, originalPromise, finish, canonical, readProviders,
    sourceObserver, openExternal, retire: () => { alive = false },
    replaceDeviceCode: (userCode: unknown) => ui.handleEvent(operation, 'exact', 'Display', 'oauth', {
      type: 'device_code', verificationUri: 'https://example.invalid/device', userCode: userCode as string
    }),
    replaceOperation: () => { currentOperation = { id: operation.id, controller: new AbortController() } } }
}
afterEach(() => vi.useRealTimers())

describe('native auth source uses original UI and canonical operation', () => {
  it('reads only materialized catalogue and keeps the actual completion Promise', () => {
    const f = fixture()
    expect(f.ports.readProviders()?.[0].id).toBe('exact')
    expect(f.canonical.login).not.toHaveBeenCalled()
    const source = f.ports.begin('login', 'exact', 'oauth', 'op')
    expect(source.completion).toBe(f.originalPromise)
    expect(f.canonical.login).toHaveBeenCalledOnce()
    const one = source.read(), two = source.read()
    expect(one.receipt).toBe(two.receipt)
    expect(one.state).not.toBe(two.state)
    expect(f.ports.openExternal).toBeUndefined()
    f.finish()
  })
  it.each(['api_key', 'oauth'] as const)('forwards selected %s auth and uses the original private input receipt', async authType => {
    vi.useFakeTimers()
    const f = fixture()
    const source = f.ports.begin('login', 'exact', authType, 'op')
    expect(source.completion).toBe(f.originalPromise)
    expect(source.read().state?.authType).toBe(authType)
    expect(f.canonical.login).toHaveBeenCalledExactlyOnceWith('exact', authType)
    expect(f.openExternal).not.toHaveBeenCalled()
    const answer = f.ui.request('op', { method: 'input', title: 'Private input', secret: true }, [f.operation.controller.signal])
    const challenge = source.read().challenge!
    source.reply(challenge.receipt, { value: 'local-test-input' })
    await expect(answer).resolves.toEqual({ value: 'local-test-input' })
    expect(source.read().challenge).toBeNull()
    expect(JSON.stringify(source.read().state)).not.toContain('local-test-input')
    expect(() => source.reply(challenge.receipt, { value: 'duplicate' })).toThrow('过期')
    f.finish()
  })
  it('consumes exact live Store receipt once and rejects an identical clone', async () => {
    vi.useFakeTimers()
    const f = fixture()
    const source = f.ports.begin('login', 'exact', 'oauth', 'op')
    const answer = f.ui.request('op', { method: 'input', title: 'Code', secret: true }, [f.operation.controller.signal])
    const challenge = source.read().challenge!
    expect(challenge.receipt).toBe(f.pending.getProviderAuthUi(challenge.requestId)!.request)
    expect(() => source.reply({ ...challenge.receipt }, { value: 'local-secret' })).toThrow('过期')
    source.reply(challenge.receipt, { value: 'local-secret' })
    await expect(answer).resolves.toEqual({ value: 'local-secret' })
    expect(source.read().challenge).toBeNull()
    expect(JSON.stringify(source.read().state)).not.toContain('local-secret')
    expect(() => source.reply(challenge.receipt, { value: 'repeat' })).toThrow('过期')
    expect(f.sourceObserver).toHaveBeenCalled()
    f.finish()
  })
  it('keeps exact select values and rejects cancelled or replaced requests', async () => {
    vi.useFakeTimers()
    const f = fixture()
    const source = f.ports.begin('login', 'exact', 'oauth', 'op')
    const answer = f.ui.request('op', { method: 'select', title: 'Choice', options: ['Exact A', 'Exact B'] }, [])
    const receipt = source.read().challenge!.receipt
    expect(() => source.reply(receipt, { value: 'exact a' })).toThrow('无效')
    source.cancel()
    await expect(answer).resolves.toEqual({ cancelled: true })
    expect(() => source.reply(receipt, { value: 'Exact A' })).toThrow('过期')
    f.finish()
  })
  it('native URL events remain closed while legacy Electron defaults stay intact', () => {
    const native = fixture()
    native.ui.handleEvent(native.operation, 'exact', 'Display', 'oauth', { type: 'auth_url', url: 'https://example.invalid/login' })
    native.ui.handleEvent(native.operation, 'exact', 'Display', 'oauth', { type: 'device_code', verificationUri: 'https://example.invalid/device', userCode: 'EXAMPLE' })
    expect(native.openExternal).not.toHaveBeenCalled()
    const electron = fixture(null)
    electron.ui.handleEvent(electron.operation, 'exact', 'Display', 'oauth', { type: 'auth_url', url: 'https://example.invalid/login' })
    expect(electron.openExternal).toHaveBeenCalledOnce()
    native.finish(); electron.finish()
  })
  it('releases only a valid user code to the explicit reveal for the live source receipt', async () => {
    const f = fixture()
    const controller = createNativeP4AuthController({ ...f.ports, openExternal: vi.fn(async () => {}) })
    const started = controller.begin('login', 'exact', 'oauth')
    if (!('scope' in started)) throw new Error('Expected auth state')
    const { operationId } = started
    f.ui.handleEvent(f.operation, 'exact', 'PRIVATE-NAME', 'oauth', {
      type: 'auth_url', url: 'https://example.invalid/private', instructions: 'PRIVATE-TEXT'
    })
    // Arbitrary legacy display state and malformed raw values are ineligible.
    f.ui.setState({ ...f.ui.getState()!, userCode: 'FAKE-LEGACY' })
    expect(controller.read().deviceCodeId).toBeUndefined()
    for (const invalid of ['', 'A\n', 'A\u200dB', '-ABC', 'ABC--DEF', 'A'.repeat(33), { device_code: 'PRIVATE' }]) {
      f.replaceDeviceCode(invalid)
      expect(controller.read().deviceCodeId).toBeUndefined()
    }
    f.replaceDeviceCode('Ab12-Cd34')
    const snapshot = controller.read()
    const opaqueId = snapshot.deviceCodeId!
    expect(opaqueId).toBeTruthy()
    f.ui.handleEvent(f.operation, 'exact', 'Display', 'oauth', { type: 'progress', message: 'Ab12-Cd34' })
    expect(controller.read().deviceCodeId).toBe(opaqueId)
    expect(JSON.stringify(f.ui.getState())).not.toContain('Ab12-Cd34')
    expect(JSON.stringify(snapshot)).not.toMatch(/Ab12-Cd34|private|PRIVATE|FAKE-LEGACY|expires/i)
    const domain = createNativeP4ModelsDomain({
      auth: controller,
      captureExisting: vi.fn(), readProviders: vi.fn(), readSubagentModels: vi.fn(),
      setProviderVisible: vi.fn(), subagents: { get: vi.fn() }, setSubagentSettings: vi.fn()
    })
    const business = createNativeBusinessService({ ownerId: 1, assertCurrent() {}, assertTarget() {}, domains: [domain] })
    let intentRevision = 0
    const request = (args: object, target: unknown = null) => business.request(JSON.stringify({
      domain: 'models', operation: 'authState', args, target, intentRevision: ++intentRevision
    }))
    const args = { operationId, deviceCodeId: opaqueId }
    expect(JSON.stringify(await request({}))).not.toContain('Ab12-Cd34')
    await expect(request({ operationId })).rejects.toThrow('Invalid models fields')
    await expect(request({ ...args, userCode: 'ignored' })).rejects.toThrow('Invalid models fields')
    await expect(request(args, { cwd: '/fixture', sessionPath: '/fixture/f.jsonl', sessionId: 'f', selectionRevision: 1 }))
      .rejects.toThrow('Global authentication scope required')
    await expect(request(args)).resolves.toMatchObject({ payload: { ...args, userCode: 'Ab12-Cd34' } })
    expect(() => controller.revealDeviceCode('wrong', opaqueId)).toThrow()
    f.replaceDeviceCode('Ab12-Cd34')
    await expect(request(args)).rejects.toThrow('unavailable')
    const second = controller.read().deviceCodeId!
    expect(second).not.toBe(opaqueId)
    f.ui.setState({ ...f.ui.getState()!, phase: 'success' })
    expect(() => controller.revealDeviceCode(operationId!, second)).toThrow()
    expect(controller.read().deviceCodeId).toBeUndefined()
    f.finish(); await controller.shutdown()
  })
  it('retirement cancels original operation and retains original Promise until actual completion', async () => {
    const f = fixture()
    // The composition owns this async system port; login admission requires it,
    // while no URL is dispatched by beginning or retiring an operation.
    const openExternal = vi.fn(async (_url: string, assertOwner: () => void) => {
      f.ports.assertOwner(); assertOwner()
      await Promise.resolve()
      assertOwner(); f.ports.assertOwner()
    })
    const controller = createNativeP4AuthController({ ...f.ports, openExternal })
    expect(controller.begin('login', 'exact', 'oauth')).toMatchObject({ actualPending: true })
    expect(f.canonical.login).toHaveBeenCalledOnce()
    expect(openExternal).not.toHaveBeenCalled()
    f.retire()
    let closed = false
    const shutdown = controller.shutdown().then(() => { closed = true })
    expect(f.operation.controller.signal.aborted).toBe(true)
    await Promise.resolve()
    expect(closed).toBe(false)
    f.finish(); await shutdown
    expect(closed).toBe(true)
    expect(openExternal).not.toHaveBeenCalled()
  })
  it('allows login without a URL opener while keeping automatic opening disabled', async () => {
    const f = fixture()
    const controller = createNativeP4AuthController(f.ports)
    expect(controller.read()).toMatchObject({ openUrlAvailability: 'unsupported', actualPending: false })
    expect(controller.begin('login', 'exact', 'oauth')).toMatchObject({ phase: 'waiting', actualPending: true })
    expect(f.canonical.login).toHaveBeenCalledOnce()
    expect(f.openExternal).not.toHaveBeenCalled()
    f.finish()
    await controller.shutdown()
  })
  it('rejects same-id replacement of the actual Bridge operation object', () => {
    const f = fixture()
    const source = f.ports.begin('login', 'exact', 'oauth', 'op')
    f.replaceOperation()
    expect(() => source.read()).toThrow('unavailable')
    expect(() => source.reply({}, { value: 'never-sent' })).toThrow('unavailable')
    source.cancel()
    expect(f.operation.controller.signal.aborted).toBe(true)
    f.finish()
  })
  it('requires native auto-open disabling before canonical invocation', () => {
    const f = fixture(true)
    expect(() => f.ports.begin('login', 'exact', 'oauth', 'op')).toThrow('registration')
    expect(f.canonical.login).not.toHaveBeenCalled()
    f.finish()
  })
})
