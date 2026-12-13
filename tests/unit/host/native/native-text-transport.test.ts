import { describe, expect, it } from 'vitest'
import { NativeTextTransport, needsTextDownload } from '../../../../src/host/native/conversation/text-transport'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { AGENT_FRAME_BYTES } from '../../../../src/host/agent-pipe'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
const target = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }
const params = { target, message: '', kind: 'send', mode: 'build' }
const raw = JSON.stringify
function fixture() {
  let live = true
  const guard = () => { if (!live) throw new Error('retired') }
  return { transport: new NativeTextTransport(guard, () => guard), retire: () => { live = false } }
}
describe('connection-private segmented text', () => {
  it('uploads UTF-8 chunks and resolves a one-shot receipt to the complete original text', () => {
    const { transport } = fixture()
    const { id } = transport.request('session.text.begin', raw({ operation: 'conversation.send', params })) as { id: string }
    const chunk = '界😀\0'.repeat(10_000), count = 40
    for (let sequence = 0; sequence < count; sequence++) {
      const append = { target, id, sequence, text: chunk }
      expect(() => parseAgentRequest(raw({ kind: 'request', id: sequence + 1, method: 'session.text.append', params: append }))).not.toThrow()
      transport.request('session.text.append', raw(append))
    }
    transport.request('session.text.finish', raw({ target, id, sequence: count }))
    const opaque = { ...params, message: { textReceipt: id } }
    const request = parseAgentRequest(raw({ kind: 'request', id: 99, method: 'conversation.send',
      params: { ...opaque, target: { ...target, backendId: 'foreign' }, bytes: 'private' } }))
    expect(request.params).toEqual(opaque)
    if (request.method !== 'conversation.send') throw new Error('expected send')
    const changed = parseAgentRequest(raw({ ...request, params: { ...opaque, mode: 'plan' } }))
    if (changed.method !== 'conversation.send') throw new Error('expected send')
    expect(() => transport.resolve(changed)).toThrow('Text receipt retired')
    const prepared = transport.resolve(request)!
    expect(prepared.request.params).toEqual({ ...params, message: chunk.repeat(count) })
    expect(() => transport.resolve(request)).toThrow()
    prepared.settle()
    expect(() => transport.resolve(request)).toThrow()
  })
  it('accepts extension fields and frame-sized text while rejecting target and sequence changes', () => {
    const { transport } = fixture()
    expect(transport.request('session.text.begin', raw({ operation: 'conversation.send', params: { ...params, injected: true } }))).toHaveProperty('id')
    const { id } = transport.request('session.text.begin', raw({ operation: 'conversation.send', params })) as { id: string }
    expect(() => transport.request('session.text.append', raw({ target, id, sequence: 1, text: 'x' }))).toThrow()
    const append = { target, id, sequence: 0, text: '界'.repeat(200_000) }
    expect(() => parseAgentRequest(raw({ kind: 'request', id: 1, method: 'session.text.append', params: append }))).not.toThrow()
    expect(transport.request('session.text.append', raw(append))).toEqual({ sequence: 1 })
    expect(() => transport.request('session.text.release', raw({ target: { ...target, selectionRevision: 2 }, id }))).toThrow()
  })
  it('uses the encoded reply instead of a text-only threshold for downloads', () => {
    const reply = { target, revision: 3, text: '界'.repeat(30_000) }
    expect(needsTextDownload(reply, reply.text)).toBe(false)
    const bytes = Buffer.byteLength(raw({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true, value: reply }))
    reply.text += 'x'.repeat(AGENT_FRAME_BYTES - bytes)
    expect(needsTextDownload(reply, reply.text)).toBe(false)
    expect(needsTextDownload({ ...reply, text: reply.text + '"' }, reply.text + '"')).toBe(true)
    const text = '\n'.repeat(AGENT_FRAME_BYTES / 2)
    expect(needsTextDownload({ payload: { target, text } }, text)).toBe(true)
  })
  it('downloads losslessly through the unchanged G1 display budget and retires ownership', () => {
    const f = fixture(), text = '\n界🙂\0'.repeat(170_000)
    const { textReceipt: id } = f.transport.download({ target }, text)
    let actual = '', sequence = 0
    for (;;) {
      const value = f.transport.request('session.text.read', raw({ target, id, sequence })) as { text: string; sequence: number; done: boolean }
      expect(Buffer.byteLength(JSON.stringify({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true, value }))).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
      expect(nativeDisplayPayload(value)).toEqual(value)
      actual += value.text; sequence = value.sequence
      if (value.done) break
    }
    expect(actual).toBe(text)
    f.retire()
    expect(() => f.transport.request('session.text.read', raw({ target, id, sequence }))).toThrow()
  })
})
