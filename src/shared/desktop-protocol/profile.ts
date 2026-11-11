import { isThemeId } from '../theme'
import { validateQuestionSettings } from '../question-settings'
import { parseDesktopJson } from './handshake'

/** Initial explicit family; Agent/auth/tools and arbitrary method dispatch are absent. */
export const PROFILE_METHODS = ['control.status', 'theme.get', 'theme.set', 'questions.get', 'questions.set'] as const
export type ProfileMethod = typeof PROFILE_METHODS[number]
export interface ProfileRequest { kind: 'request'; id: number; method: ProfileMethod; params: unknown }
export const PROFILE_HELLO = JSON.stringify({ kind: 'desktop-hello', bootstrap: 1,
  versions: [{ major: 1, minor: 0, supported: ['control', 'profile-settings'], required: ['control', 'profile-settings'] }] })

const fields = (value: unknown, keys: string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key))

export function parseProfileRequest(text: string): ProfileRequest {
  const result = parseDesktopJson(text)
  const value = result.ok ? result.value : undefined
  if (!fields(value, ['kind', 'id', 'method', 'params']) || value.kind !== 'request'
    || typeof value.id !== 'number' || !Number.isSafeInteger(value.id) || value.id < 1
    || !PROFILE_METHODS.includes(value.method as ProfileMethod)) throw new Error('Invalid desktop request')
  if (value.method === 'theme.set') {
    if (!isThemeId(value.params)) throw new Error('Invalid desktop theme')
  } else if (value.method === 'questions.set') {
    validateQuestionSettings(value.params)
  } else if (value.params !== null) throw new Error('Invalid desktop request parameters')
  return value as unknown as ProfileRequest
}

export function isProfileAccept(text: string): boolean {
  const result = parseDesktopJson(text)
  const value = result.ok ? result.value : undefined
  return fields(value, ['kind', 'major', 'minor', 'families']) && value.kind === 'desktop-accept'
    && value.major === 1 && value.minor === 0 && Array.isArray(value.families)
    && value.families.length === 2 && value.families[0] === 'control' && value.families[1] === 'profile-settings'
}

export function isDesktopShutdown(text: string): boolean {
  const result = parseDesktopJson(text)
  return result.ok && fields(result.value, ['kind']) && result.value.kind === 'shutdown'
}
