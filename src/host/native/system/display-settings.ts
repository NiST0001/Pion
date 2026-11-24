import * as fs from 'node:fs/promises'
import { constants, lstatSync, type BigIntStats } from 'node:fs'
import { settleJsonQueue, writeAtomicJson } from '../../../main/atomic-json-file'
import { SessionDiscovery } from '../../../main/agent/session-discovery'
import { isAbsolute } from 'node:path'
import { randomUUID } from 'node:crypto'
import type { ThemeId } from '../../../shared/theme'
import { isDeepStrictEqual } from 'node:util'
import { parseNativeDockEdit, NATIVE_DISPLAY_LIMITS, parseNativeDisplayDocument, projectRendererDisplay, nativeDisplayResponse, type NativeDisplayResponse } from '../../../shared/native-display-settings'
import { isNativeDisplayPath, parseNativeDisplayReadParams, parseNativeDisplayCollectionsParams, parseNativeDisplayFavoriteSetParams,
  type NativeDisplayFavoriteTarget } from '../../../shared/desktop-protocol/native-display-settings'
import type { NativeDisplayDocument } from '../../../shared/native-display-settings'

// Transport fragments retain array order; the GUI merges only after all pages arrive.
function sortTransport(entries: NativeDisplayDocument['sort']): NativeDisplayDocument['sort'] {
  const output: NativeDisplayDocument['sort'] = []
  for (const entry of entries) {
    const fragment = (values: string[], cwd?: string) => {
      const make = (paths: string[]) => ({ key: entry.key, order: cwd === undefined ? paths : { [cwd]: paths } })
      let paths: string[] = []
      for (const value of values) {
        if (Buffer.byteLength(JSON.stringify(make([...paths, value])), 'utf8') > 16 * 1024) {
          if (paths.length) { output.push(make(paths)); paths = [] }
          if (Buffer.byteLength(JSON.stringify(make([value])), 'utf8') > 16 * 1024) throw new Error('Display sort field exceeds transport budget')
        }
        paths.push(value)
      }
      if (paths.length || values.length === 0) output.push(make(paths))
    }
    if (Array.isArray(entry.order)) fragment(entry.order)
    else if (!Object.keys(entry.order).length) output.push({ key: entry.key, order: {} })
    else for (const [cwd, values] of Object.entries(entry.order)) fragment(values, cwd)
  }
  return output
}
const stamp = (a: BigIntStats, b: BigIntStats) => a.dev === b.dev && a.ino === b.ino && a.size === b.size
  && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs
/** Fresh discovery for a mutation: cached sidebar rows and route IDs are display evidence only. */
export async function verifyNativeDisplayFavoriteTarget(agentDir: string, { cwd, sessionPath }: NativeDisplayFavoriteTarget): Promise<void> {
  const sessions = await new SessionDiscovery(() => agentDir).list(cwd)
  if (!sessions.some(session => session.projectCwd === cwd && session.path === sessionPath)
    || await fs.realpath(cwd) !== cwd || await fs.realpath(sessionPath) !== sessionPath) {
    throw new Error('Favorite target is no longer a canonical session')
  }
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
    document?: NativeDisplayDocument; stamp?: BigIntStats; overrides: Map<string, FavoriteOverride>;
    scoped?: { id: string; cwd: string; paths: string[] } } | undefined
  private writable = false
  private tail: Promise<void> = Promise.resolve()
  private closing: Promise<void> | undefined
  private unknown: { error: unknown; handle: fs.FileHandle; close: Promise<void> } | undefined
  constructor(private readonly file: string, private readonly io: typeof fs = fs,
    private readonly readTheme?: () => Promise<ThemeId | null>) {}
  retire(): void { this.retired = true; this.snapshot = undefined }
  shutdown(): Promise<void> {
    this.retire()
    return this.closing ??= this.tail.then(() => { if (this.unknown) throw this.unknown.error })
  }
  read(raw: unknown, assertOwned: () => void | Promise<void>): Promise<NativeDisplayResponse> {
    if (this.retired) return Promise.reject(new Error('Native display store retired'))
    try { parseNativeDisplayReadParams(raw) } catch (error) { return Promise.reject(error) }
    const current = async () => {
      if (this.unknown) throw this.unknown.error
      await assertOwned()
    }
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
      const publish = async (response: NativeDisplayResponse, identity?: BigIntStats) => {
        const display = await decorate(response)
        await current()
        // An admitted read may settle during shutdown. Return its read-only result
        // to its original caller without reviving a retired snapshot or write lease.
        if (this.retired) return display
        this.snapshot = { id: randomUUID(), display: structuredClone(display), favorites: document?.favorites ?? [], sort: sortTransport(document?.sort ?? []),
          document, stamp: identity, overrides: favoriteOverrides(document) }
        this.writable = true
        return display
      }
      if (!isAbsolute(this.file) || this.file.includes('\0')) throw new Error('Explicit native display file required')
      let before: BigIntStats
      try { before = await this.io.lstat(this.file, { bigint: true }) }
      catch (error) {
        await current()
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') return publish(nativeDisplayResponse())
        throw error
      }
      if (!before.isFile() || before.isSymbolicLink() || before.nlink !== 1n || before.size > BigInt(NATIVE_DISPLAY_LIMITS.fileBytes)) throw new Error('Invalid native display file/budget')
      await current()
      const handle = await this.io.open(this.file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
      let response: NativeDisplayResponse
      try {
        await current()
        const first = await handle.stat({ bigint: true })
        if (!stamp(before, first) || !first.isFile() || first.nlink !== 1n) throw new Error('Native display read identity changed')
        // Bounded chunk reads also stop a concurrently growing file at the budget.
        const chunks: Buffer[] = []
        let length = 0
        for (;;) {
          await current()
          const buffer = Buffer.alloc(Math.min(64 * 1024, NATIVE_DISPLAY_LIMITS.fileBytes + 1 - length))
          const { bytesRead } = await handle.read(buffer, 0, buffer.length, length)
          if (!bytesRead) break
          length += bytesRead
          if (length > NATIVE_DISPLAY_LIMITS.fileBytes) throw new Error('Native display file exceeds budget')
          chunks.push(buffer.subarray(0, bytesRead))
        }
        const last = await handle.stat({ bigint: true }), after = await this.io.lstat(this.file, { bigint: true })
        if (!stamp(first, last) || !stamp(last, after) || after.nlink !== 1n || !after.isFile() || BigInt(length) !== last.size) throw new Error('Native display read snapshot changed')
        await current()
        document = parseNativeDisplayDocument(new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(chunks, length)))
        response = nativeDisplayResponse(document)
      } finally {
        const close = Promise.resolve().then(() => handle.close())
        try { await close } catch (error) {
          if ((error as { closeUnknown?: unknown })?.closeUnknown === true) this.unknown = { error, handle, close }
          throw error
        }
      }
      await current()
      return publish(response, before)
    })
    this.tail = pending.then(() => undefined, () => undefined)
    return pending
  }
  collections(raw: unknown, assertOwned: () => void | Promise<void>): Promise<unknown> {
    if (this.retired) return Promise.reject(new Error('Native display store retired'))
    let params: ReturnType<typeof parseNativeDisplayCollectionsParams>
    try { params = parseNativeDisplayCollectionsParams(raw) } catch (error) { return Promise.reject(error) }
    const pending = this.tail.then(async () => {
      if (this.unknown) throw this.unknown.error
      await assertOwned()
      const snapshot = this.snapshot
      if (this.retired || !snapshot) throw new Error('Display read required')
      if (params.kind === 'snapshot') return { version: 1, kind: 'snapshot', snapshotId: snapshot.id,
        totalFavorites: snapshot.favorites.length, totalSort: snapshot.sort.length, display: structuredClone(snapshot.display) }
      if (params.kind === 'favorite-snapshot') {
        // Imported records have only an exact path. The sidebar intersects these
        // with verified discovery rows for this cwd; never rebind an old path.
        const paths = new Set(snapshot.favorites.filter(isNativeDisplayPath))
        for (const record of snapshot.overrides.values()) if (record.cwd === params.cwd) {
          if (record.favorite) paths.add(record.sessionPath)
          else paths.delete(record.sessionPath)
        }
        if (snapshot.scoped?.cwd !== params.cwd) snapshot.scoped = { id: randomUUID(), cwd: params.cwd, paths: [...paths] }
        return { version: 1, kind: params.kind, cwd: params.cwd, snapshotId: snapshot.scoped.id, total: paths.size }
      }
      if (params.kind === 'favorite-paths') {
        if (snapshot.scoped?.cwd !== params.cwd || snapshot.scoped.id !== params.snapshotId) throw new Error('Favorite snapshot retired')
      } else if (params.snapshotId !== snapshot.id) throw new Error('Display snapshot retired')
      const source = params.kind === 'favorite-paths' ? snapshot.scoped!.paths : params.kind === 'favorites' ? snapshot.favorites : snapshot.sort
      if (params.offset > source.length) throw new Error('Invalid display collection offset')
      const items: unknown[] = []
      const result = () => ({ version: 1, kind: params.kind, snapshotId: snapshot.id, offset: params.offset,
        ...(params.kind === 'favorite-paths' ? { cwd: params.cwd } : {}),
        total: source.length, items, nextOffset: params.offset + items.length < source.length ? params.offset + items.length : null })
      for (const item of source.slice(params.offset, params.offset + params.limit)) {
        items.push(item)
        if (Buffer.byteLength(JSON.stringify(result()), 'utf8') > 32 * 1024) {
          items.pop()
          if (!items.length) throw new Error('Display collection item exceeds budget')
          break
        }
      }
      await assertOwned()
      if (this.retired || this.snapshot !== snapshot) throw new Error('Display snapshot retired')
      return structuredClone(result())
    })
    this.tail = pending.then(() => undefined, () => undefined)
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
        if (this.unknown) throw this.unknown.error
        if (this.retired || !this.writable || !snapshot || this.snapshot !== snapshot) throw new Error('Layout read required')
      }
      guard()
      const { layout, visibility } = snapshot!.display
      if (!isDeepStrictEqual(edit.expected, { layout, visibility })) throw new Error('Display layout changed')
      await assertOwned()
      guard()
      const base = snapshot!.document ?? projectRendererDisplay({ version: 1, origin: 'native:profile', entries: [] }).display
      const document = { ...base, nativeDockV1: next }
      if (Buffer.byteLength(JSON.stringify(document, null, 2) + '\n') > NATIVE_DISPLAY_LIMITS.fileBytes) throw new Error('Native display file exceeds budget')
      if (isDeepStrictEqual(base.nativeDockV1, next)) return { version: 1, ...next }
      this.writable = false
      // An acknowledged change retires the cached write snapshot. The next edit
      // requires a fresh read; favorites and unrelated fields remain in the file.
      await writeAtomicJson(this.file, document, () => {
        assertCurrent()
        if (this.retired || this.snapshot !== snapshot) throw new Error('Display snapshot retired')
        let physical: BigIntStats | undefined
        try { physical = lstatSync(this.file, { bigint: true }) } catch (error) {
          if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
        }
        const expected = snapshot!.stamp
        if (expected ? !physical || !physical.isFile() || physical.nlink !== 1n || !stamp(expected, physical) : physical) {
          throw new Error('Display file changed; reload before saving')
        }
      }, !snapshot!.stamp)
      assertCurrent()
      return { version: 1, ...next }
    })
    this.tail = settleJsonQueue(pending)
    return pending
  }

  setFavorite(raw: unknown, assertOwned: () => Promise<void>, assertCurrent: () => void,
    verifyTarget: (target: NativeDisplayFavoriteTarget) => Promise<void>): Promise<unknown> {
    if (this.retired) return Promise.reject(new Error('Native display store retired'))
    let params: ReturnType<typeof parseNativeDisplayFavoriteSetParams>
    try { params = parseNativeDisplayFavoriteSetParams(raw) } catch (error) { return Promise.reject(error) }
    const pending = this.tail.then(async () => {
      const snapshot = this.snapshot
      const guard = () => {
        assertCurrent()
        if (this.unknown) throw this.unknown.error
        if (this.retired || !this.writable || !snapshot || this.snapshot !== snapshot
          || snapshot.scoped?.id !== params.snapshotId || snapshot.scoped.cwd !== params.cwd) throw new Error('Favorite snapshot retired')
      }
      guard()
      await assertOwned()
      const { cwd, sessionPath, favorite } = params
      await verifyTarget({ cwd, sessionPath })
      guard()
      const currentPath = snapshot!.scoped!.paths.includes(sessionPath)
      if (favorite !== currentPath) {
        const overrides = new Map(snapshot!.overrides)
        const key = favoriteKey(params)
        if (favorite === snapshot!.favorites.includes(sessionPath)) overrides.delete(key)
        else overrides.set(key, { cwd, sessionPath, favorite })
        const doc = snapshot!.document ?? projectRendererDisplay({ version: 1, origin: 'native:profile', entries: [] }).display
        const next = { ...doc, nativeFavoritesV1: [...overrides.values()] }
        // Count the same pretty-printed bytes that the shared writer publishes.
        if (Buffer.byteLength(JSON.stringify(next, null, 2) + '\n') > NATIVE_DISPLAY_LIMITS.fileBytes) throw new Error('Native display file exceeds budget')
        await assertOwned()
        guard()
        await writeAtomicJson(this.file, next, () => {
          guard()
          let physical: BigIntStats | undefined
          try { physical = lstatSync(this.file, { bigint: true }) } catch (error) {
            if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
          }
          const expected = snapshot!.stamp
          if (expected ? !physical || !physical.isFile() || physical.nlink !== 1n || !stamp(expected, physical) : physical) {
            throw new Error('Display file changed; reload before saving')
          }
        })
      }
      // Require a fresh verified read after any acknowledged mutation.
      this.writable = false
      this.snapshot = undefined
      assertCurrent()
      return { version: 1, ...params }
    })
    this.tail = settleJsonQueue(pending)
    return pending
  }
}
