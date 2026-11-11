import { parseDesktopJson } from './handshake'
import { parseNativeConversationParams, type NativeConversationTarget } from './native-conversation'

/** Queue-edit admission uses base64 character count, including the original message. */
export const NATIVE_ATTACHMENT_LIMITS = Object.freeze({ count: 32, bytes: 8 * 1024 * 1024, encodedCharacters: 24 * 1024 * 1024, editGroups: 8 })
export interface NativeAttachmentReceipt {
  id: string
  name: string
  mimeType: 'image/png' | 'image/jpeg'
  width: number
  height: number
  byteLength: number
}
export interface NativeAttachmentParameters {
  'attachments.prepare': { target: NativeConversationTarget; path: string }
  'attachments.release': { target: NativeConversationTarget; ids: string[] }
}
export type NativeAttachmentMethod = keyof NativeAttachmentParameters
export function isNativeAttachmentId(value: unknown): value is string {
  return typeof value === 'string' && /^attachment-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value)
}
export function validateNativeAttachmentIds(value: unknown): string[] {
  if (!Array.isArray(value) || value.length > NATIVE_ATTACHMENT_LIMITS.count
    || !value.every(isNativeAttachmentId) || new Set(value).size !== value.length) throw new Error('Invalid native attachment IDs')
  return [...value]
}
export function parseNativeAttachmentParams<M extends NativeAttachmentMethod>(method: M, raw: unknown): NativeAttachmentParameters[M] {
  const parsed = parseDesktopJson(raw, 32 * 1024)
  const p = parsed.ok ? parsed.value : undefined
  const prepare = method === 'attachments.prepare'
  if ((!prepare && method !== 'attachments.release') || !p || typeof p !== 'object' || Array.isArray(p)
    || Object.keys(p).length !== 2 || !Object.hasOwn(p, 'target') || !Object.hasOwn(p, prepare ? 'path' : 'ids')) {
    throw new Error('Invalid native attachment parameters')
  }
  const record = p as Record<string, unknown>
  const target = parseNativeConversationParams('conversation.select', JSON.stringify({ target: record.target })).target
  if (prepare) {
    if (typeof record.path !== 'string' || record.path.length < 1 || record.path.length > 4096
      || /[\x00-\x1f\x7f]/.test(record.path) || !/\.(png|jpe?g)$/i.test(record.path)) throw new Error('Invalid native attachment path')
  } else validateNativeAttachmentIds(record.ids)
  return { ...record, target } as unknown as NativeAttachmentParameters[M]
}
