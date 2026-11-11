import { parseDesktopJson } from './handshake'
import { parseNativeConversationParams, type NativeConversationTarget } from './native-conversation'

export const NATIVE_REFERENCE_METHODS = ['references.list'] as const
export const NATIVE_REFERENCE_LIMITS = Object.freeze({ entries: 40, query: 256, path: 1024, outputBytes: 4 * 1024 * 1024, paths: 100000 })
export interface NativeReferenceParameters {
  'references.list': { target: NativeConversationTarget; query: string; limit: number }
}
export type NativeReferenceMethod = keyof NativeReferenceParameters
export interface NativeReferenceResponse {
  target: NativeConversationTarget
  query: string
  entries: { path: string; label: string }[]
  truncated: boolean
}
const safeText = (value: unknown, max: number): value is string => typeof value === 'string'
  && value.length <= max && !/[\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069\ufffd\ud800-\udfff]/u.test(value)

/** Candidate paths are plain project-relative text, never URLs or reference payloads. */
export function isNativeReferencePath(value: unknown): value is string {
  return safeText(value, NATIVE_REFERENCE_LIMITS.path) && value.length > 0
    && !value.includes('\\') && !value.includes(':')
    && value.split('/').every(part => part.length > 0 && part !== '.' && part !== '..' && part.toLowerCase() !== '.git')
}
export function parseNativeReferenceParams(method: NativeReferenceMethod, raw: unknown): NativeReferenceParameters['references.list'] {
  const parsed = parseDesktopJson(raw, 32 * 1024)
  const p = parsed.ok ? parsed.value : undefined
  if (method !== 'references.list' || !p || typeof p !== 'object' || Array.isArray(p)
    || Object.keys(p).length !== 3 || !['target', 'query', 'limit'].every(key => Object.hasOwn(p, key))) {
    throw new Error('Invalid native reference parameters')
  }
  const record = p as Record<string, unknown>
  const target = parseNativeConversationParams('conversation.select', JSON.stringify({ target: record.target })).target
  if (!safeText(target.cwd, 4096) || (target.sessionPath !== null && !safeText(target.sessionPath, 4096))
    || (target.sessionId !== null && (!safeText(target.sessionId, 512) || !/^[A-Za-z0-9_-]+$/.test(target.sessionId)))
    || !safeText(record.query, NATIVE_REFERENCE_LIMITS.query)
    || typeof record.limit !== 'number' || !Number.isSafeInteger(record.limit)
    || record.limit < 1 || record.limit > NATIVE_REFERENCE_LIMITS.entries) throw new Error('Invalid native reference parameters')
  return { target, query: record.query, limit: record.limit }
}
