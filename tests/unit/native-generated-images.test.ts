import { Buffer } from 'node:buffer'
import { describe, expect, it } from 'vitest'
import { NativeGeneratedImageStore, type NativeGeneratedImageSource } from '../../src/host/native-generated-images'
import { encodeNativePreviewPng } from '../../src/host/native-attachment-preview-codec'
import { claimBuiltinGeneratedImage } from '../../src/main/agent/image-generation'

const guard = () => {}
async function fixture() {
  const bytes = await encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.from([12, 34, 56, 255]) })
  const owner = {}, receipt = {}, sources = new WeakMap<object, NativeGeneratedImageSource>()
  let current = true
  sources.set(receipt, { cwd: '/project', bytes, assertCurrent: () => { if (!current) throw new Error('retired') }, details: {
    version: 2, provider: 'openai-codex', requestedModel: 'gpt-image-2', resolvedModel: null,
    path: 'images/output.png', mimeType: 'image/png', byteLength: bytes.byteLength,
    width: 1, height: 1, previewAvailable: false, operation: 'generate', requestedSize: 'auto',
    requestedQuality: 'auto', referenceCount: 0
  } })
  const store = new NativeGeneratedImageStore(owner, token => {
    const value = sources.get(token); sources.delete(token); return value
  })
  return { store, owner, receipt, bytes, retireSource: () => { current = false } }
}

describe('native generated image private retention', () => {
  it('rejects arbitrary tool/text/path objects as builtin source receipts', () => {
    expect(claimBuiltinGeneratedImage({ toolName: 'pion_generate_image', path: 'images/output.png' })).toBeUndefined()
    expect(claimBuiltinGeneratedImage({ toolName: 'pion_computer_use_observe' })).toBeUndefined()
  })
  it('consumes once, projects opaque metadata and caches only independent derived PNG', async () => {
    const f = await fixture()
    const metadata = f.store.retain(f.owner, f.receipt, guard)
    expect(metadata).not.toHaveProperty('path')
    expect(metadata).not.toHaveProperty('data')
    expect(() => f.store.retain(f.owner, f.receipt, guard)).toThrow('source unverified')
    f.bytes.fill(0) // Retention owns its own complete snapshot.
    const preview = await f.store.preview(f.owner, metadata.id, guard)
    expect(Buffer.from(preview.thumbnail.data, 'base64').subarray(0, 8)).toEqual(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))
    preview.thumbnail.data = 'mutated'
    expect((await f.store.preview(f.owner, metadata.id, guard)).thumbnail.data).not.toBe('mutated')
    expect(f.store.selectReference(f.owner, metadata.id, guard)).toEqual({ id: metadata.id, path: 'images/output.png', mimeType: 'image/png' })
    await f.store.shutdown()
  })
  it('rejects foreign owners, retired sources and retired stores without exposing originals', async () => {
    const f = await fixture()
    expect(() => f.store.retain({}, f.receipt, guard)).toThrow('owner retired')
    const metadata = f.store.retain(f.owner, f.receipt, guard)
    f.retireSource()
    expect(() => f.store.selectReference(f.owner, metadata.id, guard)).toThrow('retired')
    expect(() => f.store.preview(f.owner, metadata.id, guard)).toThrow('retired')
    await f.store.shutdown()
    expect(() => f.store.selectReference(f.owner, metadata.id, guard)).toThrow('owner retired')
  })
})
