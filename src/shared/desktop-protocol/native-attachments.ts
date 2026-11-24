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
  'attachments.importClipboard': { target: NativeConversationTarget; transfer: NativeClipboardImageTransfer }
  'attachments.release': { target: NativeConversationTarget; ids: string[] }
}
export interface NativeClipboardImageTransfer {
  nonce: string
  sequence: number
  mimeType: 'image/png' | 'image/jpeg'
  byteLength: number
  identity: string
}
export const isNativeClipboardNonce = (value: unknown): value is string =>
  typeof value === 'string' && value.length === 32 && !/[^0-9a-f]/.test(value)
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
  const key = method === 'attachments.prepare' ? 'path' : method === 'attachments.importClipboard' ? 'transfer'
    : method === 'attachments.release' ? 'ids' : null
  if (!key || !p || typeof p !== 'object' || Array.isArray(p)
    || Object.keys(p).length !== 2 || !Object.hasOwn(p, 'target') || !Object.hasOwn(p, key)) {
    throw new Error('Invalid native attachment parameters')
  }
  const record = p as Record<string, unknown>
  const target = parseNativeConversationParams('conversation.select', JSON.stringify({ target: record.target })).target
  if (key === 'path') {
    if (typeof record.path !== 'string' || record.path.length < 1 || record.path.length > 4096
      || /[\x00-\x1f\x7f]/.test(record.path) || !/\.(png|jpe?g)$/i.test(record.path)) throw new Error('Invalid native attachment path')
  } else if (key === 'transfer') {
    const transfer = record.transfer as Partial<NativeClipboardImageTransfer> | null
    if (!transfer || typeof transfer !== 'object' || Array.isArray(transfer) || Object.keys(transfer).length !== 5
      || !isNativeClipboardNonce(transfer.nonce) || !Number.isSafeInteger(transfer.sequence) || transfer.sequence! < 1
      || !Number.isSafeInteger(transfer.byteLength) || transfer.byteLength! < 1 || transfer.byteLength! > NATIVE_ATTACHMENT_LIMITS.bytes
      || (transfer.mimeType !== 'image/png' && transfer.mimeType !== 'image/jpeg')
      || typeof transfer.identity !== 'string' || !/^[0-9]{1,20}:[0-9]{1,20}$/.test(transfer.identity)
      || /\s/.test(transfer.identity)) throw new Error('Invalid native clipboard transfer')
  } else validateNativeAttachmentIds(record.ids)
  return { ...record, target } as unknown as NativeAttachmentParameters[M]
}
