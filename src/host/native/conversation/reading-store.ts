import { readFile } from 'node:fs/promises'
import { isAbsolute } from 'node:path'
import { writeAtomicJson } from '../../../main/atomic-json-file'
import {
  parseNativeReadingDocument, parseNativeReadingParams,
  type NativeReadingDocument, type NativeReadingResponse
} from '../../../shared/desktop-protocol/native-reading'

export type AssertNativeReadingCurrent = () => void

/** One instance per connection; inject its explicit userData child path.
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
    this.closing ??= this.tail
    return this.closing
  }

  private enqueue<T>(assertCurrent: AssertNativeReadingCurrent, operation: (current: () => void) => Promise<T>): Promise<T> {
    if (this.retired) return Promise.reject(new Error('Native reading store retired'))
    if (typeof assertCurrent !== 'function') return Promise.reject(new Error('Native reading owner required'))
    const current = (): void => {
      assertCurrent()
    }
    const pending = this.tail.then(async () => {
      current()
      return operation(current)
    })
    this.tail = pending.then(() => undefined, () => undefined)
    return pending
  }

  private async load(current: () => void, reload = false): Promise<NativeReadingDocument> {
    current()
    if (!reload) {
      if (this.blocked) throw this.blocked.error
      if (this.document) return this.document
    }
    let loaded: NativeReadingDocument
    try {
      loaded = parseNativeReadingDocument(await readFile(this.path(), 'utf8'))
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'ENOENT') loaded = { version: 1, records: [] }
      else {
        this.blocked = { error }
        throw error
      }
    }
    current()
    this.blocked = undefined
    this.document = loaded
    return loaded
  }

  get(rawParams: unknown, assertCurrent: AssertNativeReadingCurrent): Promise<NativeReadingResponse> {
    return this.enqueue(assertCurrent, async current => {
      const { target } = parseNativeReadingParams('reading.get', rawParams)
      const data = await this.load(current, true)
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
      current()
      try {
        // Atomic helper owns mkdir/open/write/sync/close/rename and staging cleanup.
        // Recheck the original owner synchronously before invoking rename.
        await writeAtomicJson(this.path(), candidate, current)
      } catch (error) {
        this.document = undefined
        throw error
      }
      this.document = candidate
      return { target: { ...target }, position: { ...position } }
    })
  }
}
