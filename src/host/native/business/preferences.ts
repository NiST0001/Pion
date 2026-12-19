import { join } from 'node:path'
import { writeAtomicJson } from '../../../main/atomic-json-file'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { NativeDisplayResponse } from '../../../shared/native-display-settings'
import { isThemeId, type ThemeId } from '../../../shared/theme'
import type { NativeDisplaySettingsStore } from '../system/display-settings'
import { nativeBusinessPageBudget, publishNativeBusinessWrite, type NativeBusinessContext, type NativeBusinessDomain } from './types'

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
  tools?: import('./external-tools').ExternalTools
  display: Pick<NativeDisplaySettingsStore, 'read' | 'patchPreferences'>
  setTheme(themeId: ThemeId, guard: () => void): Promise<unknown>
  captureExisting(target: NativeConversationTarget, context: NativeBusinessContext): NativeSessionPreferencesLease | null
  readSessionName?(context: NativeBusinessContext): Promise<string | undefined>
  about: { version: string; sdkVersion: string; nodeVersion: string; profileDir: string; agentDir: string
    releaseNotes: readonly { version: string; date?: string; changes: readonly string[] }[] }
  diagnostics(context: NativeBusinessContext): unknown
  migration?: string | undefined
  readOnly?: boolean
}
const operations = ['read', 'theme.set', 'display.set', 'migration.set', 'tools.set', 'tools.check', 'session.read', 'session.set', 'about', 'about.page', 'diagnostics.read'] as const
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
  return { [key]: value }
}
export function createNativePreferencesDomain(ports: PreferencesPorts): NativeBusinessDomain {
  let migration = ports.migration
  return {
    domain: 'preferences', operations,
    async shutdown() { await ports.tools?.shutdown() },
    async execute(operation, raw, context) {
      context.assertCurrent()
      if (ports.readOnly && operation.endsWith('.set')) throw new Error('Read-only preferences')
      const args = object(raw), count = Object.keys(args).length
      if (count && !operation.endsWith('.set') && operation !== 'about.page' && operation !== 'tools.check') throw new Error('Invalid preferences operation')
      const session = operation === 'session.read' || operation === 'session.set'
      if (session && !context.target) throw new Error('Session target required')
      if (!session && operation !== 'diagnostics.read' && context.target) throw new Error('Global preferences target required')
      if (operation === 'tools.set' || operation === 'tools.check') {
        if (ports.readOnly || !ports.tools) throw new Error('外部工具设置不可用')
        if (operation === 'tools.check') return ports.tools.check(args.tool, args.path, context.assertCurrent)
        return ports.tools.save(args.paths, context.assertCurrent)
      }
      if (operation === 'migration.set') {
        if (count !== 1 || args.confirmed !== true || (migration !== 'ready' && migration !== 'failed')) {
          throw new Error('Profile migration requires confirmation and the default profile')
        }
        await writeAtomicJson(join(ports.about.profileDir, '.migrate-pion.json'), { confirmed: true }, context.assertCurrent)
        migration = 'pending'
        return { migration }
      }
      if (operation === 'read' || operation === 'theme.set' || operation === 'display.set') {
        if (operation === 'theme.set') {
          if (count !== 1 || !isThemeId(args.themeId)) throw new Error('Invalid theme')
          await ports.setTheme(args.themeId, context.assertCurrent)
          return publishNativeBusinessWrite(async () => {
            context.assertCurrent()
            return { display: await ports.display.read({}, context.assertCurrent) }
          })
        }
        if (operation === 'display.set' && (count !== 1 || !Object.hasOwn(args, 'patch'))) throw new Error('Invalid display patch')
        const display: NativeDisplayResponse = operation === 'display.set'
          ? await ports.display.patchPreferences(args.patch, context.assertCurrent)
          : await ports.display.read({}, context.assertCurrent)
        const tools = operation === 'read' && ports.tools ? await ports.tools.read() : undefined
        if (operation === 'read') context.assertCurrent()
        return { display, ...(tools && { tools }), ...(operation === 'read' && migration ? { migration } : {}) }
      }
      if (session) {
        if (operation === 'session.set' && (count !== 2 || typeof args.expectedBackendId !== 'string' || !args.expectedBackendId)) throw new Error('Invalid session owner')
        const patch = operation === 'session.set' ? parseNativeSessionPreferencesPatch(args.patch) : null
        const lease = ports.captureExisting(context.target!, context)
        if (!lease) {
          if (operation === 'session.set') throw new Error('Existing session required')
          const sessionName = context.target?.sessionPath ? await ports.readSessionName?.(context) : undefined
          context.assertCurrent()
          return { active: false, ...(sessionName && { sessionName }) }
        }
        if (patch) {
          if (lease.backendId !== args.expectedBackendId) throw new Error('Session backend changed')
          await lease.set(patch)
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
        if (count !== Number(operation === 'about.page') || typeof offset !== 'number' || !Number.isSafeInteger(offset) || offset < 0) throw new Error('Invalid release notes offset')
        const { releaseNotes, ...about } = ports.about
        if (offset > releaseNotes.length) throw new Error('Release notes offset outside history')
        // Keep whole notes in source order, within the actual G1 response frame.
        const notes: { version: string; date: string; changes: string[] }[] = []
        // Reserve the wider spelling of the last offset or the terminal null.
        const total = releaseNotes.length
        const admit = nativeBusinessPageBudget(context, 'preferences', operation, {
          ...about, releaseNotes: [], offset, total, nextOffset: String(total).length > 'null'.length ? total : null
        })
        for (let i = offset; i < releaseNotes.length; i++) {
          const note = releaseNotes[i]!
          const row = { ...note, date: note.date ?? '', changes: [...note.changes] }
          if (!admit(notes.length, row)) break
          notes.push(row)
        }
        return { ...about, releaseNotes: notes, offset, total, nextOffset: offset + notes.length < total ? offset + notes.length : null }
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
