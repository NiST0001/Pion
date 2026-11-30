import { join, resolve } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { NativeAttachmentStore } from '../../../../src/host/native/media/attachments'
import { NATIVE_ATTACHMENT_IMAGE_TYPES, NATIVE_ATTACHMENT_LIMITS, parseNativeAttachmentParams } from '../../../../src/shared/desktop-protocol/native-attachments'
import type { ImageInputFileStat, ImageInputFileSystem } from '../../../../src/main/agent/image-inputs'
import { makeStaticPng } from '../../../fixtures/static-png'

vi.mock('node:fs', async importOriginal => {
  const actual = await importOriginal<typeof import('node:fs')>()
  return { ...actual, constants: { ...actual.constants, O_NOFOLLOW: 0x20000, O_NONBLOCK: 0x800 } }
})
const cwd = resolve('/pion-attachment-project')
const target = { cwd, sessionPath: null, sessionId: null, selectionRevision: 1 }
const path = join(cwd, 'image.png')
const raw = (value: unknown): string => JSON.stringify(value)
const guard = (): void => undefined
const png = makeStaticPng()
function filesystem(options: { close?: () => Promise<void>; symlink?: boolean; bytes?: Buffer; path?: string } = {}) {
  const content = options.bytes ?? png
  const stat = (file: boolean): ImageInputFileStat => ({
    dev: 1n, ino: file ? 2n : 3n, size: file ? BigInt(content.length) : 0n, mtimeNs: 1n, ctimeNs: 1n,
    isDirectory: () => !file, isFile: () => file, isSymbolicLink: () => file && Boolean(options.symlink)
  })
  const close = vi.fn(options.close ?? (async () => undefined))
  const files: ImageInputFileSystem = {
    lstat: vi.fn(async name => stat(name === (options.path ?? path))), realpath: vi.fn(async name => name),
    open: vi.fn(async () => ({
      stat: async () => stat(true), close,
      read: async (bytes: Uint8Array, offset: number, length: number, position: number) => {
        const part = content.subarray(position, position + length)
        bytes.set(part, offset)
        return { bytesRead: part.length }
      }
    }))
  }
  return { files, close }
}
function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(done => { resolve = done })
  return { promise, resolve }
}

describe('Node-private native attachment receipts', () => {
  it.each(Object.entries(NATIVE_ATTACHMENT_IMAGE_TYPES))('preserves %s originals through selection, snapshot, restore and queue import', async (extension, mimeType) => {
    // Byte transport fixture, deliberately independent of preview decoders.
    const original = Buffer.from(extension === 'svg'
      ? '<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///private.png"/></svg>'
      : `opaque ${extension} original with metadata\0`)
    const selectedPath = join(cwd, `original.${extension.toUpperCase()}`)
    const owner = {}
    const store = new NativeAttachmentStore(owner, filesystem({ path: selectedPath, bytes: original }).files)
    const prepared = await store.prepare(owner, raw({ target, path: selectedPath }), guard)
    expect(prepared.attachment).toMatchObject({ mimeType, width: 0, height: 0 })
    const snapshots = store.snapshot(owner, [prepared.attachment.id], target, guard)
    expect(snapshots[0].bytes).toEqual(Uint8Array.from(original))
    const restored = store.restore(owner, target, snapshots, guard)
    const image = { type: 'image' as const, mimeType, data: original.toString('base64') }
    expect(store.resolve(owner, restored.map(r => r.id), [target], guard)).toEqual([image])
    const imported = store.importImages(owner, target, 'format-queue', [image], guard)
    expect(store.resolve(owner, imported.map(r => r.id), [target], guard)).toEqual([image])
    await store.shutdown()
  })
  it('strictly parses raw schemas and rejects duplicate keys, extra fields, malformed IDs and NUL paths', () => {
    expect(() => parseNativeAttachmentParams('attachments.prepare', `{"target":${raw(target)},"path":"a.png","path":"b.png"}`)).toThrow()
    expect(() => parseNativeAttachmentParams('attachments.prepare', raw({ target, path, bytes: 'private' }))).toThrow()
    expect(() => parseNativeAttachmentParams('attachments.prepare', raw({ target, path: `${path}\0` }))).toThrow()
    expect(() => parseNativeAttachmentParams('attachments.release', raw({ target, ids: ['../unsafe'] }))).toThrow()
    expect(() => parseNativeAttachmentParams('attachments.prepare', { target, path })).toThrow()
  })
  it('retains exact private bytes, returns metadata only, and resolves in selected ID order for an explicit owner/scope', async () => {
    const owner = {}
    const { files, close } = filesystem()
    const store = new NativeAttachmentStore(owner, files)
    const a = await store.prepare(owner, raw({ target, path }), guard)
    const b = await store.prepare(owner, raw({ target, path }), guard)
    expect(a.attachment).toMatchObject({ name: 'image.png', byteLength: png.length, mimeType: 'image/png' })
    expect(a.attachment.id).not.toBe(b.attachment.id)
    expect(a.attachment).not.toHaveProperty('data')
    expect(a.attachment).not.toHaveProperty('bytes')
    expect(close).toHaveBeenCalledTimes(2)
    const revised = { ...target, selectionRevision: 50 }
    expect(store.resolve(owner, [b.attachment.id, a.attachment.id], [revised], guard)).toEqual([
      { type: 'image', mimeType: 'image/png', data: png.toString('base64') },
      { type: 'image', mimeType: 'image/png', data: png.toString('base64') }
    ])
    expect(() => store.resolve({}, [a.attachment.id], [target], guard)).toThrow()
    const actual = { ...target, sessionPath: join(cwd, 'session.jsonl'), sessionId: 'actual' }
    expect(() => store.resolve(owner, [a.attachment.id], [actual], guard)).toThrow()
    expect(store.resolve(owner, [a.attachment.id], [target, actual], guard)).toHaveLength(1)
    expect(() => store.release(owner, raw({ target: actual, ids: [a.attachment.id] }), guard)).toThrow()
    store.release(owner, raw({ target: revised, ids: [a.attachment.id] }), guard)
    expect(() => store.resolve(owner, [a.attachment.id], [target], guard)).toThrow()
    await store.shutdown()
  })
  it('keeps original PNG text metadata private and byte-exact for the SDK image input', async () => {
    const text = Buffer.from('Comment\0PRIVATE_FULL_METADATA')
    const chunk = Buffer.alloc(text.length + 12)
    chunk.writeUInt32BE(text.length)
    chunk.write('tEXt', 4)
    text.copy(chunk, 8)
    let crc = 0xffffffff
    for (const byte of chunk.subarray(4, chunk.length - 4)) {
      crc ^= byte
      for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0)
    }
    chunk.writeUInt32BE((crc ^ 0xffffffff) >>> 0, chunk.length - 4)
    const original = Buffer.concat([png.subarray(0, 33), chunk, png.subarray(33)])
    const owner = {}
    const store = new NativeAttachmentStore(owner, filesystem({ bytes: original }).files)
    const prepared = await store.prepare(owner, raw({ target, path }), guard)
    expect(JSON.stringify(prepared)).not.toContain('PRIVATE_FULL_METADATA')
    expect(Buffer.from(store.resolve(owner, [prepared.attachment.id], [target], guard)[0].data, 'base64')).toEqual(original)
    await store.shutdown()
  })
  it('rejects changed full file stamps after reading and still closes the opened FD', async () => {
    const owner = {}
    const { files, close } = filesystem()
    const lstat = files.lstat
    let fileStats = 0
    files.lstat = async name => {
      const stat = await lstat(name)
      if (name === path && ++fileStats > 1) return { ...stat, ctimeNs: 2n }
      return stat
    }
    const store = new NativeAttachmentStore(owner, files)
    await expect(store.prepare(owner, raw({ target, path }), guard)).rejects.toThrow()
    expect(close).toHaveBeenCalledOnce()
    await store.shutdown()
  })
  it('waits for actual FD close, retires late publication, and rejects new operations', async () => {
    const gate = deferred()
    const entered = deferred()
    const owner = {}
    const { files } = filesystem({ close: async () => { entered.resolve(); await gate.promise } })
    const store = new NativeAttachmentStore(owner, files)
    const preparing = store.prepare(owner, raw({ target, path }), guard)
    const failed = expect(preparing).rejects.toThrow()
    await entered.promise
    expect(() => store.prepare(owner, raw({ target, path }), guard)).toThrow()
    let stopped = false
    const stopping = store.shutdown().then(() => { stopped = true })
    await Promise.resolve()
    expect(stopped).toBe(false)
    gate.resolve()
    await failed
    await stopping
    expect(() => store.resolve(owner, [], [target], guard)).toThrow()
  })
  it('quarantines uncertain FD closure and refuses a clean shutdown receipt', async () => {
    const owner = {}
    const { files, close } = filesystem({ close: async () => { throw new Error('private path') } })
    const store = new NativeAttachmentStore(owner, files)
    await expect(store.prepare(owner, raw({ target, path }), guard)).rejects.toThrow('closure unconfirmed')
    expect(() => store.prepare(owner, raw({ target, path }), guard)).toThrow()
    await expect(store.shutdown()).rejects.toThrow('closure unconfirmed')
    const original = await vi.mocked(files.open).mock.results[0].value
    const held = (store as unknown as { unknownClosures: Map<unknown, Promise<void>> }).unknownClosures
    expect(held.has(original)).toBe(true)
    expect(held.size).toBe(1)
    expect(close).toHaveBeenCalledOnce()
  })
  it.each(['selected.png', 'linked-parent/selected.png'])('reads a resolved source for %s and retains its logical name and original bytes', async selected => {
    const owner = {}, source = join(cwd, 'actual-original.png'), selectedPath = join(cwd, selected)
    const { files, close } = filesystem({ path: source })
    files.realpath = vi.fn(async name => name === selectedPath ? source : name)
    const store = new NativeAttachmentStore(owner, files)
    const { attachment } = await store.prepare(owner, raw({ target, path: selectedPath }), guard)
    expect(attachment.name).toBe('selected.png')
    expect(attachment.mimeType).toBe('image/png')
    expect(vi.mocked(files.open).mock.calls[0][0]).toBe(source)
    expect(store.resolve(owner, [attachment.id], [target], guard)[0].data).toBe(png.toString('base64'))
    expect(close).toHaveBeenCalledOnce()
    await store.shutdown()
  })
  it('rejects retargeted selected symlinks after reading and closes the source FD', async () => {
    const owner = {}, source = join(cwd, 'actual.png'), { files, close } = filesystem({ path: source })
    let resolutions = 0
    files.realpath = vi.fn(async () => ++resolutions > 2 ? join(cwd, 'other.png') : source)
    const store = new NativeAttachmentStore(owner, files)
    await expect(store.prepare(owner, raw({ target, path }), guard)).rejects.toThrow()
    expect(close).toHaveBeenCalledOnce()
    await store.shutdown()
  })
  it('rejects stale guard results after real I/O', async () => {
    const owner = {}
    let current = true
    const other = filesystem({ close: async () => { current = false } })
    const second = new NativeAttachmentStore(owner, other.files)
    await expect(second.prepare(owner, raw({ target, path }), () => { if (!current) throw new Error('stale') })).rejects.toThrow()
    expect(other.close).toHaveBeenCalledOnce()
    await second.shutdown()
  })
  it('empty text-only imports leave every image edit-group slot available', async () => {
    const owner = {}
    const { files } = filesystem()
    const store = new NativeAttachmentStore(owner, files)
    for (let i = 0; i < 12; i++) expect(store.importImages(owner, target, `text-${i}`, [], guard)).toEqual([])
    for (let i = 0; i < NATIVE_ATTACHMENT_LIMITS.editGroups; i++) {
      const scope = { ...target, sessionPath: join(cwd, `session-${i}.jsonl`), sessionId: `session-${i}` }
      expect(store.importImages(owner, scope, `image-${i}`, [{ type: 'image', mimeType: 'image/png', data: png.toString('base64') }], guard)).toHaveLength(1)
    }
    expect(files.open).not.toHaveBeenCalled()
    await store.shutdown()
  })
  it('rebinds captured originals only from the prepared local scope to its actual allocation', async () => {
    const owner = {}
    const store = new NativeAttachmentStore(owner, filesystem().files)
    const prepared = await store.prepare(owner, raw({ target, path }), guard)
    const actual = { ...target, sessionPath: join(cwd, 'actual.jsonl'), sessionId: 'actual' }
    store.rebind(owner, target, actual, guard)
    expect(() => store.resolve(owner, [prepared.attachment.id], [target], guard)).toThrow()
    expect(store.resolve(owner, [prepared.attachment.id], [actual], guard)[0].data).toBe(png.toString('base64'))
    expect(() => store.rebind(owner, actual, { ...actual, sessionId: 'other' }, guard)).toThrow()
    await store.shutdown()
  })
  it('imports queue-edit images idempotently by original runId without file I/O and enforces budgets before decode', async () => {
    const owner = {}
    const { files } = filesystem()
    const store = new NativeAttachmentStore(owner, files)
    const images = [{ type: 'image' as const, mimeType: 'image/png', data: png.toString('base64') }]
    const receipts = store.importImages(owner, target, 'run-1', images, guard)
    expect(store.importImages(owner, { ...target, selectionRevision: 2 }, 'run-1', images, guard)).toEqual(receipts)
    expect(files.open).not.toHaveBeenCalled()
    expect(store.resolve(owner, receipts.map(r => r.id), [target], guard)).toEqual(images)
    expect(() => store.importImages(owner, target, 'run-2', Array(33).fill(images[0]), guard)).toThrow()
    expect(() => store.importImages(owner, target, 'run-2', images, guard, NATIVE_ATTACHMENT_LIMITS.encodedCharacters)).toThrow()
    expect(() => store.resolve(owner, receipts.map(r => r.id), [target], guard, NATIVE_ATTACHMENT_LIMITS.encodedCharacters)).toThrow()
    expect(store.importImages(owner, target, 'run-1', images, guard)).toEqual(receipts)
    await store.shutdown()
  })
})
