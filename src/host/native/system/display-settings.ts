import * as fs from 'node:fs/promises'
import { readFileSync } from 'node:fs'
import { settleJsonQueue, writeAtomicJson } from '../../../main/atomic-json-file'
import { sessionDiscoveryDirectory, sessionDiscoveryHeader } from '../../../main/agent/session-discovery'
import { dirname, isAbsolute } from 'node:path'
import { randomUUID } from 'node:crypto'
import type { ThemeId } from '../../../shared/theme'
import { isDeepStrictEqual } from 'node:util'
import { parseNativeDockEdit, parseNativeDisplayDocument, projectRendererDisplay, nativeDisplayResponse, type NativeDisplayResponse } from '../../../shared/native-display-settings'
import { isNativeDisplayPath, validateNativeDisplayReadParams, validateNativeDisplayCollectionsParams, validateNativeDisplayFavoriteSetParams,
  type NativeDisplayFavoriteTarget } from '../../../shared/desktop-protocol/native-display-settings'
import type { NativeDisplayDocument, NativeDisplayPreferences } from '../../../shared/native-display-settings'

function parseNativeDisplayPreferencesPatch(raw: unknown): NativeDisplayPreferences {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Invalid display preferences')
  const patch = { ...raw } as Record<string, unknown>
  if (!Object.keys(patch).length) throw new Error('Empty display preferences patch')
  for (const [key, value] of Object.entries(patch)) {
    const valid = key === 'showDuration' || key === 'showCost' ? typeof value === 'boolean'
      : key === 'historyNavGap' ? typeof value === 'number' && Number.isFinite(value) && value >= 1 && value <= 16
      : key === 'historyNavMaxVisible' ? typeof value === 'number' && Number.isInteger(value) && value >= 8 && value <= 120
      : key === 'sessionPreviewDensity' && ['compact', 'comfortable', 'detailed'].includes(value as string)
    if (!valid) throw new Error('Invalid display preference field')
  }
  return patch as NativeDisplayPreferences
}
const preferenceKeys = ['showDuration', 'showCost', 'historyNavGap', 'historyNavMaxVisible', 'sessionPreviewDensity'] as const
function storedPreferences(document: NativeDisplayDocument): Record<string, unknown> {
  if (!Object.hasOwn(document, 'nativePreferencesV1')) return {}
  const raw = document.nativePreferencesV1
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Invalid native preferences')
  return raw as Record<string, unknown>
}
function preferenceResponse(response: NativeDisplayResponse, document?: NativeDisplayDocument): NativeDisplayResponse {
  if (!document) return response
  const stored = storedPreferences(document)
  const known = Object.fromEntries(preferenceKeys.filter(key => Object.hasOwn(stored, key)).map(key => [key, stored[key]]))
  return { ...response, preferences: { ...response.preferences,
    ...(Object.keys(known).length ? parseNativeDisplayPreferencesPatch(known) : {}) } }
}

function assertDisplaySource(file: string, expected: string | undefined): void {
  let actual: string | undefined
  try { actual = readFileSync(file, 'utf8') } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
  }
  if (actual !== expected) throw new Error('Display file changed; reload before saving')
}
/** A favorite changes only this row. Read its header, not every transcript in the bucket. */
export async function verifyNativeDisplayFavoriteTarget(agentDir: string, { cwd, sessionPath }: NativeDisplayFavoriteTarget): Promise<void> {
  if (dirname(sessionPath) !== sessionDiscoveryDirectory(cwd, agentDir) || !sessionPath.endsWith('.jsonl')
    || await fs.realpath(cwd) !== cwd || await fs.realpath(sessionPath) !== sessionPath) {
    throw new Error('Favorite target is no longer a canonical session')
  }
  const file = await fs.open(sessionPath, 'r')
  try {
    for await (const line of file.readLines({ autoClose: false })) {
      if (!line.trim()) continue
      if (sessionDiscoveryHeader(JSON.parse(line)).projectCwd === cwd) return
      break
    }
    throw new Error('Favorite session header changed')
  } finally { await file.close() }
}

type FavoriteOverride = NativeDisplayFavoriteTarget & { favorite: boolean }
const favoriteKey = ({ cwd, sessionPath }: NativeDisplayFavoriteTarget) => JSON.stringify([cwd, sessionPath])
function favoriteOverrides(document?: NativeDisplayDocument): Map<string, FavoriteOverride> {
  const map = new Map<string, FavoriteOverride>()
  if (!document || !Object.hasOwn(document, 'nativeFavoritesV1')) return map
  const records = document.nativeFavoritesV1
  if (!Array.isArray(records)) throw new Error('Invalid native favorites')
  for (const record of records) {
    if (!record || typeof record !== 'object' || Array.isArray(record) || Object.keys(record).length !== 3
      || !isNativeDisplayPath(record.cwd) || !isNativeDisplayPath(record.sessionPath) || typeof record.favorite !== 'boolean') {
      throw new Error('Invalid native favorite record')
    }
    const key = favoriteKey(record)
    if (map.has(key)) throw new Error('Duplicate native favorite target')
    map.set(key, record)
  }
  return map
}

/** Lazy profile-owned metadata; only an explicit, verified favorite intent writes. */
export class NativeDisplaySettingsStore {
  private retired = false
  private snapshot: { id: string; display: NativeDisplayResponse; favorites: string[]; sort: NativeDisplayDocument['sort'];
    document?: NativeDisplayDocument; source?: string; overrides: Map<string, FavoriteOverride>;
    favoriteView?: { id: string; cwd?: string; items: (string | FavoriteOverride)[] } } | undefined
  private writable = false
  private tail: Promise<void> = Promise.resolve()
  private closing: Promise<void> | undefined
  constructor(private readonly file: string, private readonly io: typeof fs = fs,
    private readonly readTheme?: () => Promise<ThemeId | null>) {}
  retire(): void { this.retired = true; this.snapshot = undefined }
  shutdown(): Promise<void> {
    this.retire()
    return this.closing ??= this.tail
  }
  rename(paths: import('../../../main/project-paths').ProjectPaths): Promise<void> {
    const refreshed = this.read({}, () => {})
    const pending = this.tail.then(async () => {
      await refreshed
      const snapshot = this.snapshot
      if (!snapshot?.document) return
      // Imported favorites are immutable. Carry their effective value via the
      // same per-session overrides as the ordinary star button.
      const overrides = new Map(snapshot.overrides)
      const imported = new Set(snapshot.favorites)
      const set = (cwd: string, sessionPath: string, favorite: boolean) => {
        const key = favoriteKey({ cwd, sessionPath })
        if (imported.has(sessionPath) === favorite) overrides.delete(key)
        else overrides.set(key, { cwd, sessionPath, favorite })
      }
      for (const [sessionPath, cwd] of paths.owners) {
        const value = overrides.get(favoriteKey({ cwd, sessionPath }))?.favorite ?? imported.has(sessionPath)
        set(cwd, sessionPath, false)
        set(paths.cwd(cwd), paths.session(sessionPath), value)
      }
      const records = [...overrides.values()]
      if (JSON.stringify(records) === JSON.stringify([...snapshot.overrides.values()])) return
      await writeAtomicJson(this.file, { ...snapshot.document, nativeFavoritesV1: records },
        () => assertDisplaySource(this.file, snapshot.source))
      this.snapshot = undefined
      this.writable = false
    })
    this.tail = settleJsonQueue(pending)
    return pending
  }

  read(raw: unknown, assertOwned: () => void | Promise<void>): Promise<NativeDisplayResponse> {
    if (this.retired) return Promise.reject(new Error('Native display store retired'))
    try { validateNativeDisplayReadParams(raw) } catch (error) { return Promise.reject(error) }
    const current = async () => { await assertOwned() }
    const decorate = async (response: NativeDisplayResponse): Promise<NativeDisplayResponse> => {
      if (!this.readTheme) return response
      await current()
      const theme = await this.readTheme()
      await current()
      // The actual theme Store outranks an imported Chromium cache; failures never fall back.
      return theme === null ? response : { ...response, state: 'ready', themeId: theme }
    }
    const pending = this.tail.then(async () => {
      await current()
      this.writable = false
      let document: NativeDisplayDocument | undefined
      const publish = async (response: NativeDisplayResponse, source?: string) => {
        const display = await decorate(preferenceResponse(response, document))
        await current()
        // An admitted read may settle during shutdown. Return its read-only result
        // to its original caller without reviving a retired snapshot or write lease.
        if (this.retired) return display
        const prior = this.snapshot?.source === source ? this.snapshot : undefined
        this.snapshot = { id: prior?.id ?? randomUUID(), favoriteView: prior?.favoriteView, display: structuredClone(display), favorites: document?.favorites ?? [], sort: structuredClone(document?.sort ?? []),
          document, source, overrides: favoriteOverrides(document) }
        this.writable = true
        return display
      }
      if (!isAbsolute(this.file) || this.file.includes('\0')) throw new Error('Explicit native display file required')
      let source: string
      try { source = await this.io.readFile(this.file, 'utf8') } catch (error) {
        await current()
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') return publish(nativeDisplayResponse())
        throw error
      }
      await current()
      document = parseNativeDisplayDocument(source)
      return publish(nativeDisplayResponse(document), source)
    })
    this.tail = settleJsonQueue(pending)
    return pending
  }
  collections(raw: unknown, assertOwned: () => void | Promise<void>): Promise<unknown> {
    if (this.retired) return Promise.reject(new Error('Native display store retired'))
    let params: ReturnType<typeof validateNativeDisplayCollectionsParams>
    try { params = validateNativeDisplayCollectionsParams(raw) } catch (error) { return Promise.reject(error) }
    const pending = this.tail.then(async () => {
      await assertOwned()
      const snapshot = this.snapshot
      if (this.retired || !snapshot) throw new Error('Display read required')
      if (params.kind === 'snapshot') return { version: 1, kind: 'snapshot', snapshotId: snapshot.id,
        totalFavorites: snapshot.favorites.length, totalSort: snapshot.sort.length, display: structuredClone(snapshot.display) }
      if (params.kind === 'favorite-snapshot') {
        const { cwd } = params
        if (!snapshot.favoriteView || snapshot.favoriteView.cwd !== cwd) {
          // Imported paths are defaults. A profile-wide page also carries each
          // worktree's explicit additions and removals, including false values.
          const paths = new Set(snapshot.favorites.filter(isNativeDisplayPath))
          if (cwd !== undefined) {
            for (const record of snapshot.overrides.values()) if (record.cwd === cwd) {
              if (record.favorite) paths.add(record.sessionPath)
              else paths.delete(record.sessionPath)
            }
          }
          const items = cwd === undefined ? [...paths, ...snapshot.overrides.values()] : [...paths]
          snapshot.favoriteView = { id: randomUUID(), cwd, items }
        }
        return { version: 1, kind: params.kind, ...(cwd && { cwd }), snapshotId: snapshot.favoriteView.id, total: snapshot.favoriteView.items.length }
      }
      if (params.kind === 'favorite-paths') {
        if (snapshot.favoriteView?.id !== params.snapshotId || snapshot.favoriteView.cwd !== params.cwd) throw new Error('Favorite snapshot retired')
      } else if (params.snapshotId !== snapshot.id) throw new Error('Display snapshot retired')
      const source = params.kind === 'favorite-paths' ? snapshot.favoriteView!.items : params.kind === 'favorites' ? snapshot.favorites : snapshot.sort
      if (params.offset > source.length) throw new Error('Invalid display collection offset')
      const items = source.slice(params.offset, params.offset + params.limit)
      const result = { version: 1, kind: params.kind, snapshotId: params.snapshotId, offset: params.offset,
        ...(params.kind === 'favorite-paths' && params.cwd ? { cwd: params.cwd } : {}),
        total: source.length, items, nextOffset: params.offset + items.length < source.length ? params.offset + items.length : null }
      await assertOwned()
      if (this.retired || this.snapshot !== snapshot) throw new Error('Display snapshot retired')
      return structuredClone(result)
    })
    this.tail = settleJsonQueue(pending)
    return pending
  }

  patchPreferences(raw: unknown, assertOwned: () => void): Promise<NativeDisplayResponse> {
    let patch: NativeDisplayPreferences
    try { patch = parseNativeDisplayPreferencesPatch(raw) } catch (error) { return Promise.reject(error) }
    // Refresh through the original read lane; a failed read revokes write authority.
    // Queue the write immediately so layout/favorite edits retain their original order.
    const refreshed = this.read({}, assertOwned)
    const pending = this.tail.then(async () => {
      await refreshed
      const snapshot = this.snapshot
      const guard = () => {
        assertOwned()
        if (this.retired || !this.writable || !snapshot || this.snapshot !== snapshot) throw new Error('Display read required')
      }
      guard(); await assertOwned(); guard()
      const base = snapshot!.document ?? projectRendererDisplay({ version: 1, origin: 'native:profile', entries: [] }).display
      const previous = storedPreferences(base)
      const document = { ...base, nativePreferencesV1: { ...previous, ...patch } }
      await writeAtomicJson(this.file, document, () => {
        guard()
        assertDisplaySource(this.file, snapshot!.source)
      }, snapshot!.source === undefined)
      // Keep the confirmed theme from the admitted read. A separate theme read
      // after publication could turn a committed display edit into a read error.
      const display = preferenceResponse(nativeDisplayResponse(document), document)
      const themeId = snapshot!.display.themeId
      snapshot!.document = document
      snapshot!.display = { ...display, ...(themeId === null ? {} : { state: 'ready' as const, themeId }) }
      // Match layout writes: a confirmed edit retires the old source.
      // A fresh read admits the next write and observes any external changes.
      this.writable = false
      return structuredClone(snapshot!.display)
    })
    this.tail = settleJsonQueue(pending)
    void pending.catch(() => { this.writable = false })
    return pending
  }

  setLayout(raw: unknown, assertOwned: () => Promise<void>, assertCurrent: () => void): Promise<unknown> {
    const pending = this.tail.then(async () => {
      const edit = raw as { expected: unknown; next: unknown }
      if (!edit || Object.keys(edit).length !== 2 || !Object.hasOwn(edit, 'expected')) throw new Error('Invalid display layout edit')
      const next = parseNativeDockEdit(edit.next)
      const snapshot = this.snapshot
      const guard = () => {
        assertCurrent()
        if (this.retired || !this.writable || !snapshot || this.snapshot !== snapshot) throw new Error('Layout read required')
      }
      guard()
      const { layout, visibility } = snapshot!.display
      if (!isDeepStrictEqual(edit.expected, { layout, visibility })) throw new Error('Display layout changed')
      await assertOwned()
      guard()
      const base = snapshot!.document ?? projectRendererDisplay({ version: 1, origin: 'native:profile', entries: [] }).display
      const document = { ...base, nativeDockV1: next }
      if (isDeepStrictEqual(base.nativeDockV1, next)) return { version: 1, ...next }
      this.writable = false
      // An acknowledged change retires the cached write snapshot. The next edit
      // requires a fresh read; favorites and unrelated fields remain in the file.
      await writeAtomicJson(this.file, document, () => {
        assertCurrent()
        if (this.retired || this.snapshot !== snapshot) throw new Error('Display snapshot retired')
        assertDisplaySource(this.file, snapshot!.source)
      }, snapshot!.source === undefined)
      return { version: 1, ...next }
    })
    this.tail = settleJsonQueue(pending)
    return pending
  }

  setFavorite(raw: unknown, assertOwned: () => Promise<void>, assertCurrent: () => void,
    verifyTarget: (target: NativeDisplayFavoriteTarget) => Promise<void>): Promise<unknown> {
    if (this.retired) return Promise.reject(new Error('Native display store retired'))
    let params: ReturnType<typeof validateNativeDisplayFavoriteSetParams>
    try { params = validateNativeDisplayFavoriteSetParams(raw) } catch (error) { return Promise.reject(error) }
    const pending = this.tail.then(async () => {
      const snapshot = this.snapshot
      const guard = () => {
        assertCurrent()
        if (this.retired || !this.writable || !snapshot || this.snapshot !== snapshot
          || snapshot.favoriteView?.id !== params.snapshotId
          || (snapshot.favoriteView.cwd !== undefined && snapshot.favoriteView.cwd !== params.cwd)) throw new Error('Favorite snapshot retired')
      }
      guard()
      await assertOwned()
      const { cwd, sessionPath, favorite } = params
      await verifyTarget({ cwd, sessionPath })
      guard()
      const key = favoriteKey(params)
      const imported = snapshot!.favorites.includes(sessionPath)
      if (favorite !== (snapshot!.overrides.get(key)?.favorite ?? imported)) {
        const overrides = new Map(snapshot!.overrides)
        if (favorite === imported) overrides.delete(key)
        else overrides.set(key, { cwd, sessionPath, favorite })
        const doc = snapshot!.document ?? projectRendererDisplay({ version: 1, origin: 'native:profile', entries: [] }).display
        const next = { ...doc, nativeFavoritesV1: [...overrides.values()] }
        await assertOwned()
        guard()
        await writeAtomicJson(this.file, next, () => {
          guard()
          assertDisplaySource(this.file, snapshot!.source)
        }, snapshot!.source === undefined)
      }
      // Require a fresh verified read after any acknowledged mutation.
      this.writable = false
      this.snapshot = undefined
      return { version: 1, ...params }
    })
    this.tail = settleJsonQueue(pending)
    return pending
  }
}
