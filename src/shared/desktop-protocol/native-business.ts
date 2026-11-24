import { parseDesktopJson } from './handshake'
import { parseNativeConversationParams, type NativeConversationTarget } from './native-conversation'

export const NATIVE_BUSINESS_DOMAINS = ['models', 'capabilities', 'tasks', 'git', 'workflows', 'sessions', 'usage', 'commands', 'plugins', 'terminal', 'notifications'] as const
export type NativeBusinessDomainName = typeof NATIVE_BUSINESS_DOMAINS[number]
export const NATIVE_BUSINESS_MAX_BYTES = 96 * 1024
export const NATIVE_BUSINESS_MAX_NODES = 4096
export interface NativeBusinessRequest {
  domain: NativeBusinessDomainName
  operation: string
  target: NativeConversationTarget | null
  args: unknown
  intentRevision: number
}
export interface NativeBusinessResponse {
  domain: NativeBusinessDomainName
  operation: string
  target: NativeConversationTarget | null
  intentRevision: number
  payload: unknown
}

/** Primitive raw JSON only; the shared scanner rejects decoded duplicate keys,
 * depth > 8 and noncanonical/unsafe identity numbers before domain parsing. */
export function parseNativeBusinessRequest(raw: unknown): NativeBusinessRequest {
  const invalid = () => new Error('Invalid native business parameters')
  if (typeof raw !== 'string' || raw.length > NATIVE_BUSINESS_MAX_BYTES
    || new TextEncoder().encode(raw).byteLength > NATIVE_BUSINESS_MAX_BYTES) throw invalid()
  const parsed = parseDesktopJson(raw, NATIVE_BUSINESS_MAX_BYTES)
  if (!parsed.ok || parsed.value === null || typeof parsed.value !== 'object' || Array.isArray(parsed.value)) throw invalid()
  const p = parsed.value as Record<string, unknown>
  const keys = ['domain', 'operation', 'target', 'args', 'intentRevision']
  if (Object.keys(p).length !== keys.length || !keys.every(key => Object.hasOwn(p, key))
    || !NATIVE_BUSINESS_DOMAINS.includes(p.domain as NativeBusinessDomainName)
    || typeof p.operation !== 'string' || !/^[a-z][a-zA-Z0-9.-]{0,63}$/.test(p.operation)
    || typeof p.intentRevision !== 'number' || !Number.isSafeInteger(p.intentRevision) || p.intentRevision <= 0) throw invalid()
  let nodes = 0
  const walk = (value: unknown, depth = 1): void => {
    if (depth > 8 || ++nodes > NATIVE_BUSINESS_MAX_NODES) throw invalid()
    if (value === null || typeof value !== 'object') return
    if (!Array.isArray(value) && Object.getPrototypeOf(value) !== Object.prototype) throw invalid()
    for (const [key, child] of Object.entries(value)) {
      // Routing is fixed by the composition registry, never by request data.
      if (['__proto__', 'prototype', 'constructor', 'channel', 'ipcChannel', 'route', 'callback'].includes(key)) throw invalid()
      walk(child, depth + 1)
    }
  }
  walk(p)
  const target = p.target === null ? null : parseNativeConversationParams('conversation.select', JSON.stringify({ target: p.target })).target
  if (target) Object.freeze(target)
  return { domain: p.domain as NativeBusinessDomainName, operation: p.operation,
    target, args: p.args, intentRevision: p.intentRevision }
}
