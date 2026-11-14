/** Display-only metadata. The caller verifies SDK user-entry and selection receipts. */
export const NATIVE_READING_METHODS = ['reading.get', 'reading.set'] as const
export type NativeReadingMethod = typeof NATIVE_READING_METHODS[number]
export const NATIVE_READING_LIMITS = Object.freeze({
  requestBytes: 32 * 1024, fileBytes: 1024 * 1024, records: 2000,
  pathUnits: 4096, entryUnits: 512, offsetPixels: 10_000_000
})
export interface NativeReadingTarget { cwd: string; sessionPath: string; selectionRevision: number }
export interface NativeReadingPosition { entryId: string | null; offset: number; follow: boolean; reference?: 'legacy-user-anchor-v1' }
export interface NativeReadingGetParams { target: NativeReadingTarget }
export interface NativeReadingSetParams extends NativeReadingGetParams { position: NativeReadingPosition }
export interface NativeReadingResponse { target: NativeReadingTarget; position: NativeReadingPosition | null }
export interface NativeReadingParameters {
  'reading.get': NativeReadingGetParams
  'reading.set': NativeReadingSetParams
}
export interface NativeReadingRecord { cwd: string; sessionPath: string; position: NativeReadingPosition }
export interface NativeReadingDocument { version: 1; records: NativeReadingRecord[] }

const fail = (): never => { throw new Error('Invalid native reading metadata') }
const fields = (v: unknown, keys: readonly string[]): v is Record<string, unknown> =>
  v !== null && typeof v === 'object' && !Array.isArray(v)
  && Object.keys(v).length === keys.length && keys.every(k => Object.hasOwn(v, k))
const text = (v: unknown, max: number): v is string =>
  typeof v === 'string' && v.length > 0 && v.length <= max && !/[\u0000-\u001f]/.test(v)
const path = (v: unknown): v is string => text(v, NATIVE_READING_LIMITS.pathUnits)
const target = (v: unknown): v is NativeReadingTarget =>
  fields(v, ['cwd', 'sessionPath', 'selectionRevision']) && path(v.cwd) && path(v.sessionPath)
  && typeof v.selectionRevision === 'number' && Number.isSafeInteger(v.selectionRevision) && v.selectionRevision > 0
const position = (v: unknown): v is NativeReadingPosition =>
  (fields(v, ['entryId', 'offset', 'follow']) || fields(v, ['entryId', 'offset', 'follow', 'reference']))
  && typeof v.follow === 'boolean'
  && (!Object.hasOwn(v, 'reference') || (!v.follow && v.reference === 'legacy-user-anchor-v1'))
  && (text(v.entryId, NATIVE_READING_LIMITS.entryUnits) || (v.follow && v.entryId === null))
  && typeof v.offset === 'number' && Number.isFinite(v.offset) && !Object.is(v.offset, -0)
  && Math.abs(v.offset) <= NATIVE_READING_LIMITS.offsetPixels

/** Raw JSON only: preserve duplicate decoded keys and numeric-token evidence.
 * Signed fractional pixels are supported; unsafe/underflowed numeric tokens fail.
 * This grammar is independent of the handshake's unsigned-integer-only grammar. */
export function parseNativeReadingJson(input: unknown, maxBytes: number): unknown {
  if (typeof input !== 'string' || input.length > maxBytes || new TextEncoder().encode(input).length > maxBytes) return fail()
  let parsed: unknown
  try { parsed = JSON.parse(input) } catch { return fail() }
  let i = 0
  let nodes = 0
  const ws = (): void => { while (' \t\r\n'.includes(input[i] ?? '\0')) i++ }
  const string = (): string => {
    const start = i++
    while (input[i] !== '"') { if (input[i] === '\\') i++; i++ }
    i++
    return JSON.parse(input.slice(start, i)) as string
  }
  const value = (depth: number): void => {
    if (depth > 8 || ++nodes > 30_000) return fail()
    ws()
    if (input[i] === '"') { string(); return }
    const object = input[i] === '{'
    if (object || input[i] === '[') {
      const end = object ? '}' : ']'
      i++; ws()
      if (input[i] === end) { i++; return }
      const keys = new Set<string>()
      for (;;) {
        ws()
        if (object) {
          const key = string()
          if (keys.has(key)) return fail()
          keys.add(key)
          ws(); i++
        }
        value(depth + 1); ws()
        if (input[i++] === end) return
      }
    }
    const start = i
    while (i < input.length && !',]} \t\r\n'.includes(input[i]!)) i++
    const token = input.slice(start, i)
    if (['null', 'true', 'false'].includes(token)) return
    // Require lossless canonical wire numbers, including fractional pixels.
    const number = Number(token)
    if (!Number.isFinite(number) || Math.abs(number) > Number.MAX_SAFE_INTEGER
      || JSON.stringify(number) !== token) return fail()
  }
  value(0)
  return parsed
}

export function parseNativeReadingParams<M extends NativeReadingMethod>(method: M, raw: unknown): NativeReadingParameters[M] {
  const p = parseNativeReadingJson(raw, NATIVE_READING_LIMITS.requestBytes)
  if ((method !== 'reading.get' && method !== 'reading.set')
    || !fields(p, method === 'reading.get' ? ['target'] : ['target', 'position'])
    || !target(p.target) || (method === 'reading.set' && !position(p.position))) return fail()
  return p as unknown as NativeReadingParameters[M]
}

export function parseNativeReadingDocument(raw: unknown): NativeReadingDocument {
  const p = parseNativeReadingJson(raw, NATIVE_READING_LIMITS.fileBytes)
  if (!fields(p, ['version', 'records']) || p.version !== 1 || !Array.isArray(p.records)
    || p.records.length > NATIVE_READING_LIMITS.records) return fail()
  const identities = new Set<string>()
  for (const r of p.records) {
    if (!fields(r, ['cwd', 'sessionPath', 'position']) || !path(r.cwd) || !path(r.sessionPath) || !position(r.position)) return fail()
    const key = JSON.stringify([r.cwd, r.sessionPath])
    if (identities.has(key)) return fail()
    identities.add(key)
  }
  return p as unknown as NativeReadingDocument
}
