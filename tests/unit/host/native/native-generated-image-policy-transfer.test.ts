import { createHash, randomBytes } from 'node:crypto'
import { duplexPair, type Duplex } from 'node:stream'
import { afterEach, expect, it } from 'vitest'
import { attachPolicyOwnerPipe, connectPermissionRuntimeChannel } from '../../../../src/host/policy-pipe'
import { NativeGeneratedImageStore, type NativeGeneratedImageSource } from '../../../../src/host/native/media/generated-images'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'
import { GENERATED_IMAGE_CHUNK_BYTES, type NativeGeneratedImageAppendProof, type NativeGeneratedImageTransfer } from '../../../../src/shared/desktop-protocol/policy-runtime'
import type { ToolPermissionStore } from '../../../../src/main/tool-permissions'

const streams: Duplex[] = []
afterEach(() => { for (const stream of streams.splice(0)) stream.destroy() })
const tick = () => new Promise<void>(resolve => setImmediate(resolve))
async function fixture(
  consumer?: (header: NativeGeneratedImageTransfer) => (bytes: Uint8Array, transferId: number) => Promise<void>,
  bind?: (proof: NativeGeneratedImageAppendProof) => void
) {
  const [ownerStream, clientStream] = duplexPair(); streams.push(ownerStream, clientStream)
  const owner = attachPolicyOwnerPipe(ownerStream, { cwd: '/project', store: {} as ToolPermissionStore,
    assertCurrent() {}, questions: async () => ({ timeoutMinutes: 15 }), generatedImageConsumer: consumer, generatedImageBind: bind })
  const client = connectPermissionRuntimeChannel(clientStream)
  await Promise.all([owner.ready, client.ready])
  return { owner, client: client.channel, ownerStream, clientStream }
}
async function image() {
  const bytes = await encodeNativePreviewPng({ width: 128, height: 128, rgba: randomBytes(128 * 128 * 4) })
  const header: NativeGeneratedImageTransfer = { runtimeId: 'runtime', toolCallId: 'call', cwd: '/project',
    sha256: createHash('sha256').update(bytes).digest('hex'), chunks: Math.ceil(bytes.length / GENERATED_IMAGE_CHUNK_BYTES),
    details: { version: 2, provider: 'openai-codex', requestedModel: 'gpt-image-2', resolvedModel: null,
      path: 'images/output.png', mimeType: 'image/png', byteLength: bytes.length, width: 128, height: 128,
      previewAvailable: false, operation: 'generate', requestedSize: 'auto', requestedQuality: 'auto', referenceCount: 0 } }
  return { bytes, header }
}
it('moves full multi-frame PNG bytes through private FD3 into independent Store retention exactly once', async () => {
  const sources = new WeakMap<object, NativeGeneratedImageSource>(), storeOwner = {}
  const store = new NativeGeneratedImageStore(storeOwner, receipt => { const value = sources.get(receipt); sources.delete(receipt); return value })
  let calls = 0, retainedId = ''
  const f = await fixture(header => async bytes => {
    calls++
    const receipt = {}
    sources.set(receipt, { cwd: header.cwd, bytes, details: header.details, assertCurrent() {} })
    retainedId = store.retain(storeOwner, receipt, () => {}).id
    expect(() => store.retain(storeOwner, receipt, () => {})).toThrow('source unverified')
  })
  const source = await image()
  expect(source.bytes.length).toBeGreaterThan(16 * 1024)
  expect(f.client.generatedImagesEnabled).toBe(true)
  await f.client.publishGeneratedImage!(source.header, source.bytes)
  expect(calls).toBe(1)
  await expect(f.client.publishGeneratedImage!(source.header, source.bytes)).rejects.toThrow()
  expect(calls).toBe(1)
  source.bytes.fill(0)
  expect(store.selectReference(storeOwner, retainedId, () => {}).path).toBe('images/output.png')
  await f.owner.confirmProcessExit(); await store.shutdown()
})
it('binds only the exact acknowledged transfer on its own pipe and consumes it before dispatch', async () => {
  const captured = new Map<string, number>(), dispatched: NativeGeneratedImageAppendProof[] = []
  const f = await fixture(header => async (_bytes, id) => {
    captured.set(header.toolCallId, id)
    if (header.toolCallId === 'failed') throw new Error('Store rejected bytes')
  }, proof => {
    dispatched.push(proof)
    if (proof.toolCallId === 'other') throw new Error('Bridge rejected append')
  })
  const foreign = await fixture(() => async () => {}, proof => { dispatched.push(proof) })
  const { header, bytes } = await image()
  const proof = { transferId: 1, runtimeId: header.runtimeId, toolCallId: header.toolCallId,
    sessionPath: '/project/session.jsonl', sessionId: 'session', assistantEntryId: 'assistant', toolResultEntryId: 'result' }
  await expect(f.client.bindGeneratedImage!(proof)).rejects.toThrow('denied')
  proof.transferId = await f.client.publishGeneratedImage!(header, bytes)
  expect(proof.transferId).toBe(captured.get(header.toolCallId))
  const other = { ...proof, toolCallId: 'other', transferId: await f.client.publishGeneratedImage!({ ...header, toolCallId: 'other' }, bytes) }
  await expect(f.client.publishGeneratedImage!({ ...header, toolCallId: 'failed' }, bytes)).rejects.toThrow('denied')
  await expect(f.client.bindGeneratedImage!({ ...proof, toolCallId: 'failed', transferId: captured.get('failed')! })).rejects.toThrow('denied')
  await expect(foreign.client.bindGeneratedImage!(proof)).rejects.toThrow('denied')
  await expect(f.client.bindGeneratedImage!({ ...proof, transferId: other.transferId })).rejects.toThrow('denied')
  await expect(f.client.bindGeneratedImage!({ ...proof, toolResultEntryId: proof.assistantEntryId })).rejects.toThrow('Invalid generated image append proof')
  await f.client.bindGeneratedImage!(proof)
  await expect(f.client.bindGeneratedImage!(proof)).rejects.toThrow('denied')
  await expect(f.client.bindGeneratedImage!(other)).rejects.toThrow('denied')
  await expect(f.client.bindGeneratedImage!(other)).rejects.toThrow('denied')
  expect(dispatched).toEqual([proof, other])
  await f.owner.confirmProcessExit(); await foreign.owner.confirmProcessExit()
})
it('keeps default owner opted out and rejects altered SHA before source consumption', async () => {
  const ordinary = await fixture()
  const source = await image()
  expect(ordinary.client.generatedImagesEnabled).toBe(false)
  await expect(ordinary.client.publishGeneratedImage!(source.header, source.bytes)).rejects.toThrow('unavailable')
  await ordinary.owner.confirmProcessExit()
  let calls = 0
  const native = await fixture(() => async () => { calls++ })
  await expect(native.client.publishGeneratedImage!({ ...source.header, sha256: '0'.repeat(64) }, source.bytes)).rejects.toThrow()
  expect(calls).toBe(0)
  await native.owner.confirmProcessExit()
})
it('rejects publication delivery on EOF while retaining the admitted save and avoiding replay', async () => {
  let entered!: () => void, finish!: () => void
  const admitted = new Promise<void>(resolve => { entered = resolve })
  const gate = new Promise<void>(resolve => { finish = resolve })
  let calls = 0, saved = false
  const f = await fixture(() => async () => { calls++; entered(); await gate; saved = true })
  const source = await image()
  const publication = f.client.publishGeneratedImage!(source.header, source.bytes)
  const rejected = expect(publication).rejects.toThrow('disconnected')
  await admitted
  f.clientStream.destroy(); await tick()
  await rejected
  expect(saved).toBe(false)
  finish(); await tick(); await tick()
  expect(saved).toBe(true)
  expect(calls).toBe(1)
  await f.owner.confirmProcessExit()
})
