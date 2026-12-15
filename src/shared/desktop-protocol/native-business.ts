import { parseDesktopJson } from './handshake'
import { nativeConversationTarget, type NativeConversationTarget } from './native-conversation'

export const NATIVE_BUSINESS_DOMAINS = ['models', 'capabilities', 'tasks', 'git', 'workflows', 'sessions', 'usage', 'commands', 'plugins', 'terminal', 'notifications', 'preferences', 'bots', 'creation'] as const
export type NativeBusinessDomainName = typeof NATIVE_BUSINESS_DOMAINS[number]
export const NATIVE_BUSINESS_MAX_BYTES = 1024 * 1024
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
 * and noncanonical/unsafe identity numbers before domain parsing. */
export function parseNativeBusinessRequest(raw: unknown): NativeBusinessRequest {
  const parsed = parseDesktopJson(raw, NATIVE_BUSINESS_MAX_BYTES, value =>
    (value as NativeBusinessRequest)?.domain === 'creation'
      ? { number: (path, n) => path[0] === 'args' ? Number.isFinite(n) : undefined } : undefined)
  return validateNativeBusinessRequest(parsed.ok ? parsed.value : undefined)
}

export function validateNativeBusinessRequest(input: unknown): NativeBusinessRequest {
  const invalid = () => new Error('Invalid native business parameters')
  if (!input || typeof input !== 'object' || Array.isArray(input)) throw invalid()
  const p = input as Record<string, unknown>
  const keys = ['domain', 'operation', 'target', 'args', 'intentRevision']
  if (Object.keys(p).length !== keys.length || !keys.every(key => Object.hasOwn(p, key))
    || !NATIVE_BUSINESS_DOMAINS.includes(p.domain as NativeBusinessDomainName)
    || typeof p.operation !== 'string' || !/^[a-z][a-zA-Z0-9.-]*$/.test(p.operation)
    || typeof p.intentRevision !== 'number' || !Number.isSafeInteger(p.intentRevision) || p.intentRevision <= 0) throw invalid()
  // Parsed JSON may be deeper than a JS call stack. Visit only containers;
  // routing still belongs exclusively to the composition registry.
  const pending = [p]
  while (pending.length) {
    const current = pending.pop()!
    if (!Array.isArray(current) && Object.getPrototypeOf(current) !== Object.prototype) throw invalid()
    for (const key of Object.keys(current)) {
      if (['__proto__', 'prototype', 'constructor', 'channel', 'ipcChannel', 'route', 'callback'].includes(key)) throw invalid()
      const child = current[key]
      if (child && typeof child === 'object') pending.push(child as Record<string, unknown>)
    }
  }
  if (p.domain === 'creation' && p.target !== null) throw invalid()
  const target = p.target === null ? null : Object.freeze(nativeConversationTarget(p.target))
  return { domain: p.domain as NativeBusinessDomainName, operation: p.operation,
    target, args: p.args, intentRevision: p.intentRevision }
}
