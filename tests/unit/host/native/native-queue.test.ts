import { describe, expect, it, vi } from 'vitest'
import { createNativeConversationService } from '../../../../src/host/native/conversation/conversation'
import { createNativeQueueService, type NativeQueueDependencies } from '../../../../src/host/native/conversation/queue'
import { parseNativeQueueParams, type NativeQueueParameters } from '../../../../src/shared/desktop-protocol/native-queue'
import { QueuedMessageTargetError } from '../../../../src/shared/types'

const params = (runId = 'run-1'): NativeQueueParameters => ({
  target: { cwd: '/project', sessionPath: '/project/session.jsonl', sessionId: 'session-1', selectionRevision: 1 },
  queue: { backendId: 'backend-1', revision: 3, runId }
})
const raw = (runId?: string) => JSON.stringify(params(runId))
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
function harness() {
  const invoke = vi.fn<NativeQueueDependencies['invoke']>().mockResolvedValue(undefined)
  const assertCurrent = vi.fn<NativeQueueDependencies['assertCurrent']>()
  const retainEdit = vi.fn<NativeQueueDependencies['retainEdit']>().mockResolvedValue({ text: 'original',
    attachments: [{ id: 'opaque-1', mimeType: 'image/png', byteLength: 7 }] })
  const service = createNativeQueueService({ invoke, assertCurrent, retainEdit,
    captureSendSelection: target => () => assertCurrent(target) })
  return { service, invoke, assertCurrent, retainEdit }
}

describe('native queue identity adapter', () => {
  it('requires raw strict fields, decoded unique keys, canonical safe integers and actual IDs', () => {
    expect(parseNativeQueueParams('queue.edit', raw())).toEqual(params())
    const invalid = [params(), raw().replace('"revision":3', '"revision":3.0'),
      raw().replace('"revision":3', '"revision":9007199254740992'),
      raw().replace('"revision":3', '"revision":-0'),
      raw().replace('"revision":3', '"revision":3,"revis\\u0069on":3'),
      raw().replace('"runId":"run-1"', '"runId":""'),
      raw().replace('"selectionRevision":1', '"selectionRevision":0'),
      raw().replace('"runId":"run-1"', '"runId":"run-1","index":0'),
      JSON.stringify({ ...params(), body: 'guess' })]
    for (const input of invalid) expect(() => parseNativeQueueParams('queue.edit', input)).toThrow()
  })

  it('passes exact fences once to existing operations without state/start/SDK calls', async () => {
    const h = harness()
    for (const [method, phase] of [['queue.remove', 'removed'], ['queue.send', 'accepted']] as const) {
      expect(await h.service.request(method, raw())).toMatchObject({ phase, target: params().target, runId: 'run-1' })
      const request = { cwd: '/project', sessionFile: '/project/session.jsonl',
        runId: 'run-1', backendId: 'backend-1', queueRevision: 3 }
      if (method === 'queue.send') expect(h.invoke).toHaveBeenLastCalledWith(method, request,
        { sessionId: 'session-1', assertCurrent: expect.any(Function) })
      else expect(h.invoke).toHaveBeenLastCalledWith(method, request)
    }
    expect(h.invoke).toHaveBeenCalledTimes(2)
    expect(h.retainEdit).not.toHaveBeenCalled()
  })

  it.each(['Stop', 'A→B→A'] as const)('fences pending native promotion after %s', async retirement => {
    const { target, queue } = params()
    const liveState = { cwd: target.cwd, sessionPath: target.sessionPath, backendId: queue.backendId }
    const invoke = vi.fn(async (method: string) => method === 'session.state'
      ? { sessionId: target.sessionId, sessionFile: target.sessionPath, liveState } : undefined)
    const conversation = createNativeConversationService({ invoke, assertCurrent: () => {},
      prepare: vi.fn(), validateTarget: vi.fn() })
    const select = (value: typeof target) => conversation.request('conversation.select', JSON.stringify({ target: value }))
    await select(target)
    const entered = deferred<void>()
    const wait = deferred<void>()
    const sent = vi.fn()
    const service = createNativeQueueService({
      assertCurrent: value => { conversation.assertSelected(value) },
      captureSendSelection: conversation.assertSelected,
      retainEdit: vi.fn(),
      invoke: async (_method, request, guard) => {
        if (!guard) throw new Error('Missing native guard')
        await conversation.dispatchQueuedSend(request.backendId, guard.assertCurrent, async assertCurrent => {
          entered.resolve()
          expect(guard.sessionId).toBe(target.sessionId)
          await wait.promise
          try { assertCurrent() } catch { throw new QueuedMessageTargetError('Retired during preparation') }
          sent()
        })
      }
    })
    const promotion = service.request('queue.send', raw())
    await entered.promise
    if (retirement === 'Stop') {
      expect(await conversation.request('conversation.abort', JSON.stringify({ target }))).toMatchObject({ phase: 'accepted' })
      expect(invoke).toHaveBeenCalledWith('agent.abort', { target, expectedBackendId: queue.backendId })
    } else {
      await select({ ...target, sessionPath: '/project/b.jsonl', sessionId: 'session-b', selectionRevision: 2 })
      await select({ ...target, selectionRevision: 3 })
    }
    expect(service.operationPending).toBe(true)
    wait.resolve()
    expect(await promotion).toMatchObject({ phase: 'rejected', publishable: false })
    expect(sent).not.toHaveBeenCalled()
  })

  it('checks conversation quarantine against the queued backend ID', async () => {
    const { target, queue } = params()
    const conversation = createNativeConversationService({ assertCurrent: () => {},
      prepare: vi.fn(), validateTarget: vi.fn(), invoke: async method => {
        if (method === 'agent.abort') throw new Error('Unknown abort')
        return { sessionId: target.sessionId, sessionFile: target.sessionPath,
          liveState: { cwd: target.cwd, sessionPath: target.sessionPath, backendId: queue.backendId } }
      } })
    const wire = JSON.stringify({ target })
    await conversation.request('conversation.select', wire)
    expect(await conversation.request('conversation.abort', wire)).toMatchObject({ phase: 'unknown' })
    const dispatch = vi.fn().mockResolvedValue(undefined)
    const guard = conversation.assertSelected(target)
    await expect(conversation.dispatchQueuedSend(queue.backendId, guard, dispatch)).rejects.toBeInstanceOf(QueuedMessageTargetError)
    expect(dispatch).not.toHaveBeenCalled()
    await conversation.dispatchQueuedSend('replacement-backend', guard, dispatch)
    expect(dispatch).toHaveBeenCalledOnce()
  })

  it('projects retained metadata only, preserving original payload solely in retention', async () => {
    const h = harness()
    const image = { type: 'image', data: 'PRIVATE_BASE64', mimeType: 'image/png' }
    h.invoke.mockResolvedValue({ runId: 'run-1', text: 'original', images: [image] })
    const retained = { text: 'original', attachments: [
      { id: 'opaque-1', mimeType: 'image/png', byteLength: 7, data: 'PRIVATE_BASE64' }
    ] }
    h.retainEdit.mockResolvedValue(retained)
    const result = await h.service.request('queue.edit', raw())
    expect(result).toMatchObject({ phase: 'edited', publishable: true,
      payload: { text: 'original', attachments: [{ id: 'opaque-1', mimeType: 'image/png', byteLength: 7 }] } })
    expect(JSON.stringify(result)).not.toContain('PRIVATE_BASE64')
    expect(h.retainEdit).toHaveBeenCalledWith({ runId: 'run-1', text: 'original', images: [image] },
      params().target, expect.any(Function))
  })

  it('holds the real Promise through asynchronous retention and drains after retirement', async () => {
    const h = harness()
    const taken = deferred<unknown>()
    const retained = deferred<{ text: string; attachments: [] }>()
    h.invoke.mockImplementation(() => taken.promise)
    h.retainEdit.mockImplementation(() => retained.promise)
    const first = h.service.request('queue.edit', raw())
    await Promise.resolve()
    expect(await h.service.request('queue.remove', raw('other'))).toMatchObject({ errorCode: 'operation-pending' })
    h.service.retire()
    let drained = false
    const drain = h.service.drain().then(() => { drained = true })
    taken.resolve({ runId: 'run-1', text: 'original', images: [] })
    await Promise.resolve(); await Promise.resolve()
    expect(h.retainEdit).toHaveBeenCalledTimes(1)
    expect(h.service.operationPending).toBe(true)
    expect(drained).toBe(false)
    retained.resolve({ text: 'original', attachments: [] })
    expect(await first).toMatchObject({ phase: 'edited', publishable: false, runId: 'run-1' })
    expect(await first).toHaveProperty('payload', { text: 'original', attachments: [] })
    await drain
    expect(h.service.operationPending).toBe(false)
  })

  it('preserves a completed fact while rejecting ABA publication; stale preflight makes no call', async () => {
    const h = harness()
    const wait = deferred<unknown>()
    h.invoke.mockImplementation(() => wait.promise)
    const first = h.service.request('queue.remove', raw())
    await Promise.resolve()
    h.assertCurrent.mockImplementation(() => { throw new Error('old selection revision') })
    wait.resolve(undefined)
    expect(await first).toMatchObject({ phase: 'removed', publishable: false })
    expect(await h.service.request('queue.send', raw())).toMatchObject({ phase: 'rejected', errorCode: 'stale-owner' })
    expect(h.invoke).toHaveBeenCalledTimes(1)
  })

  it('classifies target errors only before a completed take, retaining unknown recovery after retention fails', async () => {
    const h = harness()
    h.invoke.mockRejectedValueOnce(new QueuedMessageTargetError('stale queue'))
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ phase: 'rejected' })
    h.invoke.mockResolvedValue({ runId: 'run-1', text: 'original', images: [] })
    h.retainEdit.mockRejectedValueOnce(new QueuedMessageTargetError('retention failed after take'))
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ phase: 'unknown' })
    expect(await h.service.request('queue.remove', raw('other'))).toMatchObject({ errorCode: 'edit-recovery-pending' })
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ phase: 'edited' })
  })

  it('keeps original unknown isolation through negative recovery and refuses revision substitution', async () => {
    const h = harness()
    h.invoke.mockRejectedValueOnce(new Error('response lost after take'))
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ phase: 'unknown' })
    const changed = params(); changed.queue.revision = 4
    expect(await h.service.request('queue.edit', JSON.stringify(changed))).toMatchObject({ errorCode: 'edit-recovery-pending' })
    h.invoke.mockRejectedValueOnce(new QueuedMessageTargetError('run already dispatched or missing'))
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ phase: 'rejected' })
    expect(await h.service.request('queue.send', raw())).toMatchObject({ errorCode: 'edit-recovery-pending' })
    expect(await h.service.request('queue.edit', raw('other'))).toMatchObject({ errorCode: 'edit-recovery-pending' })
    expect(h.invoke).toHaveBeenCalledTimes(2)
    h.invoke.mockResolvedValueOnce({ runId: 'run-1', text: 'original', images: [] })
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ phase: 'edited' })
    expect(h.invoke).toHaveBeenLastCalledWith('queue.edit', expect.objectContaining({
      backendId: 'backend-1', queueRevision: 3, runId: 'run-1' }))
    expect(await h.service.request('queue.remove', raw('other'))).toMatchObject({ phase: 'removed' })
  })

  it('preserves initial identity across repeated unknown recovery and asynchronous opaque retention', async () => {
    const h = harness()
    h.invoke.mockResolvedValue({ runId: 'run-1', text: 'original', images: [] })
    h.retainEdit.mockRejectedValueOnce(new Error('first retention unknown'))
      .mockRejectedValueOnce(new Error('second retention unknown'))
      .mockRejectedValueOnce(new Error('third retention unknown'))
    for (let attempt = 0; attempt < 3; attempt++) {
      expect(await h.service.request('queue.edit', raw())).toMatchObject({ phase: 'unknown', runId: 'run-1' })
      const future = params(); future.queue.revision = 4
      expect(await h.service.request('queue.edit', JSON.stringify(future))).toMatchObject({ errorCode: 'edit-recovery-pending' })
      expect(await h.service.request('queue.send', raw())).toMatchObject({ errorCode: 'edit-recovery-pending' })
      expect(h.invoke).toHaveBeenCalledTimes(attempt + 1)
    }
    const retention = deferred<{ text: string; attachments: [] }>()
    h.retainEdit.mockImplementationOnce(() => retention.promise)
    const recovered = h.service.request('queue.edit', raw())
    await Promise.resolve(); await Promise.resolve()
    expect(h.service.operationPending).toBe(true)
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ errorCode: 'operation-pending' })
    expect(h.invoke).toHaveBeenCalledTimes(4)
    retention.resolve({ text: 'original', attachments: [] })
    expect(await recovered).toMatchObject({ phase: 'edited', runId: 'run-1',
      payload: { text: 'original', attachments: [] } })
    for (const call of h.invoke.mock.calls) expect(call).toEqual(['queue.edit', {
      cwd: '/project', sessionFile: '/project/session.jsonl', runId: 'run-1',
      backendId: 'backend-1', queueRevision: 3
    }])
    expect(await h.service.request('queue.remove', raw('other'))).toMatchObject({ phase: 'removed' })
  })

  it('never re-invokes recovery while the original Promise remains pending', async () => {
    const h = harness(); const wait = deferred<unknown>()
    h.invoke.mockImplementation(() => wait.promise)
    const first = h.service.request('queue.edit', raw())
    await Promise.resolve()
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ errorCode: 'operation-pending' })
    expect(h.invoke).toHaveBeenCalledTimes(1)
    wait.resolve({ runId: 'run-1', text: 'original', images: [] })
    expect(await first).toMatchObject({ phase: 'edited' })
  })

  it('reports throws as unknown without retry; unknown edits allow only exact-run recovery', async () => {
    const h = harness()
    h.invoke.mockResolvedValue({ runId: 'run-1', text: 'original', images: [] })
    h.retainEdit.mockRejectedValueOnce(new Error('retired after take'))
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ phase: 'unknown' })
    expect(await h.service.request('queue.edit', raw('other'))).toMatchObject({ errorCode: 'edit-recovery-pending' })
    expect(await h.service.request('queue.send', raw())).toMatchObject({ errorCode: 'edit-recovery-pending' })
    expect(h.invoke).toHaveBeenCalledTimes(1)
    expect(await h.service.request('queue.edit', raw())).toMatchObject({ phase: 'edited' })
    h.invoke.mockRejectedValueOnce(new Error('RPC failure after dispatch'))
    expect(await h.service.request('queue.send', raw())).toMatchObject({ phase: 'unknown' })
    expect(h.invoke).toHaveBeenCalledTimes(3)
  })
})
