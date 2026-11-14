import { parseDesktopJson } from './handshake'
export type { NativeDisplayResponse } from '../native-display-settings'
export type NativeDisplayReadParams = Record<string, never>
export type NativeDisplayCollectionsParams = { kind: 'snapshot' } | { kind: 'favorites' | 'sort'; snapshotId: string; offset: number; limit: number }
export function parseNativeDisplayCollectionsParams(raw: unknown): NativeDisplayCollectionsParams {
  if (typeof raw !== 'string') throw new Error('Invalid display.collections parameters')
  const parsed = parseDesktopJson(raw, 32 * 1024)
  const v = parsed.ok ? parsed.value : undefined
  if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('Invalid display.collections parameters')
  const p = v as Record<string, unknown>, keys = Object.keys(p)
  if (p.kind === 'snapshot' && keys.length === 1) return { kind: 'snapshot' }
  if ((p.kind === 'favorites' || p.kind === 'sort') && keys.length === 4 && keys.every(k => ['kind', 'snapshotId', 'offset', 'limit'].includes(k))
    && typeof p.snapshotId === 'string' && /^[0-9a-f-]{36}$/.test(p.snapshotId)
    && Number.isSafeInteger(p.offset) && (p.offset as number) >= 0 && Number.isSafeInteger(p.limit) && (p.limit as number) >= 1 && (p.limit as number) <= 64) return p as unknown as NativeDisplayCollectionsParams
  throw new Error('Invalid display.collections parameters')
}
/** Raw JSON is required so duplicate keys and extra parameters remain observable. */
export function parseNativeDisplayReadParams(raw: unknown): NativeDisplayReadParams {
  if (typeof raw !== 'string') throw new Error('Invalid display.read parameters')
  const parsed = parseDesktopJson(raw, 32 * 1024)
  const value = parsed.ok ? parsed.value : undefined
  if (!value || typeof value !== 'object' || Array.isArray(value) || Object.keys(value).length !== 0) throw new Error('Invalid display.read parameters')
  return value as NativeDisplayReadParams
}
