import { constants } from 'node:fs'
import { open } from 'node:fs/promises'
import { isAbsolute } from 'node:path'
import { AtomicJsonPrecommitError, writeAtomicJson } from '../../../main/atomic-json-file'
import {
  NATIVE_READING_LIMITS, parseNativeReadingDocument, parseNativeReadingParams,
  type NativeReadingDocument, type NativeReadingResponse
} from '../../../shared/desktop-protocol/native-reading'

export type AssertNativeReadingCurrent = () => void

/** One instance per ProfileWriter; inject its explicit userData child path.
 * No SDK, credential, environment-root or source-session access is performed.
 * Serial admission includes reads, so an old get never replaces a later set.
 */
export class NativeReadingStore {
  private file: string | undefined
  private document: NativeReadingDocument | undefined
  private tail: Promise<void> = Promise.resolve()
  private retired = false
  private closing: Promise<void> | undefined
  private blocked: { error: unknown } | undefined
  private unknown: { error: unknown } | undefined

  constructor(private readonly filePath: string | (() => string)) {}

  private path(): string {
    if (!this.file) {
      const value = typeof this.filePath === 'function' ? this.filePath() : this.filePath
      if (typeof value !== 'string' || !isAbsolute(value) || value.includes('\0')) throw new Error('Explicit native reading file path required')
      this.file = value
    }
    return this.file
  }

  /** Closes admission only. Previously admitted I/O retains its actual slot. */
  retire(): void { this.retired = true }

  shutdown(): Promise<void> {
    this.retire()
    this.closing ??= this.tail.then(() => {
      if (this.unknown) throw this.unknown.error
    })
    return this.closing
  }

  private enqueue<T>(assertCurrent: AssertNativeReadingCurrent, operation: (current: () => void) => Promise<T>): Promise<T> {
    if (this.retired) return Promise.reject(new Error('Native reading store retired'))
    if (typeof assertCurrent !== 'function') return Promise.reject(new Error('Native reading owner required'))
    const current = (): void => {
      assertCurrent()
      if (this.blocked) throw this.blocked.error
    }
    const pending = this.tail.then(async () => {
      current()
      return operation(current)
    })
    this.tail = pending.then(() => undefined, () => undefined)
    return pending
  }

  private async load(current: () => void): Promise<NativeReadingDocument> {
    current()
    if (this.document) return this.document
    let handle
    try {
      handle = await open(this.path(), constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    } catch (error) {
      current()
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') {
        this.document = { version: 1, records: [] }
        return this.document
      }
      this.blocked = { error }
      throw error
    }
    let loaded: NativeReadingDocument
    try {
      current()
      const before = await handle.stat({ bigint: true })
      current()
      if (!before.isFile() || before.size > BigInt(NATIVE_READING_LIMITS.fileBytes)) throw new Error('Native reading file exceeds budget')
      const buffer = Buffer.alloc(NATIVE_READING_LIMITS.fileBytes + 1)
      let length = 0
      while (length < buffer.length) {
        current()
        const { bytesRead } = await handle.read(buffer, length, buffer.length - length, length)
        current()
        if (!bytesRead) break
        length += bytesRead
      }
      if (length > NATIVE_READING_LIMITS.fileBytes) throw new Error('Native reading file exceeds budget')
      const after = await handle.stat({ bigint: true })
      current()
      if (before.dev !== after.dev || before.ino !== after.ino || before.size !== after.size
        || before.mtimeNs !== after.mtimeNs || before.ctimeNs !== after.ctimeNs) throw new Error('Native reading file changed during read')
      loaded = parseNativeReadingDocument(new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(buffer.subarray(0, length)))
    } catch (error) {
      this.blocked ??= { error }
      throw error
    } finally {
      try { await handle.close() } catch (error) {
        this.unknown = { error }
        this.blocked = { error }
        throw error
      }
    }
    current()
    this.document = loaded
    return loaded
  }

  get(rawParams: unknown, assertCurrent: AssertNativeReadingCurrent): Promise<NativeReadingResponse> {
    return this.enqueue(assertCurrent, async current => {
      const { target } = parseNativeReadingParams('reading.get', rawParams)
      const data = await this.load(current)
      current()
      const record = data.records.find(r => r.cwd === target.cwd && r.sessionPath === target.sessionPath)
      return { target: { ...target }, position: record ? { ...record.position } : null }
    })
  }

  set(rawParams: unknown, assertCurrent: AssertNativeReadingCurrent): Promise<NativeReadingResponse> {
    return this.enqueue(assertCurrent, async current => {
      const { target, position } = parseNativeReadingParams('reading.set', rawParams)
      const data = await this.load(current)
      current()
      const records = data.records.filter(r => r.cwd !== target.cwd || r.sessionPath !== target.sessionPath)
      records.push({ cwd: target.cwd, sessionPath: target.sessionPath, position: { ...position } })
      const candidate: NativeReadingDocument = { version: 1, records }
      // Validate the exact pretty-printed representation used by atomic-json-file.
      // No pruning: a full metadata budget preserves the prior source and errors.
      parseNativeReadingDocument(`${JSON.stringify(candidate, null, 2)}\n`)
      current()
      try {
        // Atomic helper owns mkdir/open/write/sync/close/rename and staging cleanup.
        // Recheck the original owner synchronously before invoking rename.
        await writeAtomicJson(this.path(), candidate, current)
      } catch (error) {
        if (error instanceof AtomicJsonPrecommitError) throw error
        // Conservatively retain failures without a positive no-publish receipt,
        // including close/rename/cleanup uncertainty, and reject further writes.
        this.unknown = { error }
        this.blocked = { error }
        throw error
      }
      try { current() } catch (error) {
        // The helper has already published: retain no older cache that could
        // erase that admitted transaction when a later owner loads the file.
        this.document = undefined
        throw error
      }
      this.document = candidate
      return { target: { ...target }, position: { ...position } }
    })
  }
}
