import { Buffer } from 'node:buffer'
import { deflateSync } from 'node:zlib'
import { describe, expect, it, vi } from 'vitest'
import { NativeAttachmentPreviewService } from '../../../../src/host/native/media/attachment-preview'
import { decodeNativePreviewPng, encodeNativePreviewPng, scaleNativePreview } from '../../../../src/host/native/media/attachment-preview-codec'
import { parseNativeAttachmentPreviewParams } from '../../../../src/shared/desktop-protocol/native-attachment-preview'

const id = 'attachment-00000000-0000-4000-8000-000000000001'
const target = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }
const params = { target, id }
const raw = JSON.stringify(params)
const guard = () => {}
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
function chunk(kind: string, bytes: Buffer): Buffer {
  const result = Buffer.alloc(bytes.length + 12)
  result.writeUInt32BE(bytes.length, 0); result.write(kind, 4, 4, 'ascii'); bytes.copy(result, 8)
  let crc = 0xffffffff
  for (const byte of result.subarray(4, -4)) {
    crc ^= byte
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0)
  }
  result.writeUInt32BE((crc ^ 0xffffffff) >>> 0, result.length - 4)
  return result
}
function png(options: { width?: number; height?: number; depth?: number; color?: number; interlace?: number; scanlines?: number[]; metadata?: boolean; palette?: number[]; alpha?: number[] } = {}): Buffer {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(options.width ?? 1, 0); header.writeUInt32BE(options.height ?? 1, 4)
  header[8] = options.depth ?? 8; header[9] = options.color ?? 6; header[12] = options.interlace ?? 0
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', header),
    ...(options.palette ? [chunk('PLTE', Buffer.from(options.palette))] : []),
    ...(options.alpha ? [chunk('tRNS', Buffer.from(options.alpha))] : []),
    ...(options.metadata ? [chunk('tEXt', Buffer.from('secret\0private metadata'))] : []),
    chunk('IDAT', deflateSync(Buffer.from(options.scanlines ?? [0, 12, 34, 56, 255]))), chunk('IEND', Buffer.alloc(0))
  ])
}
const image = (bytes = png()) => ({ name: 'sample.png', mimeType: 'image/png' as const, bytes })

describe('native attachment preview schema', () => {
  it('accepts exact raw target/opaque ID only', () => {
    expect(parseNativeAttachmentPreviewParams(raw)).toEqual({ target, id })
    expect(parseNativeAttachmentPreviewParams(JSON.stringify({ target, id, path: '/secret' }))).toEqual({ target, id })
    for (const bad of [
      { target, id }, raw.replace('"id":', '"id":"bad","id":'),
      JSON.stringify({ target, id: 'file:///secret' }),
      JSON.stringify({ target: { ...target, selectionRevision: 0 }, id }),
      JSON.stringify({ target, id: [id, id] }), ' '.repeat(32769),
      raw.replace('"selectionRevision":1', '"selectionRevision":1.0')
    ]) expect(() => parseNativeAttachmentPreviewParams(bad)).toThrow()
  })
})

describe('native attachment preview CPU codec', () => {
  it('fully decodes packed palette transparency, 16-bit samples, and Adam7', async () => {
    expect((await decodeNativePreviewPng(png({ color: 3, depth: 1, palette: [10, 20, 30], alpha: [7], scanlines: [0, 0] }))).rgba).toEqual(Uint8Array.from([10, 20, 30, 7]))
    expect((await decodeNativePreviewPng(png({ color: 0, depth: 16, scanlines: [0, 255, 255] }))).rgba).toEqual(Uint8Array.from([255, 255, 255, 255]))
    expect((await decodeNativePreviewPng(png({ interlace: 1 }))).rgba).toEqual(Uint8Array.from([12, 34, 56, 255]))
  })
  it('reconstructs filtered rows without a second CRC proof and rejects malformed scanlines', async () => {
    const decoded = await decodeNativePreviewPng(png({ width: 2, height: 2, scanlines: [1, 1, 2, 3, 255, 3, 3, 3, 0, 2, 1, 1, 1, 0, 1, 1, 1, 0] }))
    expect([...decoded.rgba]).toEqual([1, 2, 3, 255, 4, 5, 6, 255, 2, 3, 4, 255, 5, 6, 7, 255])
    const corrupt = png(); corrupt[corrupt.length - 1] ^= 1
    expect((await decodeNativePreviewPng(corrupt)).width).toBe(1)
    for (const bytes of [png({ scanlines: [5, 1, 2, 3, 4] }), png({ width: 4097 }), png({ width: 4096, height: 4096 }), png({ scanlines: [0, 1] })]) {
      await expect(decodeNativePreviewPng(bytes)).rejects.toThrow()
    }
  })
  it('scales to bounded independent pixels and encodes static metadata-free PNG', async () => {
    const source = { width: 1024, height: 2, rgba: new Uint8Array(1024 * 2 * 4).fill(255) }
    const scaled = scaleNativePreview(source)
    expect(scaleNativePreview(scaled)).toBe(scaled)
    expect([scaled.width, scaled.height]).toEqual([512, 1])
    expect(scaled.rgba.buffer).not.toBe(source.rgba.buffer)
    const encoded = await encodeNativePreviewPng(scaled)
    expect((await decodeNativePreviewPng(encoded)).rgba).toEqual(scaled.rgba)
    expect((await decodeNativePreviewPng(png({ metadata: true }))).width).toBe(1)
  })
})

describe('NativeAttachmentPreviewService', () => {
  it('resolves only private owned snapshots and returns independently encoded pixels without metadata', async () => {
    const owner = {}, original = png({ metadata: true })
    const resolve = vi.fn(() => image(original)), encoder = vi.fn(encodeNativePreviewPng)
    const service = new NativeAttachmentPreviewService(owner, resolve, encoder)
    const response = await service.preview(owner, params, guard)
    expect(resolve).toHaveBeenCalledWith(target, id, expect.any(Function))
    expect(encoder).toHaveBeenCalledTimes(1)
    expect(response).toMatchObject({ target, id, thumbnail: { mimeType: 'image/png', width: 1, height: 1 } })
    expect(Buffer.from(response.thumbnail.data, 'base64').includes(Buffer.from('secret'))).toBe(false)
    expect(response.thumbnail.data).not.toBe(original.toString('base64'))
    expect(Buffer.from(response.thumbnail.data, 'base64').length).toBeLessThanOrEqual(96 * 1024)
    await service.shutdown()
  })
  it('rejects foreign owners, unavailable codecs and invalid bytes without retry', async () => {
    const owner = {}, resolver = vi.fn(() => image())
    expect(() => new NativeAttachmentPreviewService(owner, resolver).preview({}, params, guard)).toThrow()
    expect(resolver).not.toHaveBeenCalled()
    const jpeg = new NativeAttachmentPreviewService(owner, () => ({ name: 'sample.jpg', mimeType: 'image/jpeg', bytes: Buffer.from('/9j/2Q==', 'base64') }))
    await expect(jpeg.preview(owner, params, guard)).rejects.toThrow('unsupported: image helper')
    const bad = new NativeAttachmentPreviewService(owner, () => image(Buffer.alloc(0)))
    await expect(bad.preview(owner, params, guard)).rejects.toThrow('source bytes')
    for (const output of [new Uint8Array(96 * 1024 + 1), png({ width: 2, scanlines: [0, 1, 2, 3, 255, 4, 5, 6, 255] })]) {
      const encoder = vi.fn(async () => output)
      await expect(new NativeAttachmentPreviewService(owner, resolver, encoder).preview(owner, params, guard)).rejects.toThrow()
      expect(encoder).toHaveBeenCalledTimes(1)
    }
  })
  it.each(['image/jpeg', 'image/avif', 'image/heic'] as const)('routes %s through the private encoder and validates its derived PNG', async mimeType => {
    const owner = {}, bytes = Buffer.from([255, 216, 255, 217])
    const raster = () => ({ name: 'original', mimeType, bytes })
    const encoder = { encode: vi.fn(async () => png()), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
    const service = new NativeAttachmentPreviewService(owner, raster, undefined, encoder)
    expect((await service.preview(owner, params, guard)).thumbnail).toMatchObject({ mimeType: 'image/png', width: 1, height: 1 })
    expect(encoder.encode).toHaveBeenCalledWith(owner, bytes, expect.any(Function))
    expect(encoder.encode.mock.calls[0]).toContain(bytes)
    await service.shutdown()
    expect(encoder.retire).toHaveBeenCalled()
    expect(encoder.shutdown).toHaveBeenCalledTimes(1)
    for (const derived of [new Uint8Array(96 * 1024 + 1)]) {
      const bad = { ...encoder, encode: vi.fn(async () => derived) }
      await expect(new NativeAttachmentPreviewService(owner, raster, undefined, bad).preview(owner, params, guard)).rejects.toThrow()
      expect(bad.encode).toHaveBeenCalledTimes(1)
    }
  })
  it('accepts valid derived PNGs above the old 96 KiB and 512-side rejection thresholds', async () => {
    const owner = {}
    const pixels = png({ width: 513, scanlines: Array(513 * 4 + 1).fill(0) })
    const output = Buffer.concat([pixels.subarray(0, -12), chunk('tEXt', Buffer.alloc(100 * 1024)), pixels.subarray(-12)])
    const service = new NativeAttachmentPreviewService(owner, () => image(), undefined,
      { encode: async () => output, retire() {}, shutdown: async () => {} })
    expect((await service.preview(owner, params, guard)).thumbnail.width).toBe(513)
    await service.shutdown()
  })
  it('allows a different attachment while one resolver still owns its request', async () => {
    const owner = {}, pending = deferred<ReturnType<typeof image>>()
    const service = new NativeAttachmentPreviewService(owner, (_target, key) => key === id ? pending.promise : image())
    const first = service.preview(owner, params, guard)
    const other = id.slice(0, -1) + '2'
    await expect(service.preview(owner, { target, id: other }, guard)).resolves.toMatchObject({ id: other })
    pending.resolve(image())
    await expect(first).resolves.toMatchObject({ id })
    await service.shutdown()
  })
  it('holds the real encoder slot through retirement and shutdown, rejects late publication', async () => {
    const owner = {}, started = deferred<void>(), finish = deferred<Uint8Array>()
    const service = new NativeAttachmentPreviewService(owner, () => image(), async () => { started.resolve(); return finish.promise })
    const operation = service.preview(owner, params, guard)
    const rejected = expect(operation).rejects.toThrow('owner retired')
    await started.promise
    expect(() => service.preview(owner, params, guard)).toThrow('pending')
    let closed = false
    const shutdown = service.shutdown().then(() => { closed = true })
    await Promise.resolve()
    expect(closed).toBe(false)
    expect(() => service.preview(owner, params, guard)).toThrow('retired')
    finish.resolve(png())
    await rejected; await shutdown
    expect(closed).toBe(true)
  })
  it('rechecks the selection guard after actual codec completion, including A-B-A retirement', async () => {
    const owner = {}, started = deferred<void>(), finish = deferred<Uint8Array>()
    let valid = true
    const service = new NativeAttachmentPreviewService(owner, () => image(), async () => { started.resolve(); return finish.promise })
    const operation = service.preview(owner, params, () => { if (!valid) throw new Error('stale selection') })
    const rejected = expect(operation).rejects.toThrow('stale selection')
    await started.promise
    valid = false
    finish.resolve(png())
    await rejected
    await service.shutdown()
  })
  it('retains a hung resolver until real completion and never starts a late codec', async () => {
    const owner = {}, started = deferred<void>(), finish = deferred<ReturnType<typeof image>>()
    const encoder = vi.fn(encodeNativePreviewPng)
    const service = new NativeAttachmentPreviewService(owner, async () => { started.resolve(); return finish.promise }, encoder)
    const operation = service.preview(owner, params, guard)
    const rejected = expect(operation).rejects.toThrow('retired')
    await started.promise
    let closed = false
    const shutdown = service.shutdown().then(() => { closed = true })
    await Promise.resolve(); expect(closed).toBe(false)
    finish.resolve(image())
    await rejected; await shutdown
    expect(encoder).not.toHaveBeenCalled()
  })
})
