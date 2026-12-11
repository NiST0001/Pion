import { afterEach, describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { PendingRequestStore } from '../../../src/main/agent/pending-requests'
import { ProviderAuthUi } from '../../../src/main/agent/provider-auth-ui'
import type { ProviderAuthOperation } from '../../../src/main/agent/types'
import { safeExternalUrl } from '../../../src/main/agent/utils'

// All runtime, UI and service ports are mocks. No Bridge/SDK constructor,
// filesystem fixture, provider factory, host URL opener or profile is used.
afterEach(() => { vi.useRealTimers() })
const store = () => new PendingRequestStore({ pushToolPermissionRequests: vi.fn(), pushExtensionUiRequests: vi.fn() })
function auth() {
  const pending = store()
  const operation: ProviderAuthOperation = { id: 'operation', controller: new AbortController() }
  const openExternal = vi.fn(async () => {})
  const ui = new ProviderAuthUi({ pendingRequests: pending, getCwd: () => undefined,
    getOperation: () => operation, pushState: vi.fn(), openExternal, autoOpenExternal: false })
  return { pending, operation, ui, openExternal }
}
function extension() {
  const pending = store()
  const backend = { key: 'backend', cwd: '/mock', client: {} }
  const scope = { backend, client: backend.client, generation: 1 }
  const respond = vi.fn(), interrupt = vi.fn()
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    pendingRequests: pending, backendPool: new Map([[backend.key, backend]]),
    handleToolPermissionExtensionRequest: () => false, capturePendingScope: () => scope,
    pendingScopeOwned: () => true, pushExtensionUiRequests: vi.fn(),
    respondToExtensionUi: respond, interruptOwnedTurn: interrupt,
    clearExtensionUiRequest: (id: string) => pending.clearExtensionUiRequest(id)
  })
  return { pending, backend, scope, bridge, respond, interrupt,
    handle: (event: object) => bridge.handleExtensionUiRequest(backend, { type: 'extension_ui_request', ...event }) }
}

describe('auth and ordinary extension UI last seams (mock only)', () => {
  it('keeps the exact provider prompt and private receipt beyond ten minutes until explicit reply', async () => {
    vi.useFakeTimers()
    const h = auth(), message = 'm'.repeat(5_000), placeholder = 'p'.repeat(800)
    const answer = h.ui.prompt(h.operation, 'Provider', { type: 'secret', message, placeholder })
    const challenge = h.ui.getChallengeReceipt(h.operation.id)!
    expect(challenge.request).toMatchObject({ title: `Provider · ${message}`, placeholder, timeoutAt: null, secret: true })
    expect(h.pending.getProviderAuthUi(challenge.request.id)?.timeout).toBeUndefined()
    await vi.advanceTimersByTimeAsync(21 * 60_000)
    expect(h.ui.getChallengeReceipt(h.operation.id)?.receipt).toBe(challenge.receipt)
    expect(h.operation.controller.signal.aborted).toBe(false)
    expect(() => h.ui.replySource(h.operation.id, { ...challenge.request }, { value: 'wrong receipt' })).toThrow('过期')
    const value = 'v'.repeat(256_001)
    h.ui.replySource(h.operation.id, challenge.receipt, { value })
    await expect(answer).resolves.toBe(value)
    expect(h.pending.getExtensionUiRequests()).toEqual([])
    expect(h.openExternal).not.toHaveBeenCalled()
  })

  it.each(['prompt', 'controller'] as const)('keeps the shared prompt until its actual %s signal aborts', async source => {
    vi.useFakeTimers()
    const h = auth(), controller = new AbortController()
    const answer = h.ui.prompt(h.operation, 'Provider', { type: 'text', message: '', signal: controller.signal })
    const rejected = expect(answer).rejects.toMatchObject({ name: 'AbortError' })
    const original = h.ui.getChallengeReceipt(h.operation.id)!
    await vi.advanceTimersByTimeAsync(11 * 60_000)
    expect(h.ui.getChallengeReceipt(h.operation.id)?.receipt).toBe(original.receipt)
    ;(source === 'prompt' ? controller : h.operation.controller).abort()
    await rejected
    expect(h.pending.getExtensionUiRequests()).toEqual([])
  })

  it('honors an explicit SDK signal deadline without a host timeout', async () => {
    vi.useFakeTimers()
    const h = auth(), controller = new AbortController()
    const sdkTimer = setTimeout(() => controller.abort(), 25)
    const answer = h.ui.prompt(h.operation, 'Provider', { type: 'text', message: 'SDK deadline', signal: controller.signal })
    const rejected = expect(answer).rejects.toMatchObject({ name: 'AbortError' })
    await vi.advanceTimersByTimeAsync(25)
    await rejected
    clearTimeout(sdkTimer)
    expect(h.pending.getExtensionUiRequests()).toEqual([])
  })

  it('keeps every complete provider option and returns its original id, including empty id', async () => {
    const h = auth(), label = 'l'.repeat(5_000), description = 'd'.repeat(5_000)
    const options = Array.from({ length: 202 }, (_, i) => ({ id: String(i), label: `${i}:${label}`, description }))
    options.push({ id: '', label: '', description: '' })
    const answer = h.ui.prompt(h.operation, 'Provider', { type: 'select', message: 'select', options })
    const challenge = h.ui.getChallengeReceipt(h.operation.id)!
    expect(challenge.request.options).toHaveLength(203)
    expect(challenge.request.options?.[201]).toBe(`201:${label} — ${description}`)
    h.ui.replySource(h.operation.id, challenge.receipt, { value: '' })
    await expect(answer).resolves.toBe('')
  })

  it.each(['cancel', 'close'] as const)('clears the real provider wait on explicit %s', async action => {
    const h = auth()
    const answer = h.ui.prompt(h.operation, 'Provider', { type: 'text', message: 'wait' })
    const rejected = expect(answer).rejects.toThrow('认证')
    if (action === 'cancel') h.ui.cancel(h.operation)
    else h.pending.clearAll()
    await rejected
    expect(h.pending.getExtensionUiRequests()).toEqual([])
    expect(h.operation.controller.signal.aborted).toBe(true)
  })

  it('keeps device codes masked while retaining long public messages, links and labels', async () => {
    const h = auth(), url = `https://example.invalid/${'a'.repeat(5_000)}`
    const message = 'message'.repeat(2_000), label = 'label'.repeat(1_000)
    const links = Array.from({ length: 10 }, () => ({ url, label }))
    h.ui.handleEvent(h.operation, 'provider', 'Provider', 'oauth', { type: 'info', message, links })
    expect(h.ui.getState()).toMatchObject({ message, links })
    h.ui.handleEvent(h.operation, 'provider', 'Provider', 'oauth', {
      type: 'device_code', verificationUri: url, userCode: 'Ab12-Cd34'
    })
    expect(h.ui.getState()).not.toHaveProperty('userCode')
    expect(h.ui.getDeviceCodeReceipt(h.operation)?.userCode).toBe('Ab12-Cd34')
    const answer = h.ui.prompt(h.operation, 'Provider', { type: 'text', message: 'Code Ab12-Cd34' })
    const challenge = h.ui.getChallengeReceipt(h.operation.id)!
    expect(challenge.request.title).toBe('Provider · Code ••••')
    h.ui.replySource(h.operation.id, challenge.receipt, { value: 'reply' })
    await expect(answer).resolves.toBe('reply')
    expect(safeExternalUrl(url)).toBe(url)
    expect(safeExternalUrl('file:///private')).toBeNull()
  })

  it.each(['', '   ', 'title'.repeat(2_000)])('keeps ordinary SDK title and all original option values (%j)', async title => {
    vi.useFakeTimers()
    const h = extension(), options = ['', '   ', ...Array.from({ length: 202 }, (_, i) => `${i}:${'v'.repeat(5_000)}`)]
    h.handle({ id: 'select', method: 'select', title, options })
    const request = h.pending.getExtensionUiRequests()[0]
    expect(request).toMatchObject({ title, options, timeoutAt: null })
    const original = h.pending.getExtensionUi(request.id)
    await vi.advanceTimersByTimeAsync(21 * 60_000)
    expect(h.pending.getExtensionUi(request.id)).toBe(original)
    expect(h.respond).not.toHaveBeenCalled()
    expect(h.interrupt).not.toHaveBeenCalled()
    await h.bridge.resolveExtensionUiRequest(request.id, { value: '   ' })
    expect(h.respond).toHaveBeenCalledExactlyOnceWith(h.backend.client, 'select', { value: '   ' })
    expect(h.pending.getExtensionUiRequests()).toEqual([])
  })

  it.each([25, 21 * 60_000])('uses the explicit SDK timeout without a minimum/maximum clamp (%s)', async timeout => {
    vi.useFakeTimers()
    const h = extension()
    h.handle({ id: 'explicit', method: 'input', title: 'SDK timeout', timeout })
    const request = h.pending.getExtensionUiRequests()[0]
    expect(request.timeoutAt).toBe(request.createdAt + timeout)
    await vi.advanceTimersByTimeAsync(timeout - 1)
    expect(h.pending.getExtensionUiRequests()).toHaveLength(1)
    await vi.advanceTimersByTimeAsync(1)
    expect(h.pending.getExtensionUiRequests()).toEqual([])
    expect(h.respond).toHaveBeenCalledExactlyOnceWith(h.backend.client, 'explicit', { cancelled: true })
    expect(h.interrupt).toHaveBeenCalledOnce()
  })

  it.each([null, 20 * 60_000])('retains the actual user Question deadline (%s)', async timeoutMs => {
    vi.useFakeTimers()
    const h = extension()
    h.bridge.questionWaitStages = new WeakMap([[h.backend, { timeoutMs, scope: h.scope }]])
    h.handle({ id: 'question', method: 'input', title: 'Question' })
    const request = h.pending.getExtensionUiRequests()[0]
    expect(request.timeoutAt).toBe(timeoutMs === null ? null : request.createdAt + timeoutMs)
    await vi.advanceTimersByTimeAsync(11 * 60_000)
    expect(h.pending.getExtensionUiRequests()).toHaveLength(1)
    await h.bridge.resolveExtensionUiRequest(request.id, { cancelled: true })
    expect(h.respond).toHaveBeenCalledExactlyOnceWith(h.backend.client, 'question', { cancelled: true })
  })
})
