import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { NativeDisplayResponse } from '../../../shared/native-display-settings'
import { isThemeId, type ThemeId } from '../../../shared/theme'
import { parseNativeDisplayPreferencesPatch, type NativeDisplaySettingsStore } from '../system/display-settings'
import { nativeBusinessPageFits, publishNativeBusinessWrite, type NativeBusinessContext, type NativeBusinessDomain } from './types'

export interface NativeSessionPreferences {
  active: boolean
  backendId?: string
  autoCompaction?: boolean
  autoRetry?: boolean
  steeringMode?: 'all' | 'one-at-a-time'
  followUpMode?: 'all' | 'one-at-a-time'
  sessionName?: string
  sessionId?: string
  sessionFile?: string
  messageCount?: number
  model?: { provider: string; id: string }
}
export type NativeSessionPreferencesPatch = Partial<Pick<NativeSessionPreferences, 'autoCompaction' | 'autoRetry' | 'steeringMode' | 'followUpMode'>>
export interface NativeSessionPreferencesLease {
  backendId: string
  assertCurrent(): void
  read(): Promise<NativeSessionPreferences>
  set(patch: NativeSessionPreferencesPatch): Promise<void>
}
interface PreferencesPorts {
  display: Pick<NativeDisplaySettingsStore, 'read' | 'patchPreferences'>
  setTheme(themeId: ThemeId, guard: () => void): Promise<unknown>
  captureExisting(target: NativeConversationTarget, context: NativeBusinessContext): NativeSessionPreferencesLease | null
  about: { version: string; sdkVersion: string; nodeVersion: string; profileDir: string; agentDir: string
    releaseNotes: readonly { version: string; date?: string; changes: readonly string[] }[] }
  diagnostics(context: NativeBusinessContext): unknown
  readOnly?: boolean
}
const operations = ['read', 'theme.set', 'display.set', 'session.read', 'session.set', 'about', 'about.page', 'diagnostics.read'] as const
const object = (raw: unknown): Record<string, unknown> => {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Invalid preferences arguments')
  return raw as Record<string, unknown>
}
export function parseNativeSessionPreferencesPatch(raw: unknown): NativeSessionPreferencesPatch {
  const patch = object(raw), keys = Object.keys(patch)
  if (keys.length !== 1) throw new Error('Exactly one session preference required')
  const key = keys[0]!, value = patch[key]
  if (key === 'autoCompaction' || key === 'autoRetry') {
    if (typeof value !== 'boolean') throw new Error('Invalid session boolean')
  } else if (key === 'steeringMode' || key === 'followUpMode') {
    if (value !== 'all' && value !== 'one-at-a-time') throw new Error('Invalid session mode')
  } else throw new Error('Unsupported session preference')
  return { ...patch }
}
export function createNativePreferencesDomain(ports: PreferencesPorts): NativeBusinessDomain {
  return {
    domain: 'preferences', operations,
    parse(operation, raw) {
      const args = object(raw), keys = Object.keys(args)
      if (operation === 'theme.set') {
        if (keys.length !== 1 || !isThemeId(args.themeId)) throw new Error('Invalid theme')
        return { themeId: args.themeId }
      }
      if (operation === 'display.set') {
        if (keys.length !== 1 || !Object.hasOwn(args, 'patch')) throw new Error('Invalid display patch')
        return { patch: parseNativeDisplayPreferencesPatch(args.patch) }
      }
      if (operation === 'session.set') {
        if (keys.length !== 2 || typeof args.expectedBackendId !== 'string' || !args.expectedBackendId) throw new Error('Invalid session owner')
        return { expectedBackendId: args.expectedBackendId, patch: parseNativeSessionPreferencesPatch(args.patch) }
      }
      if (operation === 'about.page') {
        if (keys.length !== 1 || !Number.isSafeInteger(args.offset) || (args.offset as number) < 0) throw new Error('Invalid release notes offset')
        return { offset: args.offset as number }
      }
      if (!(operations as readonly string[]).includes(operation) || keys.length) throw new Error('Invalid preferences operation')
      return {}
    },
    async execute(operation, raw, context) {
      context.assertCurrent()
      if (ports.readOnly && operation.endsWith('.set')) throw new Error('Read-only preferences')
      const args = raw as { themeId: ThemeId; patch: NativeSessionPreferencesPatch; expectedBackendId: string; offset: number }
      const session = operation.startsWith('session.')
      if (session && !context.target) throw new Error('Session target required')
      if (!session && operation !== 'diagnostics.read' && context.target) throw new Error('Global preferences target required')
      if (operation === 'read' || operation === 'theme.set' || operation === 'display.set') {
        if (operation === 'theme.set') {
          await ports.setTheme(args.themeId, context.assertCurrent)
          return publishNativeBusinessWrite(async () => {
            context.assertCurrent()
            return { display: await ports.display.read(JSON.stringify({}), context.assertCurrent) }
          })
        }
        const display: NativeDisplayResponse = operation === 'display.set'
          ? await ports.display.patchPreferences(args.patch, context.assertCurrent)
          : await ports.display.read(JSON.stringify({}), context.assertCurrent)
        if (operation === 'read') context.assertCurrent()
        return { display }
      }
      if (session) {
        const lease = ports.captureExisting(context.target!, context)
        if (!lease) {
          if (operation === 'session.set') throw new Error('Existing session required')
          return { active: false }
        }
        if (operation === 'session.set') {
          if (lease.backendId !== args.expectedBackendId) throw new Error('Session backend changed')
          await lease.set(args.patch)
          return publishNativeBusinessWrite(async () => {
            context.assertCurrent(); lease.assertCurrent()
            const result = await lease.read(); context.assertCurrent(); lease.assertCurrent()
            return result
          })
        }
        const result = await lease.read(); context.assertCurrent(); lease.assertCurrent()
        return result
      }
      if (operation === 'about' || operation === 'about.page') {
        const offset = operation === 'about.page' ? args.offset : 0
        const { releaseNotes, ...about } = ports.about
        if (offset > releaseNotes.length) throw new Error('Release notes offset outside history')
        // Keep whole notes in source order, within the actual G1 response frame.
        const notes: { version: string; date: string; changes: string[] }[] = []
        const result = () => ({ ...about, releaseNotes: notes, offset, total: releaseNotes.length,
          nextOffset: offset + notes.length < releaseNotes.length ? offset + notes.length : null })
        for (const note of releaseNotes.slice(offset)) {
          notes.push({ ...note, date: note.date ?? '', changes: [...note.changes] })
          if (!nativeBusinessPageFits(context, 'preferences', operation, result())) {
            notes.pop()
            if (!notes.length) throw new Error('Release note exceeds G1 frame')
            break
          }
        }
        if (!nativeBusinessPageFits(context, 'preferences', operation, result())) throw new Error('About metadata exceeds G1 frame')
        return result()
      }
      if (operation === 'diagnostics.read') {
        const result = ports.diagnostics(context)
        const lease = context.target ? ports.captureExisting(context.target, context) : null
        const snapshot = lease ? await lease.read() : undefined
        context.assertCurrent(); lease?.assertCurrent()
        return { categories: result, ...(snapshot ? { session: snapshot } : {}) }
      }
      throw new Error('Unsupported preferences operation')
    }
  }
}
