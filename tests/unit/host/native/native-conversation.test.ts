import { describe, expect, it, vi } from 'vitest'
import { createNativeConversationService, type NativeConversationDependencies } from '../../../../src/host/native/conversation/conversation'
import { parseNativeConversationParams, type NativeConversationTarget } from '../../../../src/shared/desktop-protocol/native-conversation'
import { AGENT_METHODS, parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { isAgentReadOnlyMethod } from '../../../../src/host/agent-read-only'
import { DESKTOP_SLASH_COMMAND_NAMES } from '../../../../src/shared/slash-commands'
import type { SessionInfo } from '../../../../src/shared/types'

const target = (selectionRevision = 1, cwd = '/project'): NativeConversationTarget =>
  ({ cwd, sessionId: 'real-session', sessionPath: `${cwd}/session.jsonl`, selectionRevision })
const raw = (v: unknown) => JSON.stringify(v)
const deferred = () => {
  let resolve!: (value?: unknown) => void
  const promise = new Promise<unknown>(r => { resolve = r })
  return { promise, resolve }
}
function harness(commands: Pick<NativeConversationDependencies, 'executeCommand' | 'prepareResume' | 'prepareNew' | 'captureSend' | 'tracksSendInvocation'> = {}) {
  let current = target()
  let live = true
  let decision = 'trusted'
  let backendId = 'real-backend'
  let sdkYolo = false
  const state = (): SessionInfo => ({ sessionId: current.sessionId!, sessionFile: current.sessionPath!,
    messageCount: 0, pendingMessageCount: 0, isStreaming: false, isCompacting: false, yolo: sdkYolo,
    liveState: { backendId, cwd: current.cwd, sessionPath: current.sessionPath!, revision: 1, events: [] } })
  const invoke = vi.fn(async (method: string, _p: unknown, _onAccepted?: () => void, _onInvoked?: () => void): Promise<unknown> => {
    if (method === 'project.trust.get') return { decision }
    if (method === 'session.state') return state()
    if (method === 'session.switch') return { cancelled: false }
    return undefined
  })
  const prepare = vi.fn(async (_target: NativeConversationTarget, assertCurrent: () => void) => {
    assertCurrent()
    return state()
  })
  const validateTarget = vi.fn(async (_target: NativeConversationTarget, assertCurrent: () => void) => { assertCurrent() })
  const service = createNativeConversationService({ invoke, prepare, validateTarget,
    assertCurrent: () => { if (!live) throw new Error('retired') }, ...commands })
  const select = (t = target()) => service.request('conversation.select', raw({ target: t }))
  const send = (t = target(), message = 'hello', kind: 'send' | 'queue' = 'send') =>
    service.request('conversation.send', raw({ target: t, message, kind, mode: 'plan' }))
  const abort = (t = target()) => service.request('conversation.abort', raw({ target: t }))
  const resume = (t = target(), expectedLeafId?: string) => service.request('conversation.resume', raw({ target: t, expectedLeafId }))
  return { invoke, prepare, validateTarget, service, select, send, abort, resume, state,
    setTarget: (t: NativeConversationTarget) => { current = t },
    setBackend: (id: string) => { backendId = id }, setSdkYolo: (value: boolean) => { sdkYolo = value },
    untrust: () => { decision = 'ask' }, retire: () => { live = false } }
}

describe('connection-scoped native conversation', () => {
  const referenceId = 'reference-00000000-0000-4000-8000-000000000001'

  it.each(['streaming', 'compacting', 'queued'] as const)('uses the captured original Send for %s without startup or mode setters', async phase => {
    const captureSend = vi.fn<NonNullable<NativeConversationDependencies['captureSend']>>()
    const prepareResume = vi.fn<NonNullable<NativeConversationDependencies['prepareResume']>>()
    const h = harness({ captureSend, prepareResume })
    prepareResume.mockImplementation(async (_target, guard) => { guard(); return h.state() })
    await h.select()
    expect(await h.resume()).toMatchObject({ phase: 'accepted' })
    h.invoke.mockClear(); h.validateTarget.mockClear()
    const dispatch = vi.fn(async () => undefined)
    captureSend.mockImplementation(async (_target, guard) => {
      guard()
      return { mode: 'plan', info: { ...h.state(), isStreaming: phase === 'streaming',
        isCompacting: phase === 'compacting', pendingMessageCount: phase === 'queued' ? 1 : 0 }, dispatch }
    })
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(dispatch).toHaveBeenCalledExactlyOnceWith('send', 'hello', [], expect.any(Function), expect.any(Function))
    expect(captureSend).toHaveBeenCalledOnce()
    expect(h.prepare).not.toHaveBeenCalled()
    expect(h.validateTarget).not.toHaveBeenCalled()
    expect(h.invoke.mock.calls.map(([method]) => method)).toEqual(['project.trust.get', 'project.trust.get'])
  })

  it.each(['send', 'queue'] as const)('keeps instrumented first %s admission failures retryable', async kind => {
    const h = harness({ tracksSendInvocation: true })
    const normal = h.invoke.getMockImplementation()!
    let rejectAdmission = true
    h.invoke.mockImplementation(async (method, params, accepted, invoked) => {
      if (method !== `agent.${kind}`) return normal(method, params)
      if (rejectAdmission) throw new Error('session operation admission rejected')
      invoked!()
      accepted!()
    })
    await h.select()
    expect(await h.send(target(), 'hello', kind)).toMatchObject({ phase: 'not-sent' })
    rejectAdmission = false
    expect(await h.send(target(), 'hello', kind)).toMatchObject({ phase: 'accepted' })
  })

  it.each([
    ['pre-call guard', false, false, 'not-sent'],
    ['prompt/steer without ACK', true, false, 'unknown'],
    ['local queue accepted before publication failure', false, true, 'accepted'],
    ['RPC accepted before metadata failure', true, true, 'accepted'],
  ] as const)('classifies an instrumented captured send: %s', async (_label, called, accepted, phase) => {
    const captureSend = vi.fn<NonNullable<NativeConversationDependencies['captureSend']>>()
    const prepareResume = vi.fn<NonNullable<NativeConversationDependencies['prepareResume']>>()
    const h = harness({ captureSend, prepareResume })
    prepareResume.mockImplementation(async () => h.state())
    await h.select(); await h.resume()
    captureSend.mockImplementation(async () => ({ mode: 'plan', info: h.state(), tracksSendInvocation: true,
      dispatch: async (_kind, _text, _images, onAccepted, onInvoked) => {
        if (called) onInvoked!()
        if (accepted) onAccepted(called ? undefined : 'queued')
        throw new Error('captured dispatch failed')
      } }))
    const result = await h.send()
    expect(result).toMatchObject({ phase })
    expect(result.diverted).toBe(accepted && !called ? 'queued' : undefined)
    if (phase === 'not-sent') {
      captureSend.mockImplementation(async () => ({ mode: 'plan', info: h.state(), tracksSendInvocation: true,
        dispatch: async (_kind, _text, _images, onAccepted) => { onAccepted() } }))
      expect(await h.send()).toMatchObject({ phase: 'accepted' })
    }
    expect(captureSend).toHaveBeenCalledTimes(phase === 'not-sent' ? 2 : 1)
  })

  it('retains actual Bridge acceptance if later display synchronization rejects', async () => {
    const captureSend = vi.fn<NonNullable<NativeConversationDependencies['captureSend']>>()
    const prepareResume = vi.fn<NonNullable<NativeConversationDependencies['prepareResume']>>()
    const h = harness({ captureSend, prepareResume })
    prepareResume.mockImplementation(async () => h.state())
    await h.select(); await h.resume()
    const dispatch = vi.fn(async (_kind: 'send' | 'queue', _text: string, _images: unknown[], accepted: () => void) => {
      accepted()
      throw new Error('later sidebar synchronization failed')
    })
    captureSend.mockImplementation(async () => ({ mode: 'plan', info: { ...h.state(), isStreaming: true }, dispatch }))
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(dispatch).toHaveBeenCalledOnce()
  })

  it.each([
    ['send', true], ['queue', true], ['send', false], ['queue', false],
  ] as const)('classifies first %s after metadata failure by actual acceptance (%s)', async (kind, accepted) => {
    const h = harness(), entered = deferred(), pending = deferred()
    const normal = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, params, onAccepted) => {
      if (method !== `agent.${kind}`) return normal(method, params)
      expect(onAccepted).toEqual(expect.any(Function))
      if (accepted) onAccepted!()
      entered.resolve()
      await pending.promise
      throw new Error(accepted ? 'metadata/sidebar synchronization failed' : 'delivery unknown')
    })
    const attachmentsAccepted = vi.fn(), consumeReferences = vi.fn()
    const service = createNativeConversationService({ invoke: h.invoke, prepare: h.prepare, validateTarget: h.validateTarget,
      assertCurrent: () => {}, resolveAttachments: () => [], resolveReferences: () => 'private reference',
      attachmentsAccepted, consumeReferences })
    const fresh = { ...target(), sessionPath: null, sessionId: null }
    const attachmentId = 'attachment-00000000-0000-4000-8000-000000000001'
    await service.request('conversation.select', raw({ target: fresh }))
    const params = raw({ target: fresh, message: 'draft', kind, mode: 'build',
      attachmentIds: [attachmentId], referenceIds: [referenceId] })
    const first = service.request('conversation.send', params)
    await entered.promise
    expect(await service.request('conversation.send', params)).toMatchObject({ phase: 'not-sent', errorCode: 'operation-pending' })
    expect(attachmentsAccepted).not.toHaveBeenCalled()
    expect(consumeReferences).not.toHaveBeenCalled()
    pending.resolve()
    expect(await first).toMatchObject({ phase: accepted ? 'accepted' : 'unknown', target: target(),
      ...(accepted ? {} : { errorCode: 'dispatch-unknown' }) })
    if (accepted) {
      expect(attachmentsAccepted).toHaveBeenCalledExactlyOnceWith([attachmentId], target())
      expect(consumeReferences).toHaveBeenCalledExactlyOnceWith([referenceId])
    } else {
      expect(attachmentsAccepted).not.toHaveBeenCalled()
      expect(consumeReferences).not.toHaveBeenCalled()
    }
    expect(h.invoke.mock.calls.filter(([method]) => method === `agent.${kind}`)).toHaveLength(1)
  })

  it('holds the original captured Send until actual acceptance and never retries an unknown dispatch', async () => {
    const captureSend = vi.fn<NonNullable<NativeConversationDependencies['captureSend']>>()
    const prepareResume = vi.fn<NonNullable<NativeConversationDependencies['prepareResume']>>()
    const h = harness({ captureSend, prepareResume })
    prepareResume.mockImplementation(async () => h.state())
    await h.select(); await h.resume()
    const entered = deferred(), pending = deferred()
    const dispatch = vi.fn(async () => { entered.resolve(); await pending.promise })
    captureSend.mockImplementation(async () => ({ mode: 'plan', info: { ...h.state(), isStreaming: true }, dispatch }))
    const sending = h.send()
    await entered.promise
    expect(await h.send()).toMatchObject({ phase: 'not-sent', errorCode: 'operation-pending' })
    pending.resolve()
    expect(await sending).toMatchObject({ phase: 'accepted' })
    expect(dispatch).toHaveBeenCalledOnce()
    dispatch.mockRejectedValueOnce(new Error('unverified delivery'))
    expect(await h.send()).toMatchObject({ phase: 'unknown' })
    expect(dispatch).toHaveBeenCalledTimes(2)
    expect(await h.send(target(), 'explicit subsequent input')).toMatchObject({ phase: 'accepted' })
    expect(dispatch).toHaveBeenCalledTimes(3)
  })

  it('keeps complete logical text while physical G1 frames retain their own budget', () => {
    const message = '界'.repeat(17_000)
    const params = { target: target(), message, kind: 'send', mode: 'plan' }
    expect(parseNativeConversationParams('conversation.send', raw(params)).message).toBe(message)
    expect(parseAgentRequest(raw({ kind: 'request', id: 1, method: 'conversation.send', params })).params).toEqual(params)
    expect(() => parseNativeConversationParams('conversation.send', raw({ ...params, message: 'x'.repeat(128 * 1024) }))).not.toThrow()
    // Reassembled text has no second body quota; an oversized physical frame still rejects.
    const large = { ...params, message: 'x'.repeat(2 * 1024 * 1024) }
    expect(parseNativeConversationParams('conversation.send', raw(large)).message).toBe(large.message)
    expect(() => parseAgentRequest(raw({ kind: 'request', id: 1, method: 'conversation.send', params: large }))).toThrow()
    expect(parseNativeConversationParams('conversation.send', raw({ ...params, message: 'a\0b' })).message).toBe('a\0b')
  })

  it('accepts resume extensions but forwards only the selected identity and leaf', () => {
    const wire = (params: unknown) => raw({ kind: 'request', id: 1, method: 'conversation.resume', params })
    expect(AGENT_METHODS).toContain('conversation.resume')
    expect(isAgentReadOnlyMethod('conversation.resume')).toBe(false)
    expect(parseAgentRequest(wire({ target: target() })).params).toEqual({ target: target() })
    expect(() => parseAgentRequest(wire({ target: { ...target(), sessionPath: null, sessionId: null } }))).toThrow()
    for (const params of [{ target: target(), mode: 'build' }, { target: target(), message: '' }, { target: target(), viewEpoch: 1 }]) {
      expect(parseAgentRequest(wire(params)).params).toEqual({ target: target() })
    }
    const leaf = { target: target(), expectedLeafId: 'latest' }
    expect(parseAgentRequest(wire(leaf)).params).toEqual(leaf)
  })

  it('leaves a settled resume failure retryable and ignores a legacy history leaf', async () => {
    const prepareResume = vi.fn<NonNullable<NativeConversationDependencies['prepareResume']>>()
    const h = harness({ prepareResume })
    prepareResume.mockRejectedValueOnce(new Error('settled startup failure'))
      .mockImplementation(async (_target, guard) => { guard(); return h.state() })
    expect(await h.resume()).toMatchObject({ phase: 'not-sent', errorCode: 'stale-selection' })
    await h.select()
    expect(prepareResume).not.toHaveBeenCalled()
    expect(await h.resume({ ...target(), cwd: '/project/.' })).toMatchObject({ phase: 'not-sent', errorCode: 'scope-unverified' })
    expect(await h.resume()).toEqual({ target: target(), phase: 'not-sent', errorCode: 'preparation-failed' })
    expect(prepareResume).toHaveBeenCalledOnce()
    expect(await h.resume(target(), 'obsolete-leaf')).toEqual({ target: target(), phase: 'accepted', info: h.state() })
    expect(prepareResume).toHaveBeenLastCalledWith(target(), expect.any(Function))
    h.untrust()
    expect(await h.resume()).toMatchObject({ phase: 'not-sent', errorCode: 'project-untrusted' })
    expect(prepareResume).toHaveBeenCalledTimes(2)
    expect(h.validateTarget).not.toHaveBeenCalled()
    expect(h.prepare).not.toHaveBeenCalled()
    expect(h.invoke.mock.calls.map(([method]) => method)).toEqual(['project.trust.get', 'project.trust.get', 'project.trust.get'])
  })

  it.each(['selection', 'owner'] as const)('retains the actual resume lane and rejects late success after %s retirement', async retired => {
    const entered = deferred(), work = deferred()
    const prepareResume = vi.fn<NonNullable<NativeConversationDependencies['prepareResume']>>()
    const h = harness({ prepareResume })
    prepareResume.mockImplementation(async () => { entered.resolve(); await work.promise; return h.state() })
    await h.select()
    const pending = h.resume()
    await entered.promise
    const click = (next: NativeConversationTarget) => h.service.request('conversation.select', raw({ target: next,
      viewEpoch: 1, catalogSource: { cwd: target().cwd, target: target(), generation: 1, selectionRevision: 1 } }))
    const next = target(2, '/other')
    expect(await click({ ...next, cwd: '/other/.' })).toEqual({ phase: 'accepted', target: next })
    h.setTarget(next)
    prepareResume.mockResolvedValueOnce(h.state())
    expect(await h.resume(next)).toMatchObject({ phase: 'accepted' })
    expect(await h.send(next)).toMatchObject({ phase: 'accepted' })
    expect(await h.abort(next)).toMatchObject({ phase: 'accepted' })
    if (retired === 'owner') h.retire()
    work.resolve()
    expect(await pending).toEqual({ target: target(), phase: 'not-sent',
      errorCode: retired === 'owner' ? 'owner-retired' : 'stale-selection' })
    if (retired === 'selection') expect(h.service.selectedTarget()).toEqual(next)
    else await expect(click(target(3))).rejects.toThrow('owner-retired')
  })

  it('retains explicit host YOLO approval for exactly the actual backend and supports revocation', async () => {
    const h = harness()
    await h.select()
    h.service.setBackendYoloApproval('real-backend', true)
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(h.invoke.mock.calls.some(([method]) => method === 'agent.yolo.set')).toBe(false)
    h.invoke.mockClear()
    h.service.setBackendYoloApproval('real-backend', false)
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(h.invoke).toHaveBeenCalledWith('agent.yolo.set', { enabled: false })
  })

  it('keeps approval out of session metadata and replacement backends at the same path', async () => {
    const h = harness()
    await h.select()
    h.setSdkYolo(true)
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(h.invoke).toHaveBeenCalledWith('agent.yolo.set', { enabled: false })
    h.service.setBackendYoloApproval('real-backend', true)
    h.setBackend('replacement-backend')
    h.invoke.mockClear()
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(h.invoke).toHaveBeenCalledWith('agent.yolo.set', { enabled: false })
    expect(h.invoke).toHaveBeenCalledWith('agent.mode.set', { mode: 'plan' })
  })

  it('restores requested plan whitelist after an external build setter on the same backend', async () => {
    const h = harness()
    await h.select()
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    await h.service.withExternalMutation(target(), async guard => {
      guard(); h.service.invalidateBackendMode('real-backend')
      await h.invoke('agent.mode.set', { mode: 'build' }); guard()
    })
    h.invoke.mockClear()
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(h.invoke).toHaveBeenCalledWith('agent.mode.set', { mode: 'plan' })
  })

  it('invalidates cached plan application before an external setter, including failed setters', async () => {
    const h = harness()
    await h.select()
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    await expect(h.service.withExternalMutation(target(), async guard => {
      guard(); h.service.invalidateBackendMode('real-backend')
      throw new Error('setter failed after possible mutation')
    })).rejects.toThrow('setter failed')
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.mode.set')).toHaveLength(2)
  })

  it('external mode mutation retains admission and stale selection never records host approval', async () => {
    const h = harness(), entered = deferred(), wait = deferred()
    await h.select()
    const external = h.service.withExternalMutation(target(), async guard => {
      h.service.invalidateBackendMode('real-backend'); entered.resolve(); await wait.promise
      guard(); h.service.setBackendYoloApproval('real-backend', true)
    })
    await entered.promise
    expect(await h.send()).toMatchObject({ errorCode: 'operation-pending' })
    expect(await h.abort()).toMatchObject({ errorCode: 'operation-pending' })
    await h.select(target(2))
    wait.resolve()
    await expect(external).rejects.toThrow('stale-selection')
    expect(await h.send(target(2))).toMatchObject({ phase: 'accepted' })
    expect(h.invoke).toHaveBeenCalledWith('agent.yolo.set', { enabled: false })
  })

  it('host approval preserves trust admission and retires with the connection owner', async () => {
    const h = harness()
    await h.select(); h.service.setBackendYoloApproval('real-backend', true); h.untrust()
    expect(await h.send()).toMatchObject({ errorCode: 'project-untrusted' })
    expect(h.prepare).not.toHaveBeenCalled()
    expect(h.invoke.mock.calls.some(c => c[0] === 'agent.yolo.set')).toBe(false)
    h.retire()
    expect(() => h.service.setBackendYoloApproval('real-backend', true)).toThrow('owner-retired')
    expect(() => h.service.invalidateBackendMode('real-backend')).toThrow('owner-retired')
  })

  it('accepts long messages and validates optional opaque reference IDs', () => {
    const params = { target: target(), message: 'x', kind: 'send', mode: 'build', referenceIds: [referenceId] }
    expect(parseNativeConversationParams('conversation.send', raw(params))).toEqual(params)
    for (const referenceIds of [[referenceId, referenceId], ['reference-invalid'], Array(33).fill(referenceId)]) {
      expect(() => parseNativeConversationParams('conversation.send', raw({ ...params, referenceIds }))).toThrow()
    }
    expect(() => parseNativeConversationParams('conversation.send', raw({ ...params, message: 'x'.repeat(12001) }))).not.toThrow()
  })

  it('rejects unresolved private references before trust, history or SDK startup', async () => {
    const h = harness()
    const resolveReferences = vi.fn(() => { throw new Error('private reference unavailable') })
    const rebindReferences = vi.fn(), consumeReferences = vi.fn()
    const service = createNativeConversationService({ invoke: h.invoke, prepare: h.prepare, validateTarget: h.validateTarget,
      assertCurrent: () => {}, resolveReferences, rebindReferences, consumeReferences })
    await service.request('conversation.select', raw({ target: target() }))
    expect(await service.request('conversation.send', raw({ target: target(), message: '', kind: 'send', mode: 'build',
      referenceIds: [referenceId] }))).toMatchObject({ phase: 'not-sent', target: target() })
    expect(h.invoke).not.toHaveBeenCalled(); expect(h.prepare).not.toHaveBeenCalled()
    expect(rebindReferences).not.toHaveBeenCalled(); expect(consumeReferences).not.toHaveBeenCalled()
  })

  it('checks private membership before startup and materializes only the final dispatch scope', async () => {
    const h = harness(), order: string[] = []
    const resolveReferences = vi.fn<NonNullable<NativeConversationDependencies['resolveReferences']>>((_ids, _logical, _actual, guard, message, checkOnly) => {
      guard(); order.push(checkOnly ? 'check reference' : 'resolve'); return checkOnly ? message : '原文\n参考'
    })
    const resolveAttachments = vi.fn<NonNullable<NativeConversationDependencies['resolveAttachments']>>((_ids, _logical, _actual, guard, checkOnly) => {
      guard(); order.push(checkOnly ? 'check image' : 'images'); return []
    })
    const rebindReferences = vi.fn(() => { order.push('rebind') })
    const consumeReferences = vi.fn((ids: string[]) => { expect(ids).toEqual([referenceId]); order.push('consume'); throw new Error('cleanup retired') })
    const normal = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, p) => { order.push(method); return normal(method, p) })
    const service = createNativeConversationService({ invoke: h.invoke, prepare: h.prepare, validateTarget: h.validateTarget,
      assertCurrent: () => {}, resolveReferences, resolveAttachments, rebindReferences, consumeReferences })
    await service.request('conversation.select', raw({ target: target() }))
    expect(await service.request('conversation.send', raw({ target: target(), message: '', kind: 'queue', mode: 'build',
      attachmentIds: ['attachment-00000000-0000-4000-8000-000000000001'], referenceIds: [referenceId] }))).toMatchObject({ phase: 'accepted' })
    expect(order.slice(0, 3)).toEqual(['check reference', 'check image', 'project.trust.get'])
    expect(order.slice(-5)).toEqual(['resolve', 'images', 'rebind', 'agent.queue', 'consume'])
    expect(h.invoke).toHaveBeenCalledWith('agent.queue', { message: '原文\n参考' }, expect.any(Function), expect.any(Function))
    expect(resolveReferences).toHaveBeenCalledTimes(2)
  })

  it('skips unselected images on reference-only sends', async () => {
    const h = harness(), resolveAttachments = vi.fn(() => { throw new Error('no image selected') })
    const service = createNativeConversationService({ invoke: h.invoke, prepare: h.prepare, validateTarget: h.validateTarget,
      assertCurrent: () => {}, resolveReferences: () => 'private text', resolveAttachments })
    await service.request('conversation.select', raw({ target: target() }))
    expect(await service.request('conversation.send', raw({ target: target(), message: 'draft', kind: 'send', mode: 'build',
      referenceIds: [referenceId] }))).toMatchObject({ phase: 'accepted' })
    expect(resolveAttachments).not.toHaveBeenCalled()
  })

  it('holds the original reference queue promise and retains snapshots on unknown dispatch', async () => {
    const h = harness(), wait = deferred(), entered = deferred(), consumeReferences = vi.fn()
    const normal = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, p) => {
      if (method === 'agent.queue') { entered.resolve(); await wait.promise; throw new Error('unknown RPC') }
      return normal(method, p)
    })
    const service = createNativeConversationService({ invoke: h.invoke, prepare: h.prepare, validateTarget: h.validateTarget,
      assertCurrent: () => {}, resolveReferences: () => 'private text', consumeReferences })
    await service.request('conversation.select', raw({ target: target() }))
    const params = raw({ target: target(), message: 'draft', kind: 'queue', mode: 'build', referenceIds: [referenceId] })
    const first = service.request('conversation.send', params)
    await entered.promise
    expect(await service.request('conversation.send', params)).toMatchObject({ errorCode: 'operation-pending' })
    expect(consumeReferences).not.toHaveBeenCalled()
    wait.resolve()
    expect(await first).toMatchObject({ phase: 'unknown' })
    expect(consumeReferences).not.toHaveBeenCalled()
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.queue')).toHaveLength(1)
  })

  it('retains private references on a final pre-invocation rejection', async () => {
    const h = harness(), rebindReferences = vi.fn(), consumeReferences = vi.fn()
    const resolveReferences = vi.fn().mockReturnValueOnce('private').mockImplementationOnce(() => { throw new Error('changed scope') })
    const service = createNativeConversationService({ invoke: h.invoke, prepare: h.prepare, validateTarget: h.validateTarget,
      assertCurrent: () => {}, resolveReferences, rebindReferences, consumeReferences })
    const fresh = { ...target(), sessionPath: null, sessionId: null }
    await service.request('conversation.select', raw({ target: fresh }))
    expect(await service.request('conversation.send', raw({ target: fresh, message: 'draft', kind: 'send', mode: 'build',
      referenceIds: [referenceId] }))).toMatchObject({ phase: 'not-sent', target: fresh })
    expect(rebindReferences).not.toHaveBeenCalled(); expect(consumeReferences).not.toHaveBeenCalled()
    expect(h.invoke.mock.calls.some(c => c[0] === 'agent.send')).toBe(false)
    expect(service.selectedTarget()).toEqual(fresh)
  })

  it('rejects missing private attachment snapshots before starting the SDK', async () => {
    const h = harness()
    const resolveAttachments = vi.fn(() => { throw new Error('missing attachment') })
    const service = createNativeConversationService({ invoke: h.invoke, prepare: h.prepare, validateTarget: h.validateTarget,
      assertCurrent: () => {}, resolveAttachments })
    await service.request('conversation.select', raw({ target: target() }))
    expect(await service.request('conversation.send', raw({ target: target(), message: 'x', kind: 'send', mode: 'build',
      attachmentIds: ['attachment-00000000-0000-4000-8000-000000000001'] }))).toMatchObject({ phase: 'not-sent', target: target() })
    expect(h.invoke).not.toHaveBeenCalled(); expect(h.prepare).not.toHaveBeenCalled(); expect(h.validateTarget).not.toHaveBeenCalled()
  })

  it('keeps a new draft and attachment scope unchanged after a proven local preparation failure', async () => {
    const h = harness(), preparedTarget = vi.fn(), normal = h.invoke.getMockImplementation()!
    let rejectMode = true
    h.invoke.mockImplementation(async (method, p) => {
      if (method === 'agent.mode.set' && rejectMode) { rejectMode = false; throw new Error('mode unavailable') }
      return normal(method, p)
    })
    const service = createNativeConversationService({ invoke: h.invoke, prepare: h.prepare, validateTarget: h.validateTarget,
      assertCurrent: () => {}, preparedTarget })
    const fresh = { ...target(), sessionPath: null, sessionId: null }
    await service.request('conversation.select', raw({ target: fresh }))
    const params = raw({ target: fresh, message: 'hello', kind: 'send', mode: 'build' })
    expect(await service.request('conversation.send', params)).toMatchObject({ phase: 'not-sent', target: fresh })
    expect(preparedTarget).not.toHaveBeenCalled()
    expect(h.invoke.mock.calls.some(c => c[0] === 'agent.send')).toBe(false)
    expect(await service.request('conversation.send', params)).toMatchObject({ phase: 'accepted', target: target() })
    expect(preparedTarget).toHaveBeenCalledOnce()
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.send')).toHaveLength(1)
  })

  it('retires a captured business guard across selection ABA', async () => {
    const h = harness(); await h.select()
    const guard = h.service.assertSelected(target())
    expect(h.service.assertSelected(target())).toBe(guard)
    expect(() => h.service.assertSelected(target(1, '/b'))).toThrow()
    expect(() => guard()).not.toThrow()
    await h.select(target(2, '/b')); await h.select(target(3))
    expect(() => guard()).toThrow()
    expect(() => h.service.assertSelected(target(3))()).not.toThrow()
    expect(h.invoke).not.toHaveBeenCalled()
  })

  it('registers pure monotonic selection, permanently rejecting ABA revisions', async () => {
    const h = harness()
    await h.select()
    await h.select(target(2, '/b'))
    await h.select(target(3))
    expect(h.invoke).not.toHaveBeenCalled()
    expect(await h.select()).toMatchObject({ phase: 'not-sent', errorCode: 'stale-selection' })
    expect(await h.send()).toMatchObject({ phase: 'not-sent', errorCode: 'stale-selection' })
    expect(await h.select(target(3, '/b'))).toMatchObject({ errorCode: 'stale-selection' })
    expect(h.invoke).not.toHaveBeenCalled()
  })

  it('refuses untrusted projects before start, without approval', async () => {
    const h = harness(); await h.select(); h.untrust()
    expect(await h.send()).toMatchObject({ phase: 'not-sent', errorCode: 'project-untrusted' })
    expect(h.invoke.mock.calls.map(c => c[0])).toEqual(['project.trust.get'])
  })

  it('cancels preparation synchronously while holding its actual pending slot', async () => {
    const h = harness(); await h.select()
    const guard = h.service.assertSelected(target())
    const wait = deferred()
    h.invoke.mockImplementationOnce(() => wait.promise)
    const first = h.send()
    expect(await h.abort()).toMatchObject({ phase: 'not-sent', errorCode: 'cancelled' })
    expect(guard).toThrow('cancelled')
    expect(h.service.assertSelected(target())).not.toBe(guard)
    expect(await h.send()).toMatchObject({ errorCode: 'operation-pending' })
    wait.resolve({ decision: 'trusted' })
    expect(await first).toMatchObject({ phase: 'not-sent', errorCode: 'cancelled' })
    expect(h.invoke.mock.calls.map(c => c[0])).toEqual(['project.trust.get'])
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.send')).toHaveLength(1)
  })

  it('allows B while A remains pending and rejects A late preparation', async () => {
    const h = harness(); await h.select()
    const wait = deferred(); h.invoke.mockImplementationOnce(() => wait.promise)
    const first = h.send()
    const b = target(2, '/b'); await h.select(b); h.setTarget(b)
    expect(await h.send(b)).toMatchObject({ phase: 'accepted' })
    wait.resolve({ decision: 'trusted' })
    expect(await first).toMatchObject({ errorCode: 'stale-selection' })
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.send')).toHaveLength(1)
    expect(await h.send(b)).toMatchObject({ phase: 'accepted', target: b })
  })

  it('keeps unused A cleanup owned without blocking B input or releasing shutdown early', async () => {
    const cleanup = deferred(), entered = deferred()
    const prepareNew = vi.fn<NonNullable<NativeConversationDependencies['prepareNew']>>()
    const h = harness({ prepareNew })
    prepareNew.mockImplementation(async () => ({ info: h.state(), discard: async () => { entered.resolve(); await cleanup.promise } }))
    const draft = { ...target(), sessionPath: null, sessionId: null }
    await h.select(draft)
    expect(await h.service.request('conversation.start', raw({ target: draft, mode: 'plan' }))).toMatchObject({ phase: 'accepted' })
    const b = target(2, '/b')
    await h.select(b); h.setTarget(b); await entered.promise
    expect(await h.send(b)).toMatchObject({ phase: 'accepted' })
    let closed = false
    const shutdown = h.service.shutdownExternalMutations().then(() => { closed = true })
    await Promise.resolve(); expect(closed).toBe(false)
    cleanup.resolve(); await shutdown
    expect(closed).toBe(true)
  })

  it('releases a returned Stop failure and invokes only Stop again on an explicit retry', async () => {
    const h = harness(); await h.select()
    h.invoke.mockRejectedValueOnce(new Error('No real target'))
    expect(await h.abort()).toMatchObject({ phase: 'not-sent', errorCode: 'preparation-failed' })
    expect(await h.abort()).toMatchObject({ phase: 'accepted' })
    expect(h.invoke.mock.calls.map(c => c[0])).toEqual(['agent.abort', 'agent.abort'])
  })

  it('executes bound-draft commands against canonical identity while routing navigation to the retained logical draft', async () => {
    const executeCommand = vi.fn<NonNullable<NativeConversationDependencies['executeCommand']>>()
    const h = harness({ executeCommand })
    const logical = { ...target(), sessionPath: null, sessionId: null }
    await h.select(logical)
    expect(await h.send(logical)).toMatchObject({ phase: 'accepted', target: target() })
    const canonical = h.service.canonicalTarget(logical)
    expect(canonical).toEqual(target())
    h.invoke.mockClear(); h.prepare.mockClear(); h.validateTarget.mockClear()
    const result = { status: 'display' as const, text: 'open auth', navigation: {
      kind: 'auth' as const, target: canonical, ownerId: 7, intentRevision: 9,
      argument: 'openai-codex', authIntent: 'login' as const } }
    executeCommand.mockImplementationOnce(async (actual, slash, guard) => {
      expect(actual).toEqual(canonical)
      expect(slash).toBe('/login openai-codex')
      guard(); h.service.assertSelected(actual)()
      return result
    })
    expect(await h.send(logical, '/login openai-codex')).toEqual({
      target: logical, phase: 'not-sent', errorCode: 'native-command',
      command: { ...result, navigation: { ...result.navigation, target: logical } } })
    expect(result.navigation.target).toEqual(canonical)
    const display = { status: 'display' as const, text: 'cached status only' }
    executeCommand.mockResolvedValueOnce(display)
    const response = await h.send(logical, '/status')
    expect(response.command).toBe(display)
    expect(response.command).not.toHaveProperty('navigation')
    expect(h.invoke).not.toHaveBeenCalled()
    expect(h.prepare).not.toHaveBeenCalled(); expect(h.validateTarget).not.toHaveBeenCalled()
  })

  it('keeps the captured canonical command lease stale through A-B-A before actual dispatch', async () => {
    const entered = deferred(), gate = deferred(), actualDispatch = vi.fn()
    const executeCommand = vi.fn<NonNullable<NativeConversationDependencies['executeCommand']>>()
    const h = harness({ executeCommand })
    const logical = { ...target(), sessionPath: null, sessionId: null }
    await h.select(logical); await h.send(logical)
    const canonical = h.service.canonicalTarget(logical)
    const capturedGuard = h.service.assertSelected(canonical)
    executeCommand.mockImplementationOnce(async (actual, _slash, guard) => {
      entered.resolve()
      expect(actual).toEqual(canonical)
      guard(); capturedGuard()
      await gate.promise
      guard(); capturedGuard(); actualDispatch()
      return { status: 'display', text: 'open', navigation: {
        kind: 'settings', target: actual, ownerId: 1, intentRevision: 1 } }
    })
    h.invoke.mockClear(); h.prepare.mockClear(); h.validateTarget.mockClear()
    const work = h.send(logical, '/settings')
    await entered.promise
    await h.select(target(2, '/other'))
    await h.select({ ...logical, selectionRevision: 3 })
    expect(() => capturedGuard()).toThrow('stale-selection')
    gate.resolve()
    const response = await work
    expect(response).toMatchObject({ phase: 'not-sent', errorCode: 'native-command', command: { status: 'unavailable' } })
    expect(response.command).not.toHaveProperty('navigation')
    expect(actualDispatch).not.toHaveBeenCalled()
    expect(h.invoke).not.toHaveBeenCalled()
    expect(h.prepare).not.toHaveBeenCalled(); expect(h.validateTarget).not.toHaveBeenCalled()
  })

  it.each(['send', 'queue'] as const)('consumes retired /agents before %s reaches the runtime', async kind => {
    const executeCommand = vi.fn<NonNullable<NativeConversationDependencies['executeCommand']>>()
    const h = harness({ executeCommand }); await h.select()
    const response = await h.send(target(), '/AGENTS\nextra', kind)
    expect(response).toMatchObject({ phase: 'not-sent', errorCode: 'native-command', command: { status: 'unsupported' } })
    expect(response.command).not.toHaveProperty('navigation')
    expect(executeCommand).not.toHaveBeenCalled(); expect(h.invoke).not.toHaveBeenCalled()
    expect(h.prepare).not.toHaveBeenCalled(); expect(h.validateTarget).not.toHaveBeenCalled()
  })

  it('never routes queued core commands through the command hook or SDK', async () => {
    const executeCommand = vi.fn<NonNullable<NativeConversationDependencies['executeCommand']>>()
    const h = harness({ executeCommand }); await h.select()
    for (const command of DESKTOP_SLASH_COMMAND_NAMES) {
      const response = await h.send(target(), `/${command}`, 'queue')
      expect(response).toMatchObject({ phase: 'not-sent', errorCode: 'native-command', command: { status: 'display' } })
      expect(response.command).not.toHaveProperty('navigation')
    }
    expect(executeCommand).not.toHaveBeenCalled(); expect(h.invoke).not.toHaveBeenCalled()
    expect(h.prepare).not.toHaveBeenCalled(); expect(h.validateTarget).not.toHaveBeenCalled()
  })

  it('intercepts every core command before SDK activity, preserving SDK resource commands', async () => {
    const h = harness(); await h.select()
    for (const command of DESKTOP_SLASH_COMMAND_NAMES) {
      expect(await h.send(target(), ` /${command}\nmalformed arguments `, 'queue'))
        .toMatchObject({ phase: 'not-sent', errorCode: 'native-command' })
    }
    expect(h.invoke).not.toHaveBeenCalled()
    expect(await h.send(target(), '/skill:resource')).toMatchObject({ phase: 'accepted' })
    expect(h.invoke).toHaveBeenCalledWith('agent.send', { message: '/skill:resource' }, expect.any(Function), expect.any(Function))
  })

  it('checks real live identity and executes false YOLO/mode before exactly one queue call', async () => {
    const h = harness(); await h.select()
    expect(await h.send(target(), 'queue me', 'queue')).toMatchObject({ phase: 'accepted' })
    expect(h.invoke.mock.calls.map(c => c[0])).toEqual(['project.trust.get', 'agent.start', 'session.switch',
      'agent.yolo.set', 'agent.mode.set', 'project.trust.get', 'session.state', 'agent.queue'])
    expect(h.validateTarget).toHaveBeenCalledWith(target(), expect.any(Function))
    expect(h.prepare).toHaveBeenCalledWith(target(), expect.any(Function))
    expect(h.invoke).toHaveBeenCalledWith('agent.yolo.set', { enabled: false })
    expect(h.invoke).toHaveBeenCalledWith('agent.mode.set', { mode: 'plan' })
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.queue')).toHaveLength(1)
  })

  it.each(['send', 'queue'] as const)('reports confirmed model absence before first %s dispatch', async kind => {
    const h = harness()
    const fresh = { ...target(), sessionId: null, sessionPath: null }
    await h.select(fresh)
    const normalInvoke = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation((method, params) => method === 'session.state'
      ? Promise.resolve({ ...h.state(), provider: undefined, model: undefined, modelId: undefined })
      : normalInvoke(method, params))
    expect(await h.send(fresh, 'hello', kind)).toEqual({ target: fresh, phase: 'not-sent', errorCode: 'model-unavailable' })
    expect(h.invoke.mock.calls.map(([method]) => method)).not.toContain(`agent.${kind}`)
    expect(h.service.selectedTarget()).toEqual(fresh)

    h.invoke.mockImplementation(normalInvoke)
    expect(await h.send(fresh, 'hello', kind)).toMatchObject({ phase: 'accepted' })
  })

  it('adopts new identity only from real STATE and reuses it on subsequent input', async () => {
    const h = harness()
    const fresh = { ...target(), sessionId: null, sessionPath: null }
    await h.select(fresh)
    expect(await h.send(fresh)).toMatchObject({ phase: 'accepted', target: target() })
    expect(await h.send(fresh)).toMatchObject({ phase: 'accepted', target: target() })
    expect(h.invoke.mock.calls.filter(c => c[0] === 'session.new')).toHaveLength(1)
    expect(h.invoke).toHaveBeenCalledWith('session.state', { target: target() })
    expect(h.service.selectedTarget()).toEqual(target())
  })

  it('uses the combined switch and captured Send for an unbound saved session', async () => {
    const prepareResume = vi.fn<NonNullable<NativeConversationDependencies['prepareResume']>>()
    const captureSend = vi.fn<NonNullable<NativeConversationDependencies['captureSend']>>()
    const h = harness({ prepareResume, captureSend })
    const info = { ...h.state(), isStreaming: true }
    prepareResume.mockResolvedValue(info)
    const dispatch = vi.fn(async () => {})
    captureSend.mockResolvedValue({ mode: 'plan', info, dispatch })
    await h.select()
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(prepareResume).toHaveBeenCalledExactlyOnceWith(target(), expect.any(Function))
    expect(dispatch).toHaveBeenCalledOnce()
    expect(h.invoke.mock.calls.map(([method]) => method)).toEqual(['project.trust.get', 'project.trust.get'])
    expect(h.prepare).not.toHaveBeenCalled()
    expect(h.validateTarget).not.toHaveBeenCalled()
  })

  it('refuses wrong prepared send identity and delegates stop target validation without reading state', async () => {
    const h = harness(); await h.select(); h.setTarget(target(1, '/other'))
    expect(await h.send()).toMatchObject({ phase: 'not-sent', errorCode: 'scope-unverified' })
    expect(h.invoke).toHaveBeenCalledWith('session.switch', { sessionPath: target().sessionPath })
    expect(h.invoke.mock.calls.some(c => c[0] === 'agent.send')).toBe(false)
    h.invoke.mockClear()
    h.invoke.mockRejectedValueOnce(new Error('No actual selected stop target'))
    expect(await h.abort()).toMatchObject({ phase: 'not-sent', errorCode: 'preparation-failed' })
    expect(h.invoke.mock.calls.map(c => c[0])).toEqual(['agent.abort'])
    expect(h.invoke).not.toHaveBeenCalledWith('agent.abort', {})
  })

  it('aborts an exact existing runtime after metadata-only selection ABA without preparing it', async () => {
    const h = harness(); await h.select(); await h.send()
    await h.select(target(2, '/b')); await h.select(target(3))
    h.invoke.mockClear(); h.prepare.mockClear(); h.validateTarget.mockClear()
    expect(await h.abort(target(3))).toMatchObject({ phase: 'accepted', target: target(3) })
    expect(h.invoke.mock.calls.map(c => c[0])).toEqual(['agent.abort'])
    expect(h.invoke).toHaveBeenCalledWith('agent.abort', { target: target(3) })
    expect(h.prepare).not.toHaveBeenCalled(); expect(h.validateTarget).not.toHaveBeenCalled()
  })

  it('preserves an accepted abort after its display selection retires', async () => {
    const h = harness(); await h.select()
    const wait = deferred(), entered = deferred(), normal = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, p) => { if (method === 'agent.abort') { entered.resolve(); return wait.promise }; return normal(method, p) })
    const abort = h.abort(); await entered.promise
    await h.select(target(2, '/b')); wait.resolve()
    expect(await abort).toMatchObject({ phase: 'accepted', target: target() })
    expect(h.prepare).not.toHaveBeenCalled()
  })

  it('never automatically repeats a called send and leaves the backend usable for explicit input', async () => {
    const h = harness(); await h.select()
    const normal = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, p) => {
      if (method === 'agent.send') throw new Error('RPC rejected after delivery')
      return normal(method, p)
    })
    expect(await h.send()).toMatchObject({ phase: 'unknown', errorCode: 'dispatch-unknown' })
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.send')).toHaveLength(1)
    // A matched explicit abort remains usable after unknown input delivery.
    expect(await h.abort()).toMatchObject({ phase: 'accepted' })
    expect(h.invoke).toHaveBeenCalledWith('agent.abort', { target: target() })
    h.invoke.mockImplementation(normal)
    expect(await h.send(target(), 'explicit next message')).toMatchObject({ phase: 'accepted' })
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.send').map(([, p]) => p)).toEqual([
      { message: 'hello' }, { message: 'explicit next message' }
    ])
  })

  it.each(['select', 'abort', 'owner'] as const)(
    'preserves positive dispatch acceptance after %s retires its display intent', async retirement => {
      for (const kind of ['send', 'queue'] as const) {
        const h = harness(); await h.select()
        const wait = deferred(); const entered = deferred()
        const normal = h.invoke.getMockImplementation()!
        h.invoke.mockImplementation(async (method, p) => {
          if (method === `agent.${kind}`) { entered.resolve(); return wait.promise }
          return normal(method, p)
        })
        const first = h.send(target(), 'hello', kind); await entered.promise
        const originalInfo = h.state()
        if (retirement === 'select') {
          const b = target(2, '/b'); await h.select(b); h.setTarget(b)
        } else if (retirement === 'abort') {
          expect(await h.abort()).toMatchObject({ phase: 'accepted' })
        } else h.retire()
        const callsAtResolution = h.invoke.mock.calls.length
        wait.resolve()
        expect(await first).toEqual({ phase: 'accepted', target: target(), info: originalInfo })
        expect(h.invoke).toHaveBeenCalledTimes(callsAtResolution)
        expect(h.invoke.mock.calls.filter(c => c[0] === `agent.${kind}`)).toHaveLength(1)
        if (retirement !== 'owner') {
          const next = retirement === 'select' ? target(2, '/b') : target()
          h.invoke.mockImplementation(normal)
          expect(await h.send(next)).toMatchObject({ phase: 'accepted', target: next })
        }
      }
    })

  it('holds a real abort Promise, refusing duplicate abort and competing input', async () => {
    const h = harness(); await h.select(); await h.send()
    const wait = deferred(); const entered = deferred()
    const normal = h.invoke.getMockImplementation()!
    h.invoke.mockImplementation(async (method, p) => {
      if (method === 'agent.abort') { entered.resolve(); return wait.promise }
      return normal(method, p)
    })
    const first = h.abort(); await entered.promise
    expect(await h.abort()).toMatchObject({ errorCode: 'operation-pending' })
    expect(await h.send()).toMatchObject({ errorCode: 'operation-pending' })
    wait.resolve()
    expect(await first).toMatchObject({ phase: 'accepted' })
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.abort')).toHaveLength(1)
  })

  it('reuses only its positively applied backend mode to admit subsequent queue input', async () => {
    const h = harness(); await h.select()
    expect(await h.send()).toMatchObject({ phase: 'accepted' })
    expect(await h.send(target(), 'next', 'queue')).toMatchObject({ phase: 'accepted' })
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.mode.set')).toHaveLength(1)
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.yolo.set')).toHaveLength(2)
    expect(h.invoke.mock.calls.filter(c => c[0] === 'agent.queue')).toHaveLength(1)
  })

  it('checks owner after every await and keeps preparation pending until actual release', async () => {
    const h = harness(); await h.select()
    const wait = deferred(); h.invoke.mockImplementationOnce(() => wait.promise)
    const first = h.send(); h.retire(); wait.resolve({ decision: 'trusted' })
    expect(await first).toMatchObject({ phase: 'not-sent', errorCode: 'owner-retired' })
    expect(h.invoke).toHaveBeenCalledTimes(1)
  })

  it('validates existing headers before any start or switch and skips validation for new intent', async () => {
    const h = harness(); await h.select()
    h.validateTarget.mockRejectedValueOnce(new Error('header mismatch'))
    expect(await h.send()).toMatchObject({ phase: 'not-sent', errorCode: 'preparation-failed' })
    expect(h.invoke.mock.calls.map(c => c[0])).toEqual(['project.trust.get'])
    expect(h.prepare).not.toHaveBeenCalled()
    const fresh = { ...target(2), sessionPath: null, sessionId: null }
    await h.select(fresh)
    expect(await h.send(fresh)).toMatchObject({ phase: 'accepted' })
    expect(h.validateTarget).toHaveBeenCalledTimes(1)
    expect(h.invoke).toHaveBeenCalledWith('session.new', {})
  })

  it('awaits explicit real startup before STATE and dispatch, retaining its slot across ABA', async () => {
    const h = harness(); await h.select()
    const wait = deferred(); const entered = deferred()
    h.prepare.mockImplementationOnce(async (_target, assertCurrent) => {
      entered.resolve()
      await wait.promise
      assertCurrent()
      return h.state()
    })
    const first = h.send(); await entered.promise
    expect(h.invoke.mock.calls.map(c => c[0])).toEqual(['project.trust.get', 'agent.start', 'session.switch'])
    await h.select(target(2, '/b')); await h.select(target(3))
    expect(await h.send(target(3))).toMatchObject({ errorCode: 'operation-pending' })
    wait.resolve()
    expect(await first).toMatchObject({ phase: 'not-sent', errorCode: 'stale-selection' })
    expect(h.invoke.mock.calls.some(c => c[0] === 'agent.send' || c[0] === 'session.state')).toBe(false)
  })

  it('starts a fresh session only on explicit Send and accepts its allocated live header', async () => {
    const h = harness()
    const fresh = { ...target(), sessionPath: null, sessionId: null }
    await h.select(fresh)
    expect(h.invoke).not.toHaveBeenCalled()
    expect(h.prepare).not.toHaveBeenCalled()
    expect(await h.send(fresh)).toMatchObject({ phase: 'accepted', target: target() })
    expect(h.invoke.mock.calls.map(c => c[0])).toEqual(['project.trust.get', 'agent.start', 'session.new',
      'agent.yolo.set', 'agent.mode.set', 'project.trust.get', 'session.state', 'agent.send'])
    expect(h.prepare).toHaveBeenCalledTimes(1)
  })

  it('validates exact raw schemas, positive safe revisions and UTF16 budget', () => {
    expect(() => parseNativeConversationParams('conversation.select', raw({ target: { ...target(), sessionId: null } }))).toThrow()
    expect(() => parseNativeConversationParams('conversation.select', raw({ target: target(0) }))).toThrow()
    expect(() => parseNativeConversationParams('conversation.select', '{"target":{},"target":{}}')).toThrow()
    expect(() => parseNativeConversationParams('conversation.send', raw({ target: target(), message: '😀'.repeat(6001), kind: 'send', mode: 'build' }))).not.toThrow()
    expect(() => parseNativeConversationParams('conversation.send', raw({ target: target(), message: '😀'.repeat(6000), kind: 'send', mode: 'build' }))).not.toThrow()
  })
})
