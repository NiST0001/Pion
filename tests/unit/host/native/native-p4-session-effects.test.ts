import { describe, expect, it } from 'vitest'
import { createNativeP4SessionEffects, parseSessionEffectArgs, publishNativeSessionEffectResponse, type NativeSessionEffectPorts } from '../../../../src/host/native/business/session-effects'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

const old = { cwd: '/isolated', sessionPath: '/isolated/a.jsonl', sessionId: 'a', selectionRevision: 4 }
const fresh = { ...old, sessionPath: '/isolated/b.jsonl', sessionId: 'b', selectionRevision: 5 }
const take = { effectId: 'effect-1', target: fresh, selectionEpoch: 9, selectionIntent: 4, viewEpoch: 9, draftRevision: 12, rootEmpty: true }
function fixture(options: { kind?: 'new-draft'; text?: string; twoImages?: boolean; target?: typeof take.target | { cwd: string; sessionPath: null; sessionId: null; selectionRevision: number } } = {}) {
  const actual = options.target ?? fresh
  let selected: import('../../../../src/shared/desktop-protocol/native-conversation').NativeConversationTarget = old, payloadRetained = true, ownerLive = true, taken = false
  const order: string[] = []
  const context: NativeBusinessContext = { target: old, ownerId: 3, intentRevision: 20,
    assertCurrent() { if (selected !== old) throw new Error('old selection retired') } }
  const ports: NativeSessionEffectPorts = {
    owner: {},
    assertOwner(id, view) { if (!ownerLive || id !== 3 || view !== 9) throw new Error('owner retired') },
    adopted(target) { selected = target },
    assertAdopted(target) { if (JSON.stringify(selected) !== JSON.stringify(target)) throw new Error('adopted choice retired') },
    conversation: {
      adopt(target, guard, adoption) { guard(); expect(adoption).toEqual(options.kind === 'new-draft' ? { allowNewDraft: true } : undefined); order.push('adopt'); selected = target; return target },
      assertSelected(target) { return () => { if (JSON.stringify(selected) !== JSON.stringify(target)) throw new Error('wrong actual target') } }
    },
    attachments: { importImages(_owner, target, effectId, images, guard) {
      guard(); expect(target).toEqual(actual); expect(effectId).toBe('effect-1'); if (!options.kind) expect(images[0].data).toBe('PRIVATE'); order.push('stage')
      return images.map((image, index) => ({ id: index === 0 ? 'opaque-1' : 'opaque-0', name: `Image ${index + 1}`,
        mimeType: image.mimeType as 'image/png' | 'image/jpeg', width: 1, height: 1, byteLength: 8 }))
    } },
    source: {
      takeEffect(request, guard, adopt) {
        if (taken) throw new Error('one use')
        expect(request.draftRevision).toBe(12); guard(); taken = true
        return adopt({ effectId: 'effect-1', ...(options.kind ? { kind: options.kind } : {}), target: actual,
          text: options.text ?? (options.kind ? '' : 'original'), images: options.kind ? [] : [
            { type: 'image', mimeType: 'image/png', data: 'PRIVATE' },
            ...(options.twoImages ? [{ type: 'image' as const, mimeType: 'image/jpeg', data: 'PRIVATE2' }] : [])] }, guard)
      },
      ackEffect(_id, _target, guard) { guard(); payloadRetained = false }
    }
  }
  const service = createNativeP4SessionEffects(ports)
  return { service, context, order, retained: () => payloadRetained, retire: () => { ownerLive = false } }
}
describe('native session effect owner transaction', () => {
  it('stages private images, adopts synchronously, publishes through the new guard and retains until actual ACK', () => {
    const f = fixture(), result = f.service.execute('effect.take', take, f.context)
    expect(f.order).toEqual(['stage', 'adopt'])
    expect(f.retained()).toBe(true)
    expect(() => f.context.assertCurrent()).toThrow('retired')
    const response = publishNativeSessionEffectResponse({ domain: 'sessions', operation: 'effect.take', target: old, intentRevision: 20 }, result)
    expect(response.target).toEqual(old)
    expect(JSON.stringify(response)).not.toContain('PRIVATE')
    expect(response.payload).toMatchObject({ phase: 'taken', text: 'original', target: fresh, attachments: [{ id: 'opaque-1' }] })
    const actual = (response.payload as { target: typeof fresh }).target
    const ackContext = { ...f.context, target: actual, assertCurrent() {} }
    expect(() => f.service.execute('effect.ack', { effectId: 'effect-1', target: actual, viewEpoch: 9, draftRevision: 12, appliedReceipt: 12 }, ackContext)).toThrow('ACK mismatch')
    expect(f.retained()).toBe(true)
    f.service.execute('effect.ack', { effectId: 'effect-1', target: actual, viewEpoch: 9, draftRevision: 12, appliedReceipt: 13 }, ackContext)
    expect(f.retained()).toBe(false)
  })
  it('for same-session adoption, returns text and opaque images in source order', () => {
    const target = { ...old, selectionRevision: 5 }, f = fixture({ target, twoImages: true })
    const result = f.service.execute('effect.take', { ...take, target }, f.context)
    expect(result.payload).toMatchObject({ phase: 'taken', target, text: 'original',
      attachments: [{ id: 'opaque-1', mimeType: 'image/png' }, { id: 'opaque-0', mimeType: 'image/jpeg' }] })
    expect(JSON.stringify(result.payload)).not.toContain('PRIVATE')
    expect(() => f.service.execute('effect.take', { ...take, target }, f.context)).toThrow()
  })
  it('rejects a second take and retired-owner publication without clearing the payload', () => {
    const f = fixture(), result = f.service.execute('effect.take', take, f.context)
    expect(() => f.service.execute('effect.take', take, f.context)).toThrow()
    f.retire()
    expect(() => result.assertPublishable()).toThrow('owner retired')
    expect(f.retained()).toBe(true)
  })
  it('admits null identity solely from the private retained new-draft kind', () => {
    const target = { cwd: old.cwd, sessionPath: null, sessionId: null, selectionRevision: 5 }
    const good = fixture({ kind: 'new-draft', target })
    expect(good.service.execute('effect.take', { ...take, target }, good.context).payload).toMatchObject({ kind: 'new-draft', target, text: '', attachments: [] })
    const bad = fixture({ target })
    expect(() => bad.service.execute('effect.take', { ...take, target }, bad.context)).toThrow('Actual effect target required')
    expect(bad.order).toEqual([])
    expect(() => parseSessionEffectArgs('effect.take', { ...take, target, allowNewDraft: true })).toThrow()
  })
  it('preserves complete long text for the existing segmented lane', () => {
    for (const text of ['a'.repeat(12_001), '😀'.repeat(6_001), 'a'.repeat(256 * 1024)]) {
      const f = fixture({ text })
      expect(f.service.execute('effect.take', take, f.context).payload).toMatchObject({ text })
      expect(f.order).toEqual(['stage', 'adopt'])
      expect(f.retained()).toBe(true)
    }
  })
  it('rejects NUL before private image staging and adoption', () => {
    const f = fixture({ text: 'a\0b' })
    expect(() => f.service.execute('effect.take', take, f.context)).toThrow('Invalid effect text')
    expect(f.order).toEqual([]); expect(f.retained()).toBe(true)
    expect(() => f.service.execute('effect.take', take, f.context)).toThrow('one use')
  })
  it('accepts only the actual source migration destination', () => {
    const target = { ...fresh, cwd: '/registered' }, f = fixture({ target })
    expect(f.service.execute('effect.take', { ...take, target }, f.context).payload).toMatchObject({ target })
  })
  it('strictly validates explicit empty intent, target and applied numeric receipt', () => {
    const effectId = 'e'.repeat(513)
    expect(parseSessionEffectArgs('effect.take', { ...take, effectId }).effectId).toBe(effectId)
    expect(() => parseSessionEffectArgs('effect.take', { ...take, rootEmpty: false })).toThrow()
    expect(() => parseSessionEffectArgs('effect.take', { ...take, images: ['PRIVATE'] })).toThrow()
    expect(() => parseSessionEffectArgs('effect.take', { ...take, target: { ...fresh, sessionId: null } })).toThrow()
    expect(() => parseSessionEffectArgs('effect.ack', { effectId: 'effect-1', target: fresh, viewEpoch: 9, draftRevision: 12, appliedReceipt: NaN })).toThrow()
  })
})
