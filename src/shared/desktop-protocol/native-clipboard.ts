import { parseDesktopDocument, parseDesktopJson } from './handshake'

/** Complete text and its receipt travel in the actual G1 frame.
 * No display clipping is valid for this complete-text protocol. */
export const NATIVE_CLIPBOARD_CHANNEL = 'pion:native-clipboard' as const
export interface NativeClipboardReceipt {
  version: 1
  id: string
  ownerEpoch: number
  documentId: string
  requestId: number
  contextDigest: string
  textBytes: number
  textSha256: string
}
export interface NativeClipboardApply extends NativeClipboardReceipt { text: string }
export interface NativeClipboardAck extends NativeClipboardReceipt {
  outcome: 'interface-submitted' | 'not-dispatched'
}
const receiptKeys = ['version', 'id', 'ownerEpoch', 'documentId', 'requestId', 'contextDigest', 'textBytes', 'textSha256']
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
const digest = /^[0-9a-f]{64}$/
function fail(): never { throw new Error('Native clipboard receipt rejected') }
export function validClipboardDocument(ownerEpoch: unknown, documentId: unknown): boolean {
  return Number.isSafeInteger(ownerEpoch) && (ownerEpoch as number) > 0 && typeof documentId === 'string' && uuid.test(documentId)
}
function record(value: unknown, extra: string): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) fail()
  const p = value as Record<string, unknown>
  const keys = [...receiptKeys, extra]
  if (keys.some(k => !Object.hasOwn(p, k))
    || p.version !== 1 || typeof p.id !== 'string' || !uuid.test(p.id)
    || !validClipboardDocument(p.ownerEpoch, p.documentId)
    || typeof p.contextDigest !== 'string' || !digest.test(p.contextDigest)
    || typeof p.textSha256 !== 'string' || !digest.test(p.textSha256)
    || !Number.isSafeInteger(p.requestId) || (p.requestId as number) < 1
    || !Number.isSafeInteger(p.textBytes) || (p.textBytes as number) < 1) fail()
  return Object.fromEntries(keys.map(key => [key, p[key]]))
}
/** Reject lone UTF-16 surrogates rather than hashing replacement bytes. */
export function nativeClipboardTextBytes(text: unknown): number {
  if (typeof text !== 'string' || !text.length) fail()
  let bytes = 0
  for (const ch of text) {
    const point = ch.codePointAt(0)!
    if (point >= 0xd800 && point <= 0xdfff) fail()
    bytes += point <= 0x7f ? 1 : point <= 0x7ff ? 2 : point <= 0xffff ? 3 : 4
  }
  return bytes
}
export function parseNativeClipboardApply(raw: unknown): NativeClipboardApply {
  const parsed = parseDesktopDocument(raw)
  const p = record(parsed.ok ? parsed.value : undefined, 'text')
  if (nativeClipboardTextBytes(p.text) !== p.textBytes) fail()
  return p as unknown as NativeClipboardApply
}
/** Only a dedicated typed native-owner RPC may call the host ACK method. */
export function parseNativeClipboardAck(raw: unknown): NativeClipboardAck {
  const parsed = parseDesktopJson(raw)
  return validateNativeClipboardAck(parsed.ok ? parsed.value : undefined)
}
export function validateNativeClipboardAck(value: unknown): NativeClipboardAck {
  const p = record(value, 'outcome')
  if (p.outcome !== 'interface-submitted' && p.outcome !== 'not-dispatched') fail()
  return p as unknown as NativeClipboardAck
}
export function sameNativeClipboardReceipt(a: NativeClipboardReceipt, b: NativeClipboardReceipt): boolean {
  return receiptKeys.every(key => a[key as keyof NativeClipboardReceipt] === b[key as keyof NativeClipboardReceipt])
}
