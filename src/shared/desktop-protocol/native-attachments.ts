import { parseDesktopJson } from './handshake'
import { nativeConversationTarget, type NativeConversationTarget, type NativeExistingConversationTarget } from './native-conversation'

/** Same extension/MIME pairs as the desktop composer's image file inputs. */
export const NATIVE_ATTACHMENT_IMAGE_TYPES = Object.freeze({
  avif: 'image/avif', bmp: 'image/bmp', gif: 'image/gif', heic: 'image/heic',
  ico: 'image/x-icon', jpeg: 'image/jpeg', jpg: 'image/jpeg', png: 'image/png',
  svg: 'image/svg+xml', tif: 'image/tiff', tiff: 'image/tiff', webp: 'image/webp'
} as const)
export type NativeAttachmentMimeType = typeof NATIVE_ATTACHMENT_IMAGE_TYPES[keyof typeof NATIVE_ATTACHMENT_IMAGE_TYPES]
export function nativeAttachmentMimeType(path: string): NativeAttachmentMimeType | null {
  const extension = path.slice(path.lastIndexOf('.') + 1).toLowerCase()
  return Object.hasOwn(NATIVE_ATTACHMENT_IMAGE_TYPES, extension)
    ? NATIVE_ATTACHMENT_IMAGE_TYPES[extension as keyof typeof NATIVE_ATTACHMENT_IMAGE_TYPES] : null
}
export function nativeAttachmentExtension(mime: NativeAttachmentMimeType): string {
  return Object.entries(NATIVE_ATTACHMENT_IMAGE_TYPES).find(([, value]) => value === mime)![0]
}
export function isNativeAttachmentMimeType(value: unknown): value is NativeAttachmentMimeType {
  return typeof value === 'string' && Object.values(NATIVE_ATTACHMENT_IMAGE_TYPES).some(mime => mime === value)
}
/** HOST ONLY: original encoded bytes, including metadata. Never serialize to G1. */
export interface NativeAttachmentSnapshot { name: string; mimeType: NativeAttachmentMimeType; bytes: Uint8Array }

export interface NativeAttachmentReceipt {
  id: string
  name: string
  mimeType: NativeAttachmentMimeType
  /** Zero means dimensions have not been decoded. Preview admission is separate. */
  width: number
  height: number
  byteLength: number
}
export interface NativeAttachmentParameters {
  'attachments.prepare': { target: NativeConversationTarget; path: string }
  'attachments.recall': { target: NativeExistingConversationTarget; entryId: string }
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
  if (!Array.isArray(value) || !value.every(isNativeAttachmentId) || new Set(value).size !== value.length) throw new Error('Invalid native attachment IDs')
  return [...value]
}
export function parseNativeAttachmentParams<M extends NativeAttachmentMethod>(method: M, raw: unknown): NativeAttachmentParameters[M] {
  // The enclosing G1 transport enforces its actual 1 MiB encoded frame.
  const parsed = parseDesktopJson(raw, 1024 * 1024)
  return validateNativeAttachmentParams(method, parsed.ok ? parsed.value : undefined)
}
export function validateNativeAttachmentParams<M extends NativeAttachmentMethod>(method: M, p: unknown): NativeAttachmentParameters[M] {
  const key = method === 'attachments.prepare' ? 'path' : method === 'attachments.importClipboard' ? 'transfer'
    : method === 'attachments.release' ? 'ids' : method === 'attachments.recall' ? 'entryId' : null
  if (!key || !p || typeof p !== 'object' || Array.isArray(p)
    || !Object.hasOwn(p, 'target') || !Object.hasOwn(p, key)) {
    throw new Error('Invalid native attachment parameters')
  }
  const record = p as Record<string, unknown>
  const target = nativeConversationTarget(record.target)
  if (key === 'entryId') {
    if (!target.sessionPath || !target.sessionId || typeof record.entryId !== 'string' || !record.entryId || record.entryId.includes('\0')) {
      throw new Error('Invalid native attachment entry')
    }
    return { target, entryId: record.entryId } as NativeAttachmentParameters[M]
  }
  if (key === 'path') {
    if (typeof record.path !== 'string' || record.path.length < 1
      || record.path.includes('\0') || !nativeAttachmentMimeType(record.path)) throw new Error('Invalid native attachment path')
  } else if (key === 'transfer') {
    const transfer = record.transfer as Partial<NativeClipboardImageTransfer> | null
    if (!transfer || typeof transfer !== 'object' || Array.isArray(transfer)
      || !isNativeClipboardNonce(transfer.nonce) || !Number.isSafeInteger(transfer.sequence) || transfer.sequence! < 1
      || !Number.isSafeInteger(transfer.byteLength) || transfer.byteLength! < 1
      || (transfer.mimeType !== 'image/png' && transfer.mimeType !== 'image/jpeg')
      || typeof transfer.identity !== 'string' || !/^[0-9]{1,20}:[0-9]{1,20}$/.test(transfer.identity)
      || /\s/.test(transfer.identity)) throw new Error('Invalid native clipboard transfer')
    const { nonce, sequence, mimeType, byteLength, identity } = transfer
    return { target, transfer: { nonce, sequence, mimeType, byteLength, identity } } as NativeAttachmentParameters[M]
  } else return { target, ids: validateNativeAttachmentIds(record.ids) } as NativeAttachmentParameters[M]
  return { target, path: record.path } as NativeAttachmentParameters[M]
}
