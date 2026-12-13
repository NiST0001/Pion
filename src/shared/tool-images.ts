import { Buffer } from 'node:buffer'

/** Static tool-result previews retain original content positions. */
export const MAX_TOOL_IMAGE_DIMENSION = 512

export interface ToolResultImage {
  type: 'image'
  data: string
  mimeType: 'image/png' | 'image/jpeg'
  width: number
  height: number
  /** Stable position in the original content array, not a generated identity. */
  partIndex: number
}

export interface ImageDimensions {
  width: number
  height: number
}

export interface RasterImageLimits {
  maxDimension?: number
  maxPixels?: number
  /** Header inspection only. Raster decoders own validation of compressed streams. */
  allowCompressedPngMetadata?: boolean
}

const PREVIEW_LIMITS: RasterImageLimits = { allowCompressedPngMetadata: true }

/** Canonical base64 decoding; an explicit caller budget remains caller-owned. */
export function decodeImageBase64(data: unknown, maxBytes?: number): Uint8Array | undefined {
  if (typeof data !== 'string' || (maxBytes !== undefined && (!Number.isSafeInteger(maxBytes) || maxBytes < 1))) return undefined
  if (!data.length || data.length % 4 !== 0) return undefined
  const length = data.length / 4 * 3 - (data.endsWith('==') ? 2 : data.endsWith('=') ? 1 : 0)
  if (maxBytes !== undefined && length > maxBytes) return undefined
  try {
    // Decode directly into the private result. Round-trip also checks the
    // alphabet, padding and unused bits that Node's decoder accepts loosely.
    const bytes = new Uint8Array(length)
    const view = Buffer.from(bytes.buffer)
    if (view.write(data, 'base64') !== length || view.toString('base64') !== data) return undefined
    return bytes
  } catch {
    return undefined
  }
}

/** Inspect dimensions before any raster decoding; reject animation and SVG. */
export function inspectRasterImage(
  bytes: Uint8Array,
  mimeType: string,
  limits: RasterImageLimits = PREVIEW_LIMITS
): ImageDimensions | undefined {
  if ((limits.maxDimension !== undefined && (!Number.isSafeInteger(limits.maxDimension) || limits.maxDimension < 1))
    || (limits.maxPixels !== undefined && (!Number.isSafeInteger(limits.maxPixels) || limits.maxPixels < 1))) return undefined
  const valid = (width: number, height: number): ImageDimensions | undefined => (
    width > 0 && height > 0 && Number.isSafeInteger(width * height)
      && (limits.maxDimension === undefined || (width <= limits.maxDimension && height <= limits.maxDimension))
      && (limits.maxPixels === undefined || width * height <= limits.maxPixels) ? { width, height } : undefined
  )
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  if (mimeType === 'image/png') {
    const signature = [137, 80, 78, 71, 13, 10, 26, 10]
    if (bytes.length < 45 || signature.some((byte, index) => bytes[index] !== byte)) return undefined
    if (view.getUint32(8) !== 13 || view.getUint32(12) !== 0x49484452) return undefined
    // PNG IHDR dimensions are positive 31-bit integers.
    const dimensions = valid(view.getInt32(16), view.getInt32(20))
    if (!dimensions) return undefined
    let offset = 8
    let hasImageData = false
    while (offset + 12 <= bytes.length) {
      const length = view.getUint32(offset)
      const type = view.getUint32(offset + 4)
      const next = offset + length + 12
      if (next > bytes.length) return undefined
      // acTL / fcTL / fdAT are APNG chunks, even if the first frame is static.
      if (type === 0x6163544c || type === 0x6663544c || type === 0x66644154) return undefined
      if (!limits.allowCompressedPngMetadata) {
        // Encoded-byte/dimension bounds alone do not bound ancillary inflate.
        // Previews never pass compressed text/profile streams to the browser.
        if (type === 0x69434350 || type === 0x7a545874) return undefined // iCCP / zTXt
        if (type === 0x69545874) { // iTXt: accept only a bounded uncompressed envelope.
          const start = offset + 8
          let keywordEnd = start
          while (keywordEnd < start + Math.min(length, 80) && bytes[keywordEnd] !== 0) keywordEnd++
          if (keywordEnd === start || keywordEnd - start > 79 || keywordEnd + 3 > start + length
            || bytes[keywordEnd] !== 0 || bytes[keywordEnd + 1] !== 0 || bytes[keywordEnd + 2] !== 0) return undefined
        }
      }
      if (offset !== 8 && type === 0x49484452) return undefined
      if (type === 0x49444154) hasImageData = true
      if (type === 0x49454e44) return length === 0 && hasImageData && next === bytes.length ? dimensions : undefined
      offset = next
    }
    return undefined
  }
  if (mimeType !== 'image/jpeg' || bytes.length < 12
    || bytes[0] !== 0xff || bytes[1] !== 0xd8
    || bytes[bytes.length - 2] !== 0xff || bytes[bytes.length - 1] !== 0xd9) return undefined
  let offset = 2
  while (offset + 4 <= bytes.length) {
    if (bytes[offset++] !== 0xff) return undefined
    while (bytes[offset] === 0xff) offset++
    const marker = bytes[offset++]
    if (marker === undefined || marker === 0xda || marker === 0xd9) return undefined
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) continue
    if (offset + 2 > bytes.length) return undefined
    const length = view.getUint16(offset)
    if (length < 2 || offset + length > bytes.length) return undefined
    if (marker === 0xc0 || marker === 0xc1 || marker === 0xc2) {
      if (length < 8) return undefined
      return valid(view.getUint16(offset + 5), view.getUint16(offset + 3))
    }
    offset += length
  }
  return undefined
}

/** Inspect one known image slot without collecting or decoding the rest of a result. */
export function toolImageAt(part: { data?: unknown; mimeType?: unknown }, partIndex: number): ToolResultImage | undefined {
  const { data, mimeType } = part
  if (typeof data !== 'string' || (mimeType !== 'image/png' && mimeType !== 'image/jpeg')) return
  const bytes = decodeImageBase64(data)
  const dimensions = bytes && inspectRasterImage(bytes, mimeType)
  if (dimensions) return { type: 'image', data, mimeType, ...dimensions, partIndex }
}

/** Preserve every supported image and its original content-array position. */
export function collectToolImages(content: unknown): { images: ToolResultImage[]; notice?: string } {
  const images: ToolResultImage[] = []
  if (!Array.isArray(content)) return { images }
  let rejected = false
  for (let partIndex = 0; partIndex < content.length; partIndex++) {
    const part: unknown = content[partIndex]
    if (!part || typeof part !== 'object' || (part as { type?: unknown }).type !== 'image') continue
    const image = toolImageAt(part, partIndex)
    if (image) images.push(image)
    else rejected = true
  }
  return { images, ...(rejected ? { notice: '部分图片格式未识别。' } : {}) }
}
