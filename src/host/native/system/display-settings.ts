import * as fs from 'node:fs/promises'
import { constants, type BigIntStats } from 'node:fs'
import { isAbsolute } from 'node:path'
import { randomUUID } from 'node:crypto'
import type { ThemeId } from '../../../shared/theme'
import { NATIVE_DISPLAY_LIMITS, parseNativeDisplayDocument, nativeDisplayResponse, type NativeDisplayResponse } from '../../../shared/native-display-settings'
import { parseNativeDisplayReadParams, parseNativeDisplayCollectionsParams } from '../../../shared/desktop-protocol/native-display-settings'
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
/** Profile-owned, lazy, read-only display metadata. Every explicit read takes a fresh
 * verified snapshot. Ordinary closed failures have no cache to poison or write back.
 * Actual pending retains the serial lane; explicit closeUnknown retains the handle.
 */
export class NativeDisplaySettingsStore {
  private retired = false
  private snapshot: { id: string; display: NativeDisplayResponse; favorites: string[]; sort: NativeDisplayDocument['sort'] } | undefined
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
      let document: NativeDisplayDocument | undefined
      const publish = async (response: NativeDisplayResponse) => {
        const display = await decorate(response)
        await current()
        if (this.retired) throw new Error('Native display store retired')
        this.snapshot = { id: randomUUID(), display: structuredClone(display), favorites: document?.favorites ?? [], sort: sortTransport(document?.sort ?? []) }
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
      return publish(response)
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
      if (params.snapshotId !== snapshot.id) throw new Error('Display snapshot retired')
      const source = params.kind === 'favorites' ? snapshot.favorites : snapshot.sort
      if (params.offset > source.length) throw new Error('Invalid display collection offset')
      const items: unknown[] = []
      const result = () => ({ version: 1, kind: params.kind, snapshotId: snapshot.id, offset: params.offset,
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
}
