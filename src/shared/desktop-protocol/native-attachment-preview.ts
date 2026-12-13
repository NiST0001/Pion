import { parseDesktopJson } from './handshake'
import { isNativeAttachmentId } from './native-attachments'
import { nativeConversationTarget, type NativeConversationTarget } from './native-conversation'

export const NATIVE_ATTACHMENT_PREVIEW_LIMITS = Object.freeze({
  dimension: 512,
  // The bytes-only helper length prefix is BE-u32.
  sourceBytes: 0xffff_ffff
})
/** Ordinary raster formats decoded by the native bytes-only helper. Sources
 * retain their original MIME; only the derived RGBA8 PNG crosses the UI wire. */
export const NATIVE_ATTACHMENT_PREVIEW_MIME_TYPES = Object.freeze([
  'image/png', 'image/jpeg', 'image/bmp', 'image/gif', 'image/x-icon',
  'image/vnd.microsoft.icon', 'image/tiff', 'image/webp', 'image/svg+xml', 'image/avif', 'image/heic'
] as const)
export interface NativeAttachmentPreviewParams { target: NativeConversationTarget; id: string }
export interface NativeAttachmentPreviewResponse extends NativeAttachmentPreviewParams {
  thumbnail: { mimeType: 'image/png'; width: number; height: number; data: string }
}
/** Raw JSON preserves duplicate fields for rejection. No object/getter evaluation. */
export function parseNativeAttachmentPreviewParams(raw: unknown): NativeAttachmentPreviewParams {
  const parsed = parseDesktopJson(raw)
  return validateNativeAttachmentPreviewParams(parsed.ok ? parsed.value : undefined)
}
export function validateNativeAttachmentPreviewParams(p: unknown): NativeAttachmentPreviewParams {
  if (!p || typeof p !== 'object' || Array.isArray(p)
    || !Object.hasOwn(p, 'target') || !Object.hasOwn(p, 'id')) throw new Error('Invalid native attachment preview parameters')
  const record = p as Record<string, unknown>
  if (!isNativeAttachmentId(record.id)) throw new Error('Invalid native attachment preview ID')
  const target = nativeConversationTarget(record.target)
  return { target, id: record.id }
}
