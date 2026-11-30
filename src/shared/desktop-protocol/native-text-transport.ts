import { parseDesktopJson } from './handshake'
import { parseNativeConversationParams, type NativeConversationTarget } from './native-conversation'
import { parseNativeDraftParams } from './native-drafts'

export const NATIVE_TEXT_CHUNK_BYTES = 32 * 1024
/** Rust strings require Unicode scalar values. Reject explicitly; never normalize source text. */
export function assertNativeTextUnicode(text: string): void {
  if (/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(text)) {
    throw new Error('Text contains an unpaired UTF-16 surrogate; native text transfer requires valid Unicode. Transfer aborted without text replacement.')
  }
}
export const NATIVE_TEXT_METHODS = ['session.text.begin', 'session.text.append', 'session.text.finish', 'session.text.read', 'session.text.release'] as const
export type NativeTextMethod = typeof NATIVE_TEXT_METHODS[number]
export type NativeTextOperation = 'conversation.send' | 'drafts.save'
export const nativeTextId = (v: unknown): v is string => typeof v === 'string' && /^text-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(v)
const exact = (v: unknown, keys: string[]): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
  && Object.keys(v).length === keys.length && keys.every(k => Object.hasOwn(v, k))
const sequence = (v: unknown): v is number => typeof v === 'number' && Number.isSafeInteger(v) && v >= 0
export function textField(method: NativeTextOperation): 'message' | 'text' { return method === 'conversation.send' ? 'message' : 'text' }
/** Validate every original non-text field before a receipt can replace the text field. */
export function validateTextPayload(method: NativeTextOperation, params: unknown): Record<string, unknown> {
  if (!params || typeof params !== 'object' || Array.isArray(params)) throw new Error('Invalid text payload')
  const p = params as Record<string, unknown>
  if (method === 'conversation.send') parseNativeConversationParams(method, JSON.stringify(p))
  else {
    const { target, ...draft } = p
    const t = parseNativeConversationParams('conversation.select', JSON.stringify({ target })).target
    const d = parseNativeDraftParams(method, JSON.stringify(draft))
    if (t.cwd !== d.key.cwd || t.sessionPath !== d.key.sessionPath || t.sessionId !== d.key.sessionId) throw new Error('Invalid text target')
  }
  return p
}
export function receiptPayload(method: string, params: unknown): { id: string; original: Record<string, unknown> } | undefined {
  if (method !== 'conversation.send' && method !== 'drafts.save') return
  if (!params || typeof params !== 'object' || Array.isArray(params)) return
  const p = params as Record<string, unknown>, field = textField(method), receipt = p[field]
  if (typeof receipt === 'string') return
  if (!exact(receipt, ['textReceipt']) || !nativeTextId(receipt.textReceipt)) throw new Error('Invalid text receipt')
  const original = validateTextPayload(method, { ...p, [field]: '' })
  return { id: receipt.textReceipt, original }
}
export function parseNativeTextParams(method: NativeTextMethod, raw: unknown): Record<string, unknown> {
  const parsed = parseDesktopJson(raw, 256 * 1024)
  const p = parsed.ok ? parsed.value : undefined
  if (method === 'session.text.begin') {
    if (!exact(p, ['operation', 'params']) || (p.operation !== 'conversation.send' && p.operation !== 'drafts.save')) throw new Error('Invalid text begin')
    const original = validateTextPayload(p.operation, p.params)
    if (original[textField(p.operation)] !== '' || Object.hasOwn(original, 'clipboard')) throw new Error('Invalid text begin')
    return p
  }
  const keys = method === 'session.text.append' ? ['target', 'id', 'sequence', 'text']
    : method === 'session.text.read' || method === 'session.text.finish' ? ['target', 'id', 'sequence'] : ['target', 'id']
  if (!exact(p, keys) || !nativeTextId(p.id)) throw new Error('Invalid text transfer')
  parseNativeConversationParams('conversation.select', JSON.stringify({ target: p.target }))
  if (method !== 'session.text.release' && !sequence(p.sequence)) throw new Error('Invalid text sequence')
  if (method === 'session.text.append' && (typeof p.text !== 'string' || !p.text.length || p.text.includes('\0')
    || Buffer.byteLength(p.text, 'utf8') > NATIVE_TEXT_CHUNK_BYTES)) throw new Error('Invalid text chunk')
  if (method === 'session.text.append') assertNativeTextUnicode(p.text as string)
  return p
}
export type NativeTextTarget = NativeConversationTarget
