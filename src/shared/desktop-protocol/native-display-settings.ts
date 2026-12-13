import { isAbsolute, resolve } from 'node:path'
import { parseDesktopJson } from './handshake'
export type { NativeDisplayResponse } from '../native-display-settings'
export type NativeDisplayReadParams = Record<string, never>
export type NativeDisplayCollectionsParams = { kind: 'snapshot' }
  | { kind: 'favorites' | 'sort'; snapshotId: string; offset: number; limit: number }
  | { kind: 'favorite-snapshot'; cwd: string }
  | { kind: 'favorite-paths'; cwd: string; snapshotId: string; offset: number; limit: number }
export type NativeDisplayFavoriteTarget = { cwd: string; sessionPath: string }
export type NativeDisplayFavoriteSetParams = NativeDisplayFavoriteTarget & { snapshotId: string; favorite: boolean }
const snapshotId = (value: unknown): value is string => typeof value === 'string' && /^[0-9a-f-]{36}$/.test(value)
export const isNativeDisplayPath = (value: unknown): value is string => typeof value === 'string'
  && !/[\u0000-\u001f]/.test(value) && isAbsolute(value) && resolve(value) === value

export function parseNativeDisplayFavoriteSetParams(raw: unknown): NativeDisplayFavoriteSetParams {
  const parsed = parseDesktopJson(raw)
  return validateNativeDisplayFavoriteSetParams(parsed.ok ? parsed.value : undefined)
}
export function validateNativeDisplayFavoriteSetParams(v: unknown): NativeDisplayFavoriteSetParams {
  if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('Invalid display.favorite.set parameters')
  const p = v as Record<string, unknown>
  if (Object.keys(p).length !== 4 || !snapshotId(p.snapshotId) || !isNativeDisplayPath(p.cwd)
    || !isNativeDisplayPath(p.sessionPath) || typeof p.favorite !== 'boolean') throw new Error('Invalid display.favorite.set parameters')
  return { snapshotId: p.snapshotId, cwd: p.cwd, sessionPath: p.sessionPath, favorite: p.favorite }
}
export function parseNativeDisplayCollectionsParams(raw: unknown): NativeDisplayCollectionsParams {
  const parsed = parseDesktopJson(raw)
  return validateNativeDisplayCollectionsParams(parsed.ok ? parsed.value : undefined)
}
export function validateNativeDisplayCollectionsParams(v: unknown): NativeDisplayCollectionsParams {
  if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('Invalid display.collections parameters')
  const p = v as Record<string, unknown>, keys = Object.keys(p)
  if (p.kind === 'snapshot' && keys.length === 1) return { kind: 'snapshot' }
  if (p.kind === 'favorite-snapshot' && keys.length === 2 && isNativeDisplayPath(p.cwd)) return { kind: p.kind, cwd: p.cwd }
  if (((p.kind === 'favorites' || p.kind === 'sort') && keys.length === 4
      || p.kind === 'favorite-paths' && keys.length === 5 && isNativeDisplayPath(p.cwd))
    && snapshotId(p.snapshotId)
    && Number.isSafeInteger(p.offset) && (p.offset as number) >= 0 && Number.isSafeInteger(p.limit) && (p.limit as number) >= 1) return p as unknown as NativeDisplayCollectionsParams
  throw new Error('Invalid display.collections parameters')
}
/** Raw JSON is required so duplicate keys and extra parameters remain observable. */
export function parseNativeDisplayReadParams(raw: unknown): NativeDisplayReadParams {
  const parsed = parseDesktopJson(raw)
  return validateNativeDisplayReadParams(parsed.ok ? parsed.value : undefined)
}
export function validateNativeDisplayReadParams(value: unknown): NativeDisplayReadParams {
  if (!value || typeof value !== 'object' || Array.isArray(value) || Object.keys(value).length !== 0) throw new Error('Invalid display.read parameters')
  return value as NativeDisplayReadParams
}
