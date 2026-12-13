import { describe, expect, it, vi } from 'vitest'
import { parseNativeGeneratedImageParams } from '../../../../src/shared/desktop-protocol/native-generated-images'
import { createNativeGeneratedImageService, type NativeGeneratedImageScope } from '../../../../src/host/native/media/generated-image-service'
import type { NativeGeneratedImageSource } from '../../../../src/host/native/media/generated-images'
import type { NativeConversationTarget } from '../../../../src/shared/desktop-protocol/native-conversation'
import * as codec from '../../../../src/host/native/media/attachment-preview-codec'

const a: NativeConversationTarget = { cwd: '/project', sessionPath: '/sessions/a.jsonl', sessionId: 'a', selectionRevision: 4 }
const b: NativeConversationTarget = { cwd: '/project', sessionPath: '/sessions/b.jsonl', sessionId: 'b', selectionRevision: 5 }
const params = (target: NativeConversationTarget, id?: string) => ({ target, ...(id ? { id } : {}) })
const scope = ({ cwd, sessionPath, sessionId }: NativeConversationTarget): NativeGeneratedImageScope => ({ cwd, sessionPath, sessionId })
const binding = { toolCallId: 'call_1', resultEntryId: 'result1', assistantEntryId: 'assistant1' }
const boundParams = (id?: string, selector = binding) => ({ target: a, binding: selector, ...(id ? { id } : {}) })
const writerFence = async () => {}
async function fixture() {
  const bytes = await codec.encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.from([12, 34, 56, 255]) })
  let selected = { ...a }, live = true
  const sources = new WeakMap<object, NativeGeneratedImageSource>()
  const publish = vi.fn()
  const assertSelected = vi.fn((intent: NativeConversationTarget) => {
    const check = () => { if (JSON.stringify(intent) !== JSON.stringify(selected)) throw new Error('stale selection') }
    check(); return check
  })
  const captureClaim = vi.fn((_target: NativeConversationTarget, guard: () => void) => {
    guard()
    return (receipt: object) => { guard(); const source = sources.get(receipt); sources.delete(receipt); return source }
  })
  const service = createNativeGeneratedImageService({ owner: { assertCurrent: () => { if (!live) throw new Error('owner retired') } },
    captureClaim, selectedTarget: () => ({ ...selected }), canonicalTarget: intent => ({ ...intent }), assertSelected, publish })
  function receipt(target = a, evidence?: Pick<NativeGeneratedImageSource, 'toolCallId' | 'verifyBinding'>) {
    const token = Object.freeze({ toJSON: () => { throw new Error('Private receipts stay off JSON') } }), sourceState = { current: true }
    sources.set(token, { cwd: target.cwd, bytes, ...evidence,
      assertCurrent: () => { if (!sourceState.current) throw new Error('source retired') }, details: {
        version: 2, provider: 'openai-codex', requestedModel: 'gpt-image-2', resolvedModel: null,
        path: 'images/result.png', mimeType: 'image/png', byteLength: bytes.byteLength,
        width: 1, height: 1, previewAvailable: false, operation: 'generate', requestedSize: 'auto',
        requestedQuality: 'auto', referenceCount: 0
      } })
    return { token, sourceState }
  }
  return { service, receipt, publish, captureClaim, assertSelected, select: (value: NativeConversationTarget) => { selected = { ...value } },
    retireOwner: () => { live = false } }
}

describe('native generated image service private admission', () => {
  it('binds real source metadata to exact scope, publishes only selected scope and revalidates source on list', async () => {
    const f = await fixture(), first = f.receipt()
    await f.service.retain(first.token, scope(a))
    expect(f.captureClaim.mock.calls[0][0]).toEqual({ ...a, selectionRevision: 1 })
    const listed = f.service.list(params(a))
    expect(listed.target).toEqual(a)
    expect(listed.images).toHaveLength(1)
    const image = listed.images[0]
    expect(image.id).toMatch(/^[0-9a-f-]{36}$/)
    expect(Object.keys(image).sort()).toEqual(['byteLength', 'height', 'id', 'requestedModel', 'resolvedModel', 'width'])
    expect(f.publish).toHaveBeenCalledWith('pion:native-generated-image', { target: a, metadata: image })
    expect(f.service.selectReference(params(a, image.id))).toEqual({ target: a, id: image.id, path: 'images/result.png', mimeType: 'image/png' })
    const preview = await f.service.preview(params(a, image.id))
    expect(Object.keys(preview).sort()).toEqual(['id', 'target', 'thumbnail'])
    expect(preview.thumbnail.width).toBe(1)
    first.sourceState.current = false
    expect(f.service.list(params(a)).images).toEqual([])
    expect(() => f.service.selectReference(params(a, image.id))).toThrow('source retired')
    await f.service.shutdown()
  })
  it('uses the bridge row proof for bound metadata and keeps uncorrelated gallery entries independent', async () => {
    const f = await fixture()
    let onBranch = true
    const verifyBinding = vi.fn(() => onBranch ? { binding, assertCurrent: () => {} } : null)
    await f.service.retain(f.receipt().token, scope(a))
    await f.service.retain(f.receipt(a, { toolCallId: binding.toolCallId, verifyBinding }).token, scope(a))
    const [galleryOnly, paired] = f.service.list(params(a)).images
    await expect(f.service.listBound(boundParams(), writerFence)).resolves.toEqual({ target: a, images: [{ ...paired, binding }] })
    for (const selector of [{ ...binding, toolCallId: 'other' }, { ...binding, resultEntryId: 'sibling' }, { ...binding, assistantEntryId: 'other' }]) {
      await expect(f.service.listBound(boundParams(undefined, selector), writerFence)).resolves.toEqual({ target: a, images: [] })
      await expect(f.service.previewBound(boundParams(paired.id, selector), writerFence)).rejects.toThrow()
    }
    await expect(f.service.previewBound(boundParams(galleryOnly.id), writerFence)).rejects.toThrow()
    await expect(f.service.previewBound(boundParams(paired.id), writerFence)).resolves.toMatchObject({ id: paired.id, thumbnail: { width: 1 } })
    onBranch = false
    await expect(f.service.listBound(boundParams(), writerFence)).resolves.toEqual({ target: a, images: [] })
    await expect(f.service.previewBound(boundParams(paired.id), writerFence)).rejects.toThrow() // cached thumbnail
    await expect(f.service.preview(params(a, paired.id))).resolves.toMatchObject({ id: paired.id })
    expect(f.publish.mock.calls.every(([, event]) => !Object.hasOwn(event.metadata, 'binding'))).toBe(true)
    await f.service.shutdown()
  })
  it('checks a fresh exact branch after asynchronous decoding even when the selection is unchanged', async () => {
    const f = await fixture()
    let onBranch = true
    const verifyBinding = vi.fn(() => onBranch ? { binding, assertCurrent: () => {} } : null)
    await f.service.retain(f.receipt(a, { toolCallId: binding.toolCallId, verifyBinding }).token, scope(a))
    const [{ id }] = f.service.list(params(a)).images
    const decode = codec.decodeNativePreviewPng
    const spy = vi.spyOn(codec, 'decodeNativePreviewPng').mockImplementation(async (...args) => {
      const decoded = await decode(...args)
      onBranch = false
      return decoded
    })
    try {
      await expect(f.service.previewBound(boundParams(id), writerFence)).rejects.toThrow()
      expect(spy).toHaveBeenCalled()
      expect(verifyBinding).toHaveBeenCalledTimes(2)
      expect(f.service.list(params(a)).images).toHaveLength(1)
    } finally { spy.mockRestore(); await f.service.shutdown() }
  })
  it('retains background images without fabricating a selected revision; refresh is explicit', async () => {
    const f = await fixture(), source = f.receipt(b)
    await f.service.retain(source.token, scope(b))
    expect(f.publish).not.toHaveBeenCalled()
    expect(f.service.list(params(a)).images).toEqual([])
    const fresh = { ...b, selectionRevision: 20 }
    f.select(fresh)
    const image = f.service.list(params(fresh)).images[0]
    expect(image).toBeDefined()
    expect(() => f.service.list(params(b))).toThrow('stale selection')
    f.select(a)
    expect(() => f.service.preview(params(a, image.id))).toThrow()
    await f.service.shutdown()
  })
  it('keeps successful retention when event projection fails and never consumes a receipt twice', async () => {
    const f = await fixture(), source = f.receipt()
    f.publish.mockImplementation(() => { throw new Error('UI unavailable') })
    await expect(f.service.retain(source.token, scope(a))).resolves.toBeUndefined()
    expect(f.service.list(params(a)).images).toHaveLength(1)
    expect(() => f.service.retain(source.token, scope(a))).toThrow('source unverified')
    await f.service.shutdown()
  })
  it('rejects malformed keys, duplicate fields, non-UUID IDs, prototypes and huge numeric tokens before source access', async () => {
    const f = await fixture()
    const malformed = [
      JSON.stringify({ target: a, path: 'images/result.png' }),
      `{"target":${JSON.stringify(a)},"target":${JSON.stringify(a)}}`,
      JSON.stringify({ target: { ...a, selectionRevision: 1e40 } }),
      JSON.stringify({ target: a, id: 'attachment-123' }),
      `{"target":${JSON.stringify(a)},"id":"00000000-0000-4000-8000-000000000000","__proto__":{}}`,
      '{"target":{},"__proto__":{"id":"x"}}'
    ]
    for (const value of malformed) expect(() => parseNativeGeneratedImageParams('generated.preview', value)).toThrow()
    expect(f.assertSelected).not.toHaveBeenCalled()
    expect(() => parseNativeGeneratedImageParams('generated.list', { target: a })).toThrow()
    expect(f.captureClaim).not.toHaveBeenCalled()
    const before = f.assertSelected.mock.calls.length
    expect(() => f.service.preview({ target: a, id: 'x', extra: true })).toThrow()
    expect(f.assertSelected).toHaveBeenCalledTimes(before)
    await f.service.shutdown()
  })
  it('keeps independent binding lookups and retained image previews available', async () => {
    const f = await fixture()
    await f.service.retain(f.receipt().token, scope(a))
    await f.service.retain(f.receipt().token, scope(a))
    const [one, two] = f.service.list(params(a)).images
    let release!: () => void
    const held = new Promise<void>(resolve => { release = resolve })
    const read = f.service.listBound(boundParams(), () => held)
    try {
      await expect(f.service.listBound(boundParams(), writerFence)).resolves.toMatchObject({ images: [] })
      const previews = await Promise.all([one, two].map(({ id }) => f.service.preview(params(a, id))))
      expect(previews.map(p => p.id)).toEqual([one.id, two.id])
    } finally { release(); await read; await f.service.shutdown() }
  })
  it('waits the actual outstanding preview on shutdown and rejects late publication after selection retirement', async () => {
    const f = await fixture(), source = f.receipt()
    await f.service.retain(source.token, scope(a))
    const id = f.service.list(params(a)).images[0].id
    const original = codec.decodeNativePreviewPng
    let release!: () => void, started!: () => void
    const gate = new Promise<void>(resolve => { release = resolve })
    const entered = new Promise<void>(resolve => { started = resolve })
    const spy = vi.spyOn(codec, 'decodeNativePreviewPng').mockImplementation(async (...args) => {
      started(); await gate; return original(...args)
    })
    try {
      const preview = f.service.preview(params(a, id))
      const rejected = expect(preview).rejects.toThrow()
      await entered
      expect(() => f.service.preview(params(a, id))).toThrow('preview pending')
      f.select(b)
      let drained = false
      const closing = f.service.shutdown().then(() => { drained = true })
      await Promise.resolve()
      expect(drained).toBe(false)
      release()
      await rejected
      await closing
      expect(drained).toBe(true)
      expect(() => f.service.list(params(b))).toThrow()
    } finally { release(); spy.mockRestore(); await f.service.shutdown() }
  })
})
