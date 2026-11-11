import { parseDesktopJson } from './handshake'
import { isNativeAttachmentId } from './native-attachments'
import { parseNativeConversationParams, type NativeConversationTarget } from './native-conversation'

export const NATIVE_ATTACHMENT_PREVIEW_LIMITS = Object.freeze({
  requestCharacters: 32 * 1024, bytes: 96 * 1024, dimension: 512,
  sourceBytes: 8 * 1024 * 1024, sourceDimension: 4096, sourcePixels: 16_000_000
})
export interface NativeAttachmentPreviewParams { target: NativeConversationTarget; id: string }
export interface NativeAttachmentPreviewResponse extends NativeAttachmentPreviewParams {
  thumbnail: { mimeType: 'image/png'; width: number; height: number; data: string }
}
/** Raw JSON preserves duplicate fields for rejection. No object/getter evaluation. */
export function parseNativeAttachmentPreviewParams(raw: unknown): NativeAttachmentPreviewParams {
  const parsed = parseDesktopJson(raw, NATIVE_ATTACHMENT_PREVIEW_LIMITS.requestCharacters)
  const p = parsed.ok ? parsed.value : undefined
  if (!p || typeof p !== 'object' || Array.isArray(p) || Object.keys(p).length !== 2
    || !Object.hasOwn(p, 'target') || !Object.hasOwn(p, 'id')) throw new Error('Invalid native attachment preview parameters')
  const record = p as Record<string, unknown>
  if (!isNativeAttachmentId(record.id)) throw new Error('Invalid native attachment preview ID')
  const target = parseNativeConversationParams('conversation.select', JSON.stringify({ target: record.target })).target
  return { target, id: record.id }
}
