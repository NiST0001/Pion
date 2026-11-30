import { Buffer, constants as bufferConstants } from 'node:buffer'
import { deflate, inflate } from 'node:zlib'
import { assertGeneratedPngData } from '../../../main/agent/png-validation'
import { inspectRasterImage } from '../../../shared/tool-images'
import { NATIVE_ATTACHMENT_PREVIEW_LIMITS as L } from '../../../shared/desktop-protocol/native-attachment-preview'

export interface NativePreviewRaster { width: number; height: number; rgba: Uint8Array }
export type NativeAttachmentPreviewEncoder = (raster: NativePreviewRaster) => Promise<Uint8Array>
const PASSES = [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]]
const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])
const invalid = (): never => { throw new Error('Invalid native attachment preview PNG') }
function paeth(a: number, b: number, c: number): number {
  const p = a + b - c, da = Math.abs(p - a), db = Math.abs(p - b), dc = Math.abs(p - c)
  return da <= db && da <= dc ? a : db <= dc ? b : c
}
/** Full sample reconstruction, including packed/16-bit samples and Adam7.
 * Reuses the original bounded CRC/metadata/zlib validator; only pixels survive.
 * This renderer uses PNG sample values, with no ICC/profile transformations. */
export async function decodeNativePreviewPng(input: Uint8Array, thumbnailOnly = false): Promise<NativePreviewRaster> {
  const bytes = Buffer.from(input)
  const dimensions = inspectRasterImage(bytes, 'image/png', {
    maxDimension: thumbnailOnly ? L.dimension : Number.MAX_SAFE_INTEGER,
    maxPixels: thumbnailOnly ? L.dimension ** 2 : Number.MAX_SAFE_INTEGER, allowCompressedPngMetadata: true
  })
  if (!dimensions || bytes.length > (thumbnailOnly ? L.bytes : L.sourceBytes)) return invalid()
  // Source attachments use the runtime's actual allocation limits. Generated
  // image validation keeps its original fixed policy through the default API.
  assertGeneratedPngData(bytes, dimensions, thumbnailOnly ? undefined : {
    maxDimension: Number.MAX_SAFE_INTEGER,
    maxPixels: Math.floor(bufferConstants.MAX_LENGTH / 4),
    maxInflatedBytes: bufferConstants.MAX_LENGTH,
  })
  const depth = bytes[24], color = bytes[25]
  const channels = color === 0 || color === 3 ? 1 : color === 2 ? 3 : color === 4 ? 2 : 4
  const bpp = Math.max(1, Math.ceil(depth * channels / 8))
  let palette = Buffer.alloc(0), transparency = Buffer.alloc(0)
  const compressed: Buffer[] = []
  for (let offset = 8; offset < bytes.length;) {
    const length = bytes.readUInt32BE(offset), kind = bytes.toString('ascii', offset + 4, offset + 8)
    const data = bytes.subarray(offset + 8, offset + 8 + length)
    if (thumbnailOnly && !['IHDR', 'IDAT', 'IEND'].includes(kind)) invalid()
    if (kind === 'PLTE') palette = data
    if (kind === 'tRNS') transparency = data
    if (kind === 'IDAT') compressed.push(data)
    offset += length + 12
  }
  // Derived output is a single fixed RGBA8 representation without metadata.
  if (thumbnailOnly && (depth !== 8 || color !== 6 || bytes[28] !== 0)) invalid()
  const passes = (bytes[28] ? PASSES : [[0, 0, 1, 1]]).map(([x, y, dx, dy]) => ({
    x, y, dx, dy, width: Math.max(0, Math.ceil((dimensions.width - x) / dx)),
    height: Math.max(0, Math.ceil((dimensions.height - y) / dy))
  })).filter(p => p.width && p.height)
  const expected = passes.reduce((n, p) => n + p.height * (1 + Math.ceil(p.width * depth * channels / 8)), 0)
  const packed = Buffer.concat(compressed)
  const decoded = await new Promise<Buffer>((resolve, reject) => {
    inflate(packed, { maxOutputLength: expected, info: true }, (error, result) => {
      if (error) { reject(error); return }
      const r = result as unknown as { buffer: Buffer; engine: { bytesWritten: number } }
      if (!r || r.buffer.length !== expected || r.engine.bytesWritten !== packed.length) { reject(new Error('Invalid native attachment preview zlib')); return }
      resolve(r.buffer)
    })
  })
  const rgba = new Uint8Array(dimensions.width * dimensions.height * 4)
  let offset = 0
  for (const pass of passes) {
    const rowBytes = Math.ceil(pass.width * channels * depth / 8)
    let previous = -1
    for (let y = 0; y < pass.height; y++) {
      const filter = decoded[offset++], start = offset
      for (let i = 0; i < rowBytes; i++) {
        const a = i < bpp ? 0 : decoded[start + i - bpp]
        const b = previous < 0 ? 0 : decoded[previous + i]
        const c = previous < 0 || i < bpp ? 0 : decoded[previous + i - bpp]
        decoded[start + i] = (decoded[start + i] + (filter === 0 ? 0 : filter === 1 ? a : filter === 2 ? b : filter === 3 ? Math.floor((a + b) / 2) : paeth(a, b, c))) & 255
      }
      const sample = (index: number): number => depth === 16 ? decoded.readUInt16BE(start + index * 2)
        : depth === 8 ? decoded[start + index]
          : (decoded[start + Math.floor(index * depth / 8)] >>> (8 - depth - index * depth % 8)) & ((1 << depth) - 1)
      const scaled = (v: number): number => Math.round(v * 255 / (depth === 16 ? 65535 : (1 << depth) - 1))
      for (let x = 0; x < pass.width; x++) {
        const index = x * channels, s0 = sample(index)
        let r: number, g: number, b: number, a = 255
        if (color === 3) {
          if (s0 * 3 + 2 >= palette.length) invalid()
          r = palette[s0 * 3]; g = palette[s0 * 3 + 1]; b = palette[s0 * 3 + 2]; a = transparency[s0] ?? 255
        } else if (color === 0 || color === 4) {
          r = g = b = scaled(s0)
          if (color === 4) a = scaled(sample(index + 1))
          else if (transparency.length && transparency.readUInt16BE(0) === s0) a = 0
        } else {
          const s1 = sample(index + 1), s2 = sample(index + 2)
          r = scaled(s0); g = scaled(s1); b = scaled(s2)
          if (color === 6) a = scaled(sample(index + 3))
          else if (transparency.length && transparency.readUInt16BE(0) === s0 && transparency.readUInt16BE(2) === s1 && transparency.readUInt16BE(4) === s2) a = 0
        }
        const dest = ((pass.y + y * pass.dy) * dimensions.width + pass.x + x * pass.dx) * 4
        rgba[dest] = r; rgba[dest + 1] = g; rgba[dest + 2] = b; rgba[dest + 3] = a
      }
      previous = start; offset += rowBytes
    }
  }
  if (offset !== decoded.length) invalid()
  return { ...dimensions, rgba }
}
export function scaleNativePreview(source: NativePreviewRaster): NativePreviewRaster {
  const ratio = Math.min(1, L.dimension / Math.max(source.width, source.height))
  const width = Math.max(1, Math.floor(source.width * ratio)), height = Math.max(1, Math.floor(source.height * ratio))
  const rgba = new Uint8Array(width * height * 4)
  for (let y = 0; y < height; y++) for (let x = 0; x < width; x++) {
    const from = (Math.min(source.height - 1, Math.floor(y * source.height / height)) * source.width + Math.min(source.width - 1, Math.floor(x * source.width / width))) * 4
    rgba.set(source.rgba.subarray(from, from + 4), (y * width + x) * 4)
  }
  return { width, height, rgba }
}
function chunk(kind: string, data: Buffer): Buffer {
  const result = Buffer.alloc(data.length + 12)
  result.writeUInt32BE(data.length, 0); result.write(kind, 4, 4, 'ascii'); data.copy(result, 8)
  let crc = 0xffffffff
  for (const byte of result.subarray(4, result.length - 4)) {
    crc ^= byte
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0)
  }
  result.writeUInt32BE((crc ^ 0xffffffff) >>> 0, result.length - 4)
  return result
}
export async function encodeNativePreviewPng({ width, height, rgba }: NativePreviewRaster, level?: number): Promise<Uint8Array> {
  if (!Number.isSafeInteger(width) || !Number.isSafeInteger(height) || width < 1 || height < 1
    || width > L.dimension || height > L.dimension || rgba.length !== width * height * 4) invalid()
  const scanlines = Buffer.alloc(height * (width * 4 + 1))
  for (let y = 0; y < height; y++) scanlines.set(rgba.subarray(y * width * 4, (y + 1) * width * 4), y * (width * 4 + 1) + 1)
  const compressed = await new Promise<Buffer>((resolve, reject) => {
    deflate(scanlines, { level }, (error, result) => error ? reject(error) : resolve(result))
  })
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0); header.writeUInt32BE(height, 4); header[8] = 8; header[9] = 6
  const png = Buffer.concat([signature, chunk('IHDR', header), chunk('IDAT', compressed), chunk('IEND', Buffer.alloc(0))])
  // Single encode attempt. Complex images may exceed the fixed wire budget.
  if (png.length > L.bytes) throw new Error('Native attachment preview exceeds byte budget')
  return png
}
