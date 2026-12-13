import { parseDesktopDocument, parseDesktopJson } from './handshake'

/** Display-only metadata. The caller verifies SDK user-entry and selection receipts. */
export const NATIVE_READING_METHODS = ['reading.get', 'reading.set'] as const
export type NativeReadingMethod = typeof NATIVE_READING_METHODS[number]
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
  && keys.every(k => Object.hasOwn(v, k))
const text = (v: unknown): v is string => typeof v === 'string' && v.length > 0
const path = (v: unknown): v is string => text(v) && !v.includes('\0')
const target = (v: unknown): v is NativeReadingTarget =>
  fields(v, ['cwd', 'sessionPath', 'selectionRevision']) && path(v.cwd) && path(v.sessionPath)
  && typeof v.selectionRevision === 'number' && Number.isSafeInteger(v.selectionRevision) && v.selectionRevision > 0
const position = (v: unknown): v is NativeReadingPosition =>
  fields(v, ['entryId', 'offset', 'follow'])
  && typeof v.follow === 'boolean'
  && (!Object.hasOwn(v, 'reference') || (!v.follow && v.reference === 'legacy-user-anchor-v1'))
  && (text(v.entryId) || (v.follow && v.entryId === null))
  && typeof v.offset === 'number' && Math.abs(v.offset) <= Number.MAX_SAFE_INTEGER && !Object.is(v.offset, -0)

// The stored format uses lossless canonical numbers, including fractional pixels.
const readingTokens = () => ({
  number: (_path: readonly string[], value: number, token: string) =>
    Math.abs(value) <= Number.MAX_SAFE_INTEGER && JSON.stringify(value) === token
})

export function parseNativeReadingJson(input: unknown): unknown {
  const parsed = parseDesktopDocument(input, readingTokens)
  return parsed.ok ? parsed.value : fail()
}

export function parseNativeReadingParams<M extends NativeReadingMethod>(method: M, raw: unknown): NativeReadingParameters[M] {
  const parsed = parseDesktopJson(raw, undefined, readingTokens)
  return validateNativeReadingParams(method, parsed.ok ? parsed.value : undefined)
}

export function validateNativeReadingParams<M extends NativeReadingMethod>(method: M, p: unknown): NativeReadingParameters[M] {
  if ((method !== 'reading.get' && method !== 'reading.set')
    || !fields(p, method === 'reading.get' ? ['target'] : ['target', 'position'])
    || !target(p.target) || (method === 'reading.set' && !position(p.position))) return fail()
  const { cwd, sessionPath, selectionRevision } = p.target
  return { target: { cwd, sessionPath, selectionRevision },
    ...(method === 'reading.set' && { position: readingPosition(p.position as NativeReadingPosition) }) } as NativeReadingParameters[M]
}

/** Persist unknown local fields, but only transfer the actual reading coordinates. */
export function readingPosition({ entryId, offset, follow, reference }: NativeReadingPosition): NativeReadingPosition {
  return { entryId, offset, follow, ...(reference && { reference }) }
}

export function parseNativeReadingDocument(raw: unknown): NativeReadingDocument {
  const p = parseNativeReadingJson(raw)
  if (!fields(p, ['version', 'records']) || p.version !== 1 || !Array.isArray(p.records)) return fail()
  const identities = new Set<string>()
  for (const r of p.records) {
    if (!fields(r, ['cwd', 'sessionPath', 'position']) || !path(r.cwd) || !path(r.sessionPath) || !position(r.position)) return fail()
    const key = JSON.stringify([r.cwd, r.sessionPath])
    if (identities.has(key)) return fail()
    identities.add(key)
  }
  return p as unknown as NativeReadingDocument
}
