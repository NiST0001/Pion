/* Candidate bootstrap format only. This module performs no I/O or authorization.
 * Inputs are primitive JSON text, never arbitrary JavaScript objects: this avoids
 * executing getters/proxy traps and preserves duplicate keys for rejection.
 * The transport must separately enforce its byte budget and authenticated owner.
 */
export const HANDSHAKE_MAX_TEXT_UNITS = 1024 * 1024

export interface DesktopVersionOffer {
  major: number
  minor: number
  supported: string[]
  required: string[]
}

export interface DesktopHello {
  kind: 'desktop-hello'
  bootstrap: 1
  versions: DesktopVersionOffer[]
}

export type HandshakeParseResult =
  | { ok: true; hello: DesktopHello }
  | { ok: false; error: 'invalid-hello' }

export type HandshakeNegotiation =
  | { ok: true; version: { major: number; minor: number }; families: string[] }
  | { ok: false; error: 'invalid-hello' | 'no-common-version' | 'missing-required-family' }

// JSON.parse alone discards duplicate keys and rounds some numeric literals.
// Parse JSON grammar, then walk the original tokens to reject duplicate decoded
// keys and default to canonical safe unsigned integers.
export interface DesktopJsonTokenRules {
  number?: (path: readonly string[], value: number, token: string) => boolean | undefined
}
export const canonicalUnsigned = (value: number, token: string): boolean =>
  Number.isSafeInteger(value) && /^(0|[1-9][0-9]*)$/.test(token)

function checkTokens(text: string, rules?: DesktopJsonTokenRules): boolean {
  let i = 0
  const path: string[] = []
  const ws = () => { while (text[i] === ' ' || text[i] === '\n' || text[i] === '\r' || text[i] === '\t') i++ }
  // Grammar is already valid. Only keys need decoding, never message bodies.
  const skipString = () => {
    i++
    while (text[i] !== '"') {
      if (text[i] === '\\') i++
      i++
    }
    i++
  }
  // One entry per open container: object key set or null for an array.
  const stack: (Set<string> | null)[] = []
  do {
    ws()
    if (stack.length) {
      const keys = stack.at(-1)
      if (keys) {
        const start = i
        skipString()
        const key = JSON.parse(text.slice(start, i)) as string
        if (keys.has(key)) return false
        keys.add(key)
        path.push(key)
        ws(); i++; ws() // colon
      } else path.push('[]')
    }
    const first = text[i]
    if (first === '{' || first === '[') {
      i++; ws()
      if (text[i] !== '}' && text[i] !== ']') {
        stack.push(first === '{' ? new Set() : null)
        continue
      }
      i++
    } else if (first === '"') skipString()
    else {
      const start = i
      while (i < text.length && !',]} \n\r\t'.includes(text[i])) i++
      const token = text.slice(start, i)
      if (token !== 'true' && token !== 'false' && token !== 'null') {
        const number = Number(token)
        if (!(rules?.number?.(path, number, token) ?? canonicalUnsigned(number, token))) return false
      }
    }
    while (stack.length) {
      path.pop()
      ws()
      if (text[i++] === ',') break
      stack.pop()
    }
  } while (stack.length)
  return true
}

function exactObject(value: unknown, keys: readonly string[]): value is Record<string, unknown> {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) return false
  const actual = Object.keys(value)
  return actual.length === keys.length && keys.every((key) => Object.hasOwn(value, key))
}

function familyList(value: unknown): value is string[] {
  return Array.isArray(value) && value.length > 0 &&
    value.every((item) => typeof item === 'string' && /^[a-z][a-z0-9-]*$/.test(item)) &&
    new Set(value).size === value.length
}

function version(value: unknown): value is DesktopVersionOffer {
  if (!exactObject(value, ['major', 'minor', 'supported', 'required'])) return false
  if (typeof value.major !== 'number' || !Number.isSafeInteger(value.major) || value.major < 1 ||
      typeof value.minor !== 'number' || !Number.isSafeInteger(value.minor) || value.minor < 0 ||
      !familyList(value.supported) || !familyList(value.required)) return false
  return value.required.includes('control') && value.required.every((family) => (value.supported as string[]).includes(family))
}

/** Shared JSON grammar: duplicate keys and unsafe/noncanonical integers fail. */
export function parseDesktopJson(input: unknown, maxTextUnits = HANDSHAKE_MAX_TEXT_UNITS,
  tokenRules?: (value: unknown) => DesktopJsonTokenRules | undefined): { ok: true; value: unknown } | { ok: false } {
  // Small legacy hints never add a second budget below G1. Reassembled text
  // may explicitly supply its full encoded size after the owned frame transfer.
  const bytes = Math.max(HANDSHAKE_MAX_TEXT_UNITS, maxTextUnits)
  if (!Number.isSafeInteger(bytes) || typeof input !== 'string' || input.length > bytes
    || (input.length * 3 > bytes && new TextEncoder().encode(input).byteLength > bytes)) return { ok: false }
  return parseDesktopDocument(input, tokenRules)
}

/** Persisted JSON or a complete logical body after physical frame decoding. */
export function parseDesktopDocument(input: unknown,
  tokenRules?: (value: unknown) => DesktopJsonTokenRules | undefined): { ok: true; value: unknown } | { ok: false } {
  if (typeof input !== 'string') return { ok: false }
  try {
    const value: unknown = JSON.parse(input)
    return checkTokens(input, tokenRules?.(value)) ? { ok: true, value } : { ok: false }
  } catch { return { ok: false } }
}

/** Parse a complete primitive JSON string, rejecting duplicate and unknown fields. */
export function parseDesktopHello(input: unknown): HandshakeParseResult {
  const result = parseDesktopJson(input)
  if (!result.ok) return { ok: false, error: 'invalid-hello' }
  const parsed = result.value
  if (!exactObject(parsed, ['kind', 'bootstrap', 'versions']) ||
      parsed.kind !== 'desktop-hello' || parsed.bootstrap !== 1 || !Array.isArray(parsed.versions) ||
      parsed.versions.length === 0 ||
      !parsed.versions.every(version)) return { ok: false, error: 'invalid-hello' }
  const versions = parsed.versions as DesktopVersionOffer[]
  const identities = new Set(versions.map((item) => `${item.major}:${item.minor}`))
  if (identities.size !== versions.length) return { ok: false, error: 'invalid-hello' }
  return { ok: true, hello: parsed as unknown as DesktopHello }
}

/**
 * Pure, symmetric candidate negotiation. Exact advertised major/minor pairs
 * establish support; minor ranges or compatibility are never inferred. The
 * highest common pair is selected first. Missing requirements fail closed,
 * without searching an older pair. Both peers must independently compare the
 * result and establish the actual channel/owner and execution authorization.
 */
export function negotiateDesktopHello(leftText: unknown, rightText: unknown): HandshakeNegotiation {
  const left = parseDesktopHello(leftText)
  const right = parseDesktopHello(rightText)
  if (!left.ok || !right.ok) return { ok: false, error: 'invalid-hello' }
  const common = left.hello.versions.flatMap((a) => {
    const b = right.hello.versions.find((item) => item.major === a.major && item.minor === a.minor)
    return b ? [{ a, b }] : []
  }).sort((x, y) => y.a.major - x.a.major || y.a.minor - x.a.minor)
  if (common.length === 0) return { ok: false, error: 'no-common-version' }
  const { a, b } = common[0]
  const families = a.supported.filter((family) => b.supported.includes(family)).sort()
  if ([...a.required, ...b.required].some((family) => !families.includes(family))) {
    return { ok: false, error: 'missing-required-family' }
  }
  return { ok: true, version: { major: a.major, minor: a.minor }, families }
}
