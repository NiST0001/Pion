/* Candidate bootstrap format only. This module performs no I/O or authorization.
 * Inputs are primitive JSON text, never arbitrary JavaScript objects: this avoids
 * executing getters/proxy traps and preserves duplicate keys for rejection.
 * The transport must separately enforce its byte budget and authenticated owner.
 */
export const HANDSHAKE_MAX_TEXT_UNITS = 16_384
export const HANDSHAKE_MAX_VERSIONS = 16
export const HANDSHAKE_MAX_FAMILIES = 32
export const HANDSHAKE_MAX_FAMILY_LENGTH = 64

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
// First parse for JSON grammar, then walk the original text with bounded depth,
// reject duplicate decoded keys and accept only canonical safe unsigned integers.
function checkTokens(text: string, readingOffset = false): boolean {
  let i = 0
  const path: string[] = []
  const ws = () => { while (text[i] === ' ' || text[i] === '\n' || text[i] === '\r' || text[i] === '\t') i++ }
  const string = (): string => {
    const start = i++
    while (text[i] !== '"') {
      if (text[i] === '\\') i++
      i++
    }
    i++
    return JSON.parse(text.slice(start, i)) as string
  }
  const value = (depth: number): void => {
    if (depth > 8) throw new Error('depth')
    ws()
    const first = text[i]
    if (first === '"') { string(); return }
    if (first === '{') {
      i++; ws()
      const keys = new Set<string>()
      if (text[i] === '}') { i++; return }
      for (;;) {
        ws()
        const key = string()
        if (keys.has(key)) throw new Error('duplicate')
        keys.add(key)
        ws(); i++ // colon, grammar checked above
        path.push(key); value(depth + 1); path.pop(); ws()
        if (text[i++] === '}') return
      }
    }
    if (first === '[') {
      i++; ws()
      if (text[i] === ']') { i++; return }
      for (;;) {
        path.push('[]'); value(depth + 1); path.pop(); ws()
        if (text[i++] === ']') return
      }
    }
    const start = i
    while (i < text.length && !',]} \n\r\t'.includes(text[i])) i++
    const token = text.slice(start, i)
    if (token === 'true' || token === 'false' || token === 'null') return
    // Display-only reading offsets are the sole signed/fractional request field.
    // Envelope IDs, selection revisions and all other numbers keep canonical integers.
    if (readingOffset && path.length === 3 && path[0] === 'params' && path[1] === 'position' && path[2] === 'offset') {
      const offset = Number(token)
      if (!Number.isFinite(offset) || Object.is(offset, -0) || Math.abs(offset) > 10_000_000) throw new Error('offset')
      return
    }
    if (!/^(0|[1-9][0-9]*)$/.test(token) || !Number.isSafeInteger(Number(token))) throw new Error('number')
  }
  try { value(0); return true } catch { return false }
}

function exactObject(value: unknown, keys: readonly string[]): value is Record<string, unknown> {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) return false
  const actual = Object.keys(value)
  return actual.length === keys.length && keys.every((key) => Object.hasOwn(value, key))
}

function familyList(value: unknown): value is string[] {
  return Array.isArray(value) && value.length > 0 && value.length <= HANDSHAKE_MAX_FAMILIES &&
    value.every((item) => typeof item === 'string' && item.length <= HANDSHAKE_MAX_FAMILY_LENGTH && /^[a-z][a-z0-9-]*$/.test(item)) &&
    new Set(value).size === value.length
}

function version(value: unknown): value is DesktopVersionOffer {
  if (!exactObject(value, ['major', 'minor', 'supported', 'required'])) return false
  if (typeof value.major !== 'number' || !Number.isSafeInteger(value.major) || value.major < 1 ||
      typeof value.minor !== 'number' || !Number.isSafeInteger(value.minor) || value.minor < 0 ||
      !familyList(value.supported) || !familyList(value.required)) return false
  return value.required.includes('control') && value.required.every((family) => (value.supported as string[]).includes(family))
}

/** Shared bounded JSON grammar: duplicate keys, depth and unsafe/noncanonical integers fail. */
export function parseDesktopJson(input: unknown, maxTextUnits = HANDSHAKE_MAX_TEXT_UNITS,
  numbers: 'integers' | 'reading-offset' = 'integers'): { ok: true; value: unknown } | { ok: false } {
  if (!Number.isSafeInteger(maxTextUnits) || maxTextUnits < 1 || maxTextUnits > 1024 * 1024
    || typeof input !== 'string' || input.length > maxTextUnits) return { ok: false }
  try {
    const value: unknown = JSON.parse(input)
    return checkTokens(input, numbers === 'reading-offset') ? { ok: true, value } : { ok: false }
  } catch { return { ok: false } }
}

/** Parse a complete primitive JSON string, rejecting duplicate and unknown fields. */
export function parseDesktopHello(input: unknown): HandshakeParseResult {
  const result = parseDesktopJson(input)
  if (!result.ok) return { ok: false, error: 'invalid-hello' }
  const parsed = result.value
  if (!exactObject(parsed, ['kind', 'bootstrap', 'versions']) ||
      parsed.kind !== 'desktop-hello' || parsed.bootstrap !== 1 || !Array.isArray(parsed.versions) ||
      parsed.versions.length === 0 || parsed.versions.length > HANDSHAKE_MAX_VERSIONS ||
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
