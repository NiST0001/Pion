import { parseDesktopJson } from './handshake'
import { nativeConversationTarget, type NativeConversationTarget } from './native-conversation'

export const NATIVE_REFERENCE_METHODS = ['references.list'] as const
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
/** Candidate paths are plain project-relative text, never URLs or reference payloads. */
export function isNativeReferencePath(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && !value.includes('\0') && !value.startsWith('/')
    && value.split('/').every(part => part.length > 0 && part !== '.' && part !== '..')
}
export function parseNativeReferenceParams(method: NativeReferenceMethod, raw: unknown): NativeReferenceParameters['references.list'] {
  const parsed = parseDesktopJson(raw)
  return validateNativeReferenceParams(method, parsed.ok ? parsed.value : undefined)
}
export function validateNativeReferenceParams(method: NativeReferenceMethod, p: unknown): NativeReferenceParameters['references.list'] {
  if (method !== 'references.list' || !p || typeof p !== 'object' || Array.isArray(p)
    || !['target', 'query', 'limit'].every(key => Object.hasOwn(p, key))) {
    throw new Error('Invalid native reference parameters')
  }
  const record = p as Record<string, unknown>
  const target = nativeConversationTarget(record.target)
  if (typeof record.query !== 'string'
    || typeof record.limit !== 'number' || !Number.isSafeInteger(record.limit)
    || record.limit < 1) throw new Error('Invalid native reference parameters')
  return { target, query: record.query, limit: record.limit }
}
