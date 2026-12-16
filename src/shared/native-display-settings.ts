import { isThemeId, type ThemeId } from './theme'
import { DOCK_PANELS, normalizeDockLayout, type DockLayout, type DockPanel } from './native-layout-migration'
import type { RendererMigrationSnapshot } from './native-data-migration'
import { parseNativeReadingDocument, parseNativeReadingJson, type NativeReadingDocument } from './desktop-protocol/native-reading'

export type NativeDisplayUnsupported = 'layout-metadata-only' | 'legacy-reading-reference' | 'legacy-preference'
export interface NativeDisplayPreferences {
  showDuration?: boolean; showCost?: boolean; historyNavGap?: number; historyNavMaxVisible?: number
  sessionPreviewDensity?: 'compact' | 'comfortable' | 'detailed'
  newSessionPosition?: 'top' | 'bottom'
}
const preferenceKeys = ['showDuration', 'showCost', 'historyNavGap', 'historyNavMaxVisible', 'sessionPreviewDensity', 'newSessionPosition'] as const

/** Native edits stay separate from the immutable renderer import. Unknown stored
 * extension fields are retained privately and omitted from the display response. */
export function parseNativeDisplayPreferencesOverride(raw: unknown): NativeDisplayPreferences {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Invalid native preferences')
  const value = raw as Record<string, unknown>, preferences: NativeDisplayPreferences = {}
  for (const key of preferenceKeys) {
    if (!Object.hasOwn(value, key)) continue
    const field = value[key]
    const valid = key === 'showDuration' || key === 'showCost' ? typeof field === 'boolean'
      : key === 'historyNavGap' ? typeof field === 'number' && Number.isFinite(field) && field >= 1 && field <= 16
      : key === 'historyNavMaxVisible' ? typeof field === 'number' && Number.isInteger(field) && field >= 8 && field <= 120
      : key === 'newSessionPosition' ? field === 'top' || field === 'bottom'
      : typeof field === 'string' && ['compact', 'comfortable', 'detailed'].includes(field)
    if (!valid) throw new Error('Invalid display preference field')
    Object.assign(preferences, { [key]: field })
  }
  return preferences
}
export interface NativeDisplayDocument {
  version: 1
  legacyOrigin: string
  sourceSnapshot: RendererMigrationSnapshot
  themeId: ThemeId | null
  visibility: Partial<Record<DockPanel, boolean>>
  /** Migrated v3 metadata; user edits are stored separately from the import. */
  layout: DockLayout | null
  preferences: NativeDisplayPreferences
  favorites: string[]
  sort: Array<{ key: string; order: string[] | Record<string, string[]> }>
  reading: number
  unsupported: NativeDisplayUnsupported[]
  [key: string]: unknown
}
export interface NativeDisplayResponse {
  version: 1; state: 'absent' | 'ready'; themeId: ThemeId | null
  visibility: Partial<Record<DockPanel, boolean>>; layout: DockLayout | null; preferences: NativeDisplayPreferences
  preserved: { favorites: number; sort: number; reading: number; unsupported: NativeDisplayUnsupported[] }
}
const fail = (): never => { throw new Error('Invalid native display metadata') }
const object = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const strings = (v: unknown): v is string[] => Array.isArray(v) && v.every(s => typeof s === 'string' && s.length > 0 && !/[\u0000-\u001f]/.test(s))
const plainJson = (raw: string): unknown => JSON.parse(raw)
const readingPrefix = 'pion:conversation-reading-v1:'

/** Pure preflight. Original keys, values, origin, extension fields remain in sourceSnapshot.
 * Legacy reading offsets use historyAnchor (38% of the unobscured viewport, capped at
 * 260 CSS pixels). Preserve the reference and signed offset until the native
 * viewport and its unobscured geometry are measured during restoration.
 */
export function projectRendererDisplay(snapshot: RendererMigrationSnapshot): { display: NativeDisplayDocument; reading: NativeReadingDocument } {
  if (!object(snapshot) || snapshot.version !== 1 || typeof snapshot.origin !== 'string' || !snapshot.origin || !Array.isArray(snapshot.entries)) return fail()
  const display: NativeDisplayDocument = { version: 1, legacyOrigin: snapshot.origin, sourceSnapshot: snapshot,
    themeId: null, visibility: {}, layout: null, preferences: {}, favorites: [], sort: [], reading: 0, unsupported: [] }
  const reading: NativeReadingDocument = { version: 1, records: [] }
  const seen = new Set<string>(), identities = new Set<string>()
  let layoutVersion = 0
  const unsupported = (value: NativeDisplayUnsupported) => { if (!display.unsupported.includes(value)) display.unsupported.push(value) }
  for (const entry of snapshot.entries) {
    if (!object(entry) || typeof entry.key !== 'string' || !entry.key || seen.has(entry.key) || typeof entry.value !== 'string'
      || !Number.isSafeInteger(entry.version) || !['layout', 'visibility', 'reading', 'favorites', 'sort', 'display'].includes(entry.kind)) return fail()
    seen.add(entry.key)
    if (entry.kind === 'layout') {
      if (![1, 2, 3].includes(entry.version) || entry.key !== `pion:dock-layout-v${entry.version}`) return fail()
      const parsed = plainJson(entry.value)
      if (!object(parsed) || (parsed.version ?? 1) !== entry.version) return fail()
      const layout = normalizeDockLayout(parsed) // Validate every old tree, including lower-priority entries.
      if (entry.version > layoutVersion) { display.layout = layout; layoutVersion = entry.version }
      unsupported('layout-metadata-only')
      continue
    }
    if (entry.version !== 1) return fail()
    if (entry.kind === 'reading') {
      if (!entry.key.startsWith(readingPrefix)) return fail()
      const suffix = entry.key.slice(readingPrefix.length), target: unknown = plainJson(suffix)
      if (!Array.isArray(target) || target.length !== 2 || !strings(target) || JSON.stringify(target) !== suffix) return fail()
      if (identities.has(suffix)) return fail()
      identities.add(suffix)
      const position = parseNativeReadingJson(entry.value)
      if (!object(position) || position.version !== 1 || typeof position.end !== 'boolean' || typeof position.offset !== 'number'
        || !Number.isFinite(position.offset) || Object.is(position.offset, -0)
        || Object.keys(position).some(key => !['version', 'end', 'entryId', 'offset'].includes(key))) return fail()
      // Reuse the actual native target/position field limits, including entry-ID validation.
      const candidate = { cwd: target[0], sessionPath: target[1], position: {
        follow: position.end, entryId: position.end ? null : position.entryId, offset: position.end ? 0 : position.offset,
        ...(position.end ? {} : { reference: 'legacy-user-anchor-v1' as const }) } }
      parseNativeReadingDocument(JSON.stringify({ version: 1, records: [candidate] }))
      display.reading++
      reading.records.push(candidate as NativeReadingDocument['records'][number])
      continue
    }
    if (entry.kind === 'visibility') {
      if (entry.key !== 'pion:dock-visibility-v1') return fail()
      const value = plainJson(entry.value)
      if (!object(value)) return fail()
      for (const panel of DOCK_PANELS) if (Object.hasOwn(value, panel)) {
        if (typeof value[panel] !== 'boolean' || (panel === 'chat' && value[panel] === false)) return fail()
        display.visibility[panel] = value[panel]
      }
      continue
    }
    if (entry.kind === 'favorites') {
      if (entry.key !== 'pion:session-favorites-v1') return fail()
      const value = plainJson(entry.value)
      if (!strings(value)) return fail()
      display.favorites = value
      continue
    }
    if (entry.kind === 'sort') {
      const order = plainJson(entry.value)
      if (entry.key === 'pion:session-order-v2') {
        if (!object(order) || !Object.values(order).every(strings)) return fail()
        display.sort.push({ key: entry.key, order: order as Record<string, string[]> })
      } else if (entry.key.startsWith('pion:sidebar-order:') && strings(order)) display.sort.push({ key: entry.key, order })
      else return fail()
      continue
    }
    switch (entry.key) {
      case 'pion:theme': if (!isThemeId(entry.value)) return fail(); display.themeId = entry.value; break
      case 'pion:metrics:show-duration': case 'pion:metrics:show-cost':
        if (!['true', 'false'].includes(entry.value)) return fail()
        display.preferences[entry.key.endsWith('duration') ? 'showDuration' : 'showCost'] = entry.value === 'true'; break
      case 'pion:history-nav-gap': {
        const value = Number(entry.value)
        if (!entry.value.trim() || !Number.isFinite(value) || value < 1 || value > 16) return fail()
        display.preferences.historyNavGap = value; break
      }
      case 'pion:history-nav-max-visible': {
        const value = Number(entry.value)
        if (!entry.value.trim() || !Number.isInteger(value) || value < 8 || value > 120) return fail()
        display.preferences.historyNavMaxVisible = value; break
      }
      case 'pion:session-preview-density':
        if (!['compact', 'comfortable', 'detailed'].includes(entry.value)) return fail()
        display.preferences.sessionPreviewDensity = entry.value as NativeDisplayPreferences['sessionPreviewDensity']; break
      default: unsupported('legacy-preference')
    }
  }
  // Validate the complete file representation, never truncate records to fit.
  parseNativeReadingDocument(JSON.stringify(reading) + '\n')
  return { display, reading }
}

export type NativeDockEdit = { layout: DockLayout; visibility: Record<DockPanel, boolean> }
export function parseNativeDockEdit(value: unknown): NativeDockEdit {
  if (!object(value) || Object.keys(value).length !== 2 || !object(value.layout) || value.layout.version !== 3) return fail()
  const visibility = value.visibility
  if (!object(visibility) || Object.keys(visibility).length !== DOCK_PANELS.length
    || !DOCK_PANELS.every(panel => typeof visibility[panel] === 'boolean') || visibility.chat !== true) return fail()
  return { layout: normalizeDockLayout(value.layout), visibility: visibility as NativeDockEdit['visibility'] }
}

/** Known fields are checked against the retained source. Extensions stay private and unmodified. */
export function parseNativeDisplayDocument(raw: string): NativeDisplayDocument {
  const value: unknown = JSON.parse(raw)
  if (!object(value) || value.version !== 1 || !object(value.sourceSnapshot)) return fail()
  const { display, reading } = projectRendererDisplay(value.sourceSnapshot as unknown as RendererMigrationSnapshot)
  for (const key of ['legacyOrigin', 'themeId', 'visibility', 'layout', 'preferences', 'favorites', 'sort', 'reading', 'unsupported'] as const) {
    // Older v1 snapshots described these records as unsupported. Keep those
    // immutable documents readable while the original source remains intact.
    const actual = key === 'unsupported' && Array.isArray(value[key])
      && value[key].filter(item => item === 'legacy-reading-reference').length === 1
      && reading.records.some(record => record.position.reference === 'legacy-user-anchor-v1')
      ? value[key].filter(item => item !== 'legacy-reading-reference') : value[key]
    if (JSON.stringify(actual) !== JSON.stringify(display[key])) return fail()
  }
  if (Object.hasOwn(value, 'nativeDockV1')) parseNativeDockEdit(value.nativeDockV1)
  if (Object.hasOwn(value, 'nativePreferencesV1')) parseNativeDisplayPreferencesOverride(value.nativePreferencesV1)
  return value as NativeDisplayDocument
}

export function nativeDisplayResponse(document?: NativeDisplayDocument): NativeDisplayResponse {
  const response: NativeDisplayResponse = document ? { version: 1, state: 'ready', themeId: document.themeId,
    visibility: { ...document.visibility }, layout: document.layout, preferences: { ...document.preferences },
    preserved: { favorites: document.favorites.length, sort: document.sort.length, reading: document.reading, unsupported: [...document.unsupported] } }
    : { version: 1, state: 'absent', themeId: null, visibility: {}, layout: null, preferences: {},
      preserved: { favorites: 0, sort: 0, reading: 0, unsupported: [] } }
  if (document && Object.hasOwn(document, 'nativeDockV1')) Object.assign(response, parseNativeDockEdit(document.nativeDockV1))
  if (document && Object.hasOwn(document, 'nativePreferencesV1')) {
    Object.assign(response.preferences, parseNativeDisplayPreferencesOverride(document.nativePreferencesV1))
  }
  return structuredClone(response)
}
