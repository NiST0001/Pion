import { Buffer } from 'node:buffer'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import type { ExtensionToolContext } from '@earendil-works/pi-coding-agent'
import { describe, expect, it, vi } from 'vitest'
import { NativeGeneratedImageStore, type NativeGeneratedImageSource } from '../../../../src/host/native/media/generated-images'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'
import { claimBuiltinGeneratedImage, createImageGenerationTool } from '../../../../src/main/agent/image-generation'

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
    expect(claimBuiltinGeneratedImage({ toolName: 'oneiron_generate_image', path: 'images/output.png' })).toBeUndefined()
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
  it('retains builtin transport output before preview mutation without changing committed success', async () => {
    const cwd = await mkdtemp(join(tmpdir(), 'pion-native-generated-'))
    const owner = {}, bytes = await encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.from([12, 34, 56, 255]) })
    const store = new NativeGeneratedImageStore(owner, receipt => {
      const source = claimBuiltinGeneratedImage(receipt)
      return source && { ...source, assertCurrent: guard }
    })
    const token = ['test-header', Buffer.from(JSON.stringify({ 'https://api.openai.com/auth': { chatgpt_account_id: 'test-account' } })).toString('base64url'), 'test-signature'].join('.')
    let retainedId = '', receipt: object | undefined
    const publish = vi.fn((value: object) => {
      receipt = value
      retainedId = store.retain(owner, value, guard).id
      throw new Error('UI projection unavailable')
    })
    const tool = createImageGenerationTool({ cwd,
      getAuth: async () => ({ source: 'OAuth', auth: { apiKey: token } }),
      fetch: vi.fn<typeof globalThis.fetch>().mockResolvedValue(new Response(JSON.stringify({ data: [{ b64_json: Buffer.from(bytes).toString('base64') }] }), {
        headers: { 'content-type': 'application/json' }
      })),
      resize: async original => { original.fill(0); throw new Error('Preview unavailable') },
      onGeneratedImage: publish
    })
    try {
      const result = await tool.execute('image-call', { prompt: 'Synthetic image', path: 'output.png' }, undefined, undefined, { cwd } as ExtensionToolContext)
      expect(publish).toHaveBeenCalledTimes(1)
      expect(claimBuiltinGeneratedImage(receipt!)).toBeUndefined()
      expect(result.details?.imageGeneration).toMatchObject({ byteLength: bytes.byteLength, width: 1, height: 1, previewAvailable: false })
      expect(await readFile(join(cwd, 'output.png'))).toEqual(Buffer.from(bytes))
      expect((await store.preview(owner, retainedId, guard)).thumbnail.width).toBe(1)
      expect(store.selectReference(owner, retainedId, guard).path).toBe('output.png')
      expect(JSON.stringify(result)).not.toContain(Buffer.from(bytes).toString('base64'))
    } finally {
      await store.shutdown()
      await rm(cwd, { recursive: true, force: true })
    }
  })
  it('copies native slots without evaluating caller byte-view getters', async () => {
    const f = await fixture()
    const unexpected = () => { throw new Error('Caller getter evaluated') }
    Object.defineProperties(f.bytes, {
      buffer: { get: unexpected }, byteOffset: { get: unexpected }, byteLength: { get: unexpected },
      [Symbol.iterator]: { get: unexpected }, slice: { get: unexpected }
    })
    const metadata = f.store.retain(f.owner, f.receipt, guard)
    Uint8Array.prototype.fill.call(f.bytes, 0)
    expect((await f.store.preview(f.owner, metadata.id, guard)).thumbnail.width).toBe(1)
    await f.store.shutdown()
  })
  it('fully validates cross-boundary PNG bytes even with a real private source receipt', async () => {
    const f = await fixture()
    f.bytes[29] ^= 1 // Corrupt IHDR CRC without changing dimensions or byte budget.
    expect(() => f.store.retain(f.owner, f.receipt, guard)).toThrow()
    expect(() => f.store.retain(f.owner, f.receipt, guard)).toThrow('source unverified')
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
