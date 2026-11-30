import { Buffer } from 'node:buffer'
import { isAbsolute } from 'node:path'
import type { ImageContent } from '../../../shared/types'
import { decodeImageBase64 } from '../../../shared/tool-images'
import {
  NATIVE_ATTACHMENT_PREVIEW_LIMITS as L, NATIVE_ATTACHMENT_PREVIEW_MIME_TYPES, parseNativeAttachmentPreviewParams,
  type NativeAttachmentPreviewResponse
} from '../../../shared/desktop-protocol/native-attachment-preview'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import {
  decodeNativePreviewPng, encodeNativePreviewPng, scaleNativePreview,
  type NativeAttachmentPreviewEncoder
} from './attachment-preview-codec'

import type { NativeAttachmentJpegPreviewEncoder } from './jpeg-preview-worker'
export type { NativeAttachmentJpegPreviewEncoder } from './jpeg-preview-worker'
export type { NativeAttachmentPreviewEncoder, NativePreviewRaster } from './attachment-preview-codec'
export type NativeAttachmentPreviewGuard = () => void
/** Composition supplies a private, owned snapshot; never a file loader or SDK query. */
export type NativeAttachmentPreviewResolver = (
  target: NativeConversationTarget, id: string, guard: NativeAttachmentPreviewGuard
) => ImageContent | Promise<ImageContent>

/** Node-only pixel projection. Original bytes/metadata never enter the response.
 * Other ordinary rasters share the explicitly injected bytes-only process encoder.
 * The one real operation includes resolve, decode, encode, and output validation.
 */
export async function deriveNativeAttachmentThumbnail(
  image: ImageContent, checkedGuard: NativeAttachmentPreviewGuard,
  encoder: NativeAttachmentPreviewEncoder = encodeNativePreviewPng,
  encodeImage?: (bytes: Uint8Array, guard: NativeAttachmentPreviewGuard) => Promise<Uint8Array>
): Promise<NativeAttachmentPreviewResponse['thumbnail']> {
  checkedGuard()
  if (!image || image.type !== 'image') throw new Error('Invalid native attachment preview source')
  if (!(NATIVE_ATTACHMENT_PREVIEW_MIME_TYPES as readonly string[]).includes(image.mimeType)) throw new Error('Native attachment preview unsupported image format')
  if (image.mimeType !== 'image/png' && !encodeImage) throw new Error('Native attachment preview unsupported: image helper unavailable')
  const bytes = decodeImageBase64(image.data, L.sourceBytes)
  if (!bytes) throw new Error('Invalid native attachment preview source bytes')
  const raster = image.mimeType === 'image/png' && !encodeImage ? scaleNativePreview(await decodeNativePreviewPng(bytes)) : undefined
  checkedGuard()
  const encoded = raster ? await encoder(raster) : await encodeImage!(bytes, checkedGuard)
  checkedGuard()
  if (!(encoded instanceof Uint8Array) || encoded.byteLength > L.bytes) throw new Error('Native attachment preview exceeds byte budget')
  const snapshot = Uint8Array.from(encoded)
  const verified = await decodeNativePreviewPng(snapshot, true)
  checkedGuard()
  if (raster && (verified.width !== raster.width || verified.height !== raster.height)) throw new Error('Native attachment preview dimensions changed')
  return { mimeType: 'image/png', width: verified.width, height: verified.height, data: Buffer.from(snapshot).toString('base64') }
}

export class NativeAttachmentPreviewService {
  private retired = false
  private pending: Promise<NativeAttachmentPreviewResponse> | undefined
  constructor(
    private readonly owner: object,
    private readonly resolve: NativeAttachmentPreviewResolver,
    private readonly encoder: NativeAttachmentPreviewEncoder = encodeNativePreviewPng,
    private readonly jpegEncoder?: NativeAttachmentJpegPreviewEncoder
  ) {
    if (!owner || typeof owner !== 'object' || typeof resolve !== 'function' || typeof encoder !== 'function') {
      throw new Error('Invalid native attachment preview service')
    }
  }
  private check(owner: object, guard: NativeAttachmentPreviewGuard): void {
    if (owner !== this.owner || this.retired || typeof guard !== 'function') throw new Error('Native attachment preview owner retired')
    guard()
    if (this.retired) throw new Error('Native attachment preview owner retired')
  }
  preview(owner: object, raw: unknown, guard: NativeAttachmentPreviewGuard): Promise<NativeAttachmentPreviewResponse> {
    this.check(owner, guard)
    const { target, id } = parseNativeAttachmentPreviewParams(raw)
    if (!isAbsolute(target.cwd) || (target.sessionPath !== null && !isAbsolute(target.sessionPath))) throw new Error('Invalid native attachment preview target')
    if (this.pending) throw new Error('Native attachment preview operation pending')
    const checkedGuard = () => this.check(owner, guard)
    // Install the actual slot before invoking any injected resolver/encoder.
    const operation = Promise.resolve().then(async () => {
      checkedGuard()
      const image = await this.resolve({ ...target }, id, checkedGuard)
      const jpeg = this.jpegEncoder
      const thumbnail = await deriveNativeAttachmentThumbnail(image, checkedGuard, this.encoder,
        jpeg && ((bytes, check) => jpeg.encode(owner, bytes, check)))
      return { target, id, thumbnail }
    })
    this.pending = operation
    void operation.then(() => { if (this.pending === operation) this.pending = undefined }, () => { if (this.pending === operation) this.pending = undefined })
    return operation
  }
  retire(): void { this.retired = true; this.jpegEncoder?.retire() }
  async shutdown(): Promise<void> {
    this.retire()
    // A stale scope, logical retirement, or caller stopping its wait leaves the
    // original codec promise retained here until it actually settles.
    await Promise.allSettled([
      ...(this.pending ? [this.pending] : []),
      ...(this.jpegEncoder ? [this.jpegEncoder.shutdown()] : [])
    ])
  }
}
