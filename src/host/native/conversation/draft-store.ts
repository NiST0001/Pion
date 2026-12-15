import { createHash, randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import * as fs from 'node:fs/promises'
import type { FileHandle } from 'node:fs/promises'
import { dirname, isAbsolute, join, resolve } from 'node:path'
import { AtomicJsonPrecommitError } from '../../../main/atomic-json-file'
import { isNativeAttachmentMimeType, type NativeAttachmentMimeType } from '../../../shared/desktop-protocol/native-attachments'
import { isNativeReferencePath } from '../../../shared/desktop-protocol/native-references'
import {
  nativeDraftKeyId, sameDraftKey, validateNativeDraftKey,
  type NativeDraftKey, type NativeDraftParameters, type NativeDraftWriteReceipt
} from '../../../shared/desktop-protocol/native-drafts'
import { isNativeP4RevertTicket, type NativeP4RevertReceipt } from '../../../shared/desktop-protocol/native-p4-sessions'
import type { NativeAttachmentSnapshot } from '../media/attachments'
import type { NativeTextReferenceSnapshot } from '../media/text-references'

export type NativeDraftGuard = () => void
/** These complete payloads are HOST ONLY. Composition projects fresh opaque IDs. */
export interface NativeDraftSnapshot {
  text: string
  attachments: NativeAttachmentSnapshot[]
  references: NativeTextReferenceSnapshot[]
}
export interface NativeDraftLoadResult extends NativeDraftWriteReceipt { snapshot: NativeDraftSnapshot | null }
export type NativeDraftSnapshotProvider = (params: NativeDraftParameters['drafts.save'], guard: NativeDraftGuard) => Omit<NativeDraftSnapshot, 'text'>
export type NativeDraftFileSystem = Pick<typeof fs, 'open' | 'mkdir' | 'rename' | 'unlink' | 'lstat'>
interface BlobReceipt { file: string; bytes: number; sha256: string }
interface StoredSnapshot {
  text: string
  attachments: Array<{ name: string; mimeType: NativeAttachmentMimeType; blob: BlobReceipt }>
  references: Array<{ name: string; path: string; blob: BlobReceipt }>
}
interface RecordEntry { key: NativeDraftKey; revision: number; snapshot: StoredSnapshot | null }
type RewindRecord = { key: NativeDraftKey; ticket: string } & (
  { phase: 'unknown'; snapshot: StoredSnapshot } |
  { phase: 'accepted'; revision: number; leafId: string } |
  { phase: 'recovered'; revision: number })
interface Journal { version: 1; records: RecordEntry[]; rewinds?: RewindRecord[] }
const blobName = /^blob-[0-9a-f-]{36}$/
const hash = (bytes: Uint8Array): string => createHash('sha256').update(bytes).digest('hex')
function fail(): never { throw new Error('Native draft operation rejected') }
function fields(value: unknown, keys: string[]): value is Record<string, unknown> {
  return !!value && typeof value === 'object' && !Array.isArray(value)
    && Object.keys(value).length === keys.length && keys.every(k => Object.hasOwn(value, k))
}
function label(value: unknown): value is string { return typeof value === 'string' && value.length > 0 && !value.includes('\0') }
function blob(value: unknown): asserts value is BlobReceipt {
  if (!fields(value, ['file', 'bytes', 'sha256']) || typeof value.file !== 'string' || !blobName.test(value.file)
    || !Number.isSafeInteger(value.bytes) || (value.bytes as number) < 0
    || typeof value.sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(value.sha256)) fail()
}
export const isDraftText = (text: unknown): text is string => typeof text === 'string' && !text.includes('\0')
export function validateNativeDraftSnapshot(value: NativeDraftSnapshot): void {
  if (!value || !isDraftText(value.text)
    || !Array.isArray(value.attachments) || !Array.isArray(value.references)) fail()
  for (const image of value.attachments) {
    if (!label(image.name) || !(image.bytes instanceof Uint8Array) || image.bytes.length < 1
      || !isNativeAttachmentMimeType(image.mimeType)) fail()
  }
  for (const ref of value.references) {
    if (!label(ref.name) || !isNativeReferencePath(ref.path) || typeof ref.content !== 'string') fail()
  }
}

/** Connection-owned draft store for an explicit profile path. Immutable wx blobs
 * and an atomic metadata journal; tombstones retain revisions across restarts.
 * The queue serializes this store only. No SDK/source reads, record-count pruning,
 * or unknown-blob cleanup.
 */
export class NativeDraftStore {
  private readonly directory: string
  private readonly metadata: string
  private document: Journal | undefined
  private tail: Promise<void> = Promise.resolve()
  private retired = false
  private blocked: { error: unknown } | undefined
  private readonly unknownClosures = new Map<FileHandle, Promise<void>>()
  private readonly unreadSnapshots = new Map<string, unknown>()
  private closing: Promise<void> | undefined
  private uncertainPublication: { error: unknown } | undefined
  constructor(userData: string, private readonly files: NativeDraftFileSystem = fs) {
    if (typeof userData !== 'string' || !isAbsolute(userData) || resolve(userData) !== userData || userData.includes('\0')) fail()
    this.directory = join(userData, 'native-drafts')
    this.metadata = join(this.directory, 'journal.json')
  }
  retire(): void { this.retired = true }
  hasPending(): boolean { return this.active > 0 || this.unknownClosures.size > 0 }
  private active = 0
  shutdown(): Promise<void> {
    this.retire()
    this.closing ??= this.tail.then(() => { if (this.unknownClosures.size || this.uncertainPublication) throw this.uncertainPublication?.error ?? this.blocked?.error ?? new Error('Native draft FD closure unconfirmed') })
    return this.closing
  }
  private enqueue<T>(guard: NativeDraftGuard, operation: (current: NativeDraftGuard) => Promise<T>): Promise<T> {
    if (this.retired || typeof guard !== 'function') return Promise.reject(new Error('Native draft store retired'))
    const current = (): void => {
      guard()
      if (this.retired) throw new Error('Native draft store retired')
      if (this.blocked) throw this.blocked.error
    }
    this.active++
    const pending = this.tail.then(async () => { current(); return operation(current) })
    this.tail = pending.then(() => { this.active-- }, () => { this.active-- })
    return pending
  }
  private async close(handle: FileHandle): Promise<void> {
    const closing = Promise.resolve().then(() => handle.close())
    try { await closing } catch (error) {
      this.unknownClosures.set(handle, closing)
      this.blocked = { error }
      throw error
    }
  }
  private async ensureDirectory(current: NativeDraftGuard): Promise<void> {
    await this.files.mkdir(this.directory, { recursive: true, mode: 0o700 })
    current()
  }
  private async read(path: string, current: NativeDraftGuard, expected?: BlobReceipt): Promise<Buffer> {
    const handle = await this.files.open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
      current()
      const bytes = await handle.readFile()
      current()
      if (expected && (bytes.length !== expected.bytes || hash(bytes) !== expected.sha256)) fail()
      return bytes
    } finally { await this.close(handle) }
  }
  private parse(bytes: Buffer): Journal {
    const source = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
    const value: unknown = JSON.parse(source)
    if ((!fields(value, ['version', 'records']) && !fields(value, ['version', 'records', 'rewinds']))
      || value.version !== 1 || !Array.isArray(value.records)) fail()
    const snapshot = (s: unknown): void => {
      if (!fields(s, ['text', 'attachments', 'references']) || !isDraftText(s.text)
        || !Array.isArray(s.attachments) || !Array.isArray(s.references)) fail()
      for (const a of s.attachments) {
        if (!fields(a, ['name', 'mimeType', 'blob']) || !label(a.name) || !isNativeAttachmentMimeType(a.mimeType)) fail()
        blob(a.blob)
      }
      for (const r of s.references) {
        if (!fields(r, ['name', 'path', 'blob']) || !label(r.name) || !isNativeReferencePath(r.path)) fail()
        blob(r.blob)
      }
    }
    const records = new Map<string, { revision: number; snapshot: unknown }>()
    for (const r of value.records) {
      if (!fields(r, ['key', 'revision', 'snapshot']) || !Number.isSafeInteger(r.revision) || (r.revision as number) < 1) fail()
      const id = nativeDraftKeyId(validateNativeDraftKey(r.key)); if (records.has(id)) fail()
      if (r.snapshot !== null) snapshot(r.snapshot)
      records.set(id, { revision: r.revision as number, snapshot: r.snapshot })
    }
    if (Object.hasOwn(value, 'rewinds')) {
      if (!Array.isArray(value.rewinds)) fail()
      const keys = new Set<string>(), tickets = new Set<string>()
      for (const r of value.rewinds) {
        if (!r || !isNativeP4RevertTicket(r.ticket) || tickets.has(r.ticket)) fail()
        tickets.add(r.ticket)
        const key = validateNativeDraftKey(r.key), id = nativeDraftKeyId(key)
        if (!key.sessionPath || !key.sessionId || keys.has(id)) fail()
        keys.add(id)
        if (r.phase === 'unknown') {
          if (!fields(r, ['key', 'ticket', 'phase', 'snapshot'])) fail()
          snapshot(r.snapshot)
          const backup = r.snapshot as StoredSnapshot
          if (backup.references.length || (!backup.text.trim() && !backup.attachments.length)
            || backup.attachments.some(a => a.blob.bytes === 0)) fail()
        } else {
          const accepted = r.phase === 'accepted'
          if ((!accepted && r.phase !== 'recovered') || !fields(r, ['key', 'ticket', 'phase', 'revision', ...(accepted ? ['leafId'] : [])])
            || !Number.isSafeInteger(r.revision) || (r.revision as number) < 1 || (accepted && !label(r.leafId))) fail()
          const draft = records.get(id), revision = r.revision as number
          if (!draft || draft.revision < revision || (draft.revision === revision && draft.snapshot === null)) fail()
        }
      }
    }
    return value as unknown as Journal
  }
  private async journal(current: NativeDraftGuard): Promise<Journal> {
    if (this.document) return this.document
    let bytes: Buffer
    try { bytes = await this.read(this.metadata, current) }
    catch (error) {
      current()
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
      // Distinguish an absent journal from an existing but unreadable target.
      const existing = await this.files.lstat(this.metadata).catch(cause => {
        if (cause.code !== 'ENOENT') throw cause
        return undefined
      })
      if (existing) throw error
      return this.document = { version: 1, records: [] }
    }
    const data = this.parse(bytes)
    current()
    return this.document = data
  }
  rename(paths: import('../../../main/project-paths').ProjectPaths): Promise<void> {
    return this.enqueue(() => {}, async current => {
      const data = await this.journal(current)
      if (!data.records.some(row => paths.directories.has(row.key.cwd))
        && !data.rewinds?.some(row => paths.directories.has(row.key.cwd))) return
      const move = <T extends { key: NativeDraftKey }>(row: T) => ({ ...row, key: paths.record(row.key) })
      const next = { ...data, records: data.records.map(move), ...(data.rewinds && { rewinds: data.rewinds.map(move) }) }
      this.parse(Buffer.from(JSON.stringify(next)))
      await this.publish(next, current)
    })
  }

  private record(data: Journal, key: NativeDraftKey): RecordEntry | undefined {
    return data.records.find(r => sameDraftKey(r.key, key))
  }
  private async writeClosed(path: string, bytes: Uint8Array, current: NativeDraftGuard): Promise<void> {
    current()
    const handle = await this.files.open(path, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW, 0o600)
    try {
      current(); await handle.writeFile(bytes); current(); await handle.sync(); current()
    }
    finally { await this.close(handle) }
  }
  private async writeBlob(bytes: Uint8Array, current: NativeDraftGuard): Promise<BlobReceipt> {
    const file = `blob-${randomUUID()}`
    await this.writeClosed(join(this.directory, file), bytes, current)
    current()
    return { file, bytes: bytes.length, sha256: hash(bytes) }
  }
  private async publish(candidate: Journal, current: NativeDraftGuard, durability?: 'stage' | 'rewind'): Promise<void> {
    const temporary = join(this.directory, `.journal-${randomUUID()}.tmp`)
    // Same staged closed-file transaction as atomic-json-file, retaining the
    // actual FileHandle/close Promise on failure for the profile exit barrier.
    await this.writeClosed(temporary, Buffer.from(`${JSON.stringify(candidate, null, 2)}\n`), current)
    try { current() } catch (error) {
      await this.files.unlink(temporary)
      throw new AtomicJsonPrecommitError(error)
    }
    try { await this.files.rename(temporary, this.metadata) }
    catch (error) {
      // Re-read the published revision on the next explicit operation, including
      // when the filesystem changed the name before reporting an error.
      this.document = undefined
      throw error
    }
    if (durability) {
      try {
        await this.syncDirectory(this.directory)
        if (durability === 'stage') await this.syncDirectory(dirname(this.directory))
      } catch (error) {
        this.uncertainPublication = { error }; this.blocked = { error }; throw error
      }
    }
    this.document = candidate
    current()
  }
  private rewind(data: Journal, key: NativeDraftKey): RewindRecord | undefined {
    return data.rewinds?.find(r => sameDraftKey(r.key, key))
  }
  private withRewind(data: Journal, key: NativeDraftKey, entry: RewindRecord): Journal {
    const previous = this.rewind(data, key)
    return { ...data, rewinds: [...(data.rewinds ?? []).filter(r => r !== previous), entry] }
  }
  private rewindReceipt(r: RewindRecord): NativeP4RevertReceipt {
    const { ticket, phase } = r
    if (phase === 'unknown') return { ticket, phase, recoveryAvailable: true }
    const draft = { key: { ...r.key }, revision: r.revision, present: true }
    return phase === 'accepted' ? { ticket, phase, draft, leafId: r.leafId } : { ticket, phase, draft }
  }
  private empty(data: Journal, key: NativeDraftKey, expected: number): RecordEntry | undefined {
    const previous = this.record(data, key)
    // A present snapshot (even empty-looking) is an existing draft. UI must
    // explicitly save/resolve/clear it outside this transaction first.
    if (!key.sessionPath || !key.sessionId || !Number.isSafeInteger(expected) || expected >= Number.MAX_SAFE_INTEGER
      || (previous?.revision ?? 0) !== expected || (previous && previous.snapshot !== null)) fail()
    return previous
  }
  private async readSnapshot(stored: StoredSnapshot, current: NativeDraftGuard): Promise<NativeDraftSnapshot> {
    const snapshot: NativeDraftSnapshot = { text: stored.text, attachments: [], references: [] }
    for (const a of stored.attachments) snapshot.attachments.push({ name: a.name, mimeType: a.mimeType,
      bytes: Uint8Array.from(await this.read(join(this.directory, a.blob.file), current, a.blob)) })
    for (const r of stored.references) snapshot.references.push({ name: r.name, path: r.path,
      content: new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(await this.read(join(this.directory, r.blob.file), current, r.blob)) })
    validateNativeDraftSnapshot(snapshot)
    return snapshot
  }
  private async syncDirectory(path: string): Promise<void> {
    const handle = await this.files.open(path, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW)
    try { await handle.sync() } finally { await this.close(handle) }
  }
  checkRewindEmpty(rawKey: NativeDraftKey, expected: number, guard: NativeDraftGuard): Promise<void> {
    const key = validateNativeDraftKey(rawKey)
    return this.enqueue(guard, async current => {
      const data = await this.journal(current); current()
      this.empty(data, key, expected)
      if (this.rewind(data, key)?.phase === 'unknown') fail()
    })
  }
  rewindStatus(rawKey: NativeDraftKey, guard: NativeDraftGuard): Promise<NativeP4RevertReceipt> {
    const key = validateNativeDraftKey(rawKey)
    return this.enqueue(guard, async current => {
      const data = await this.journal(current); current()
      const r = this.rewind(data, key)
      return r ? this.rewindReceipt(r) : { phase: 'none' }
    })
  }
  private async promoteRewind(data: Journal, r: Extract<RewindRecord, { phase: 'unknown' }>, expected: number,
    current: NativeDraftGuard, leafId?: string): Promise<NativeP4RevertReceipt> {
    const { key, ticket, snapshot } = r
    const previous = this.empty(data, key, expected)
    const revision = expected + 1
    const fact: RewindRecord = leafId === undefined ? { key, ticket, phase: 'recovered', revision }
      : { key, ticket, phase: 'accepted', revision, leafId }
    // Atomic move: the former recovery blobs now belong to the normal draft.
    await this.publish({ ...this.withRewind(data, key, fact), records: [...data.records.filter(v => v !== previous), { key, revision, snapshot }] }, current, 'rewind')
    return this.rewindReceipt(fact)
  }
  recoverRewind(rawKey: NativeDraftKey, ticket: string, expected: number, guard: NativeDraftGuard): Promise<NativeP4RevertReceipt> {
    const key = validateNativeDraftKey(rawKey)
    return this.enqueue(guard, async current => {
      const data = await this.journal(current); current()
      const r = this.rewind(data, key)
      if (r?.phase !== 'unknown' || r.ticket !== ticket) fail()
      this.empty(data, key, expected)
      await this.readSnapshot(r.snapshot, current); current()
      return this.promoteRewind(data, r, expected, current)
    })
  }
  /** Holds the draft CAS lane through writer stop and actual append. No normal
   * draft is published before the SDK's verified marker. */
  commitRewind(rawKey: NativeDraftKey, ticket: string, expected: number, payload: NativeDraftSnapshot,
    guard: NativeDraftGuard, assertOwner: NativeDraftGuard,
    invoke: (beforeAppend: NativeDraftGuard) => Promise<string | undefined>): Promise<NativeP4RevertReceipt> {
    const key = validateNativeDraftKey(rawKey)
    let invoked = false
    // Once armed, settle the original journal key under the still-owned Store
    // lane, independently of the lifetime of the display and draft load lease.
    return this.enqueue(() => { if (invoked) assertOwner(); else guard() }, async current => {
      const data = await this.journal(current); current()
      const previousRewind = this.rewind(data, key)
      this.empty(data, key, expected)
      if (previousRewind?.phase === 'unknown' || !isNativeP4RevertTicket(ticket) || data.rewinds?.some(r => r.ticket === ticket)
        || payload.references.length || (!payload.text.trim() && !payload.attachments.length)) fail()
      validateNativeDraftSnapshot(payload)
      await this.ensureDirectory(current)
      const snapshot: StoredSnapshot = { text: payload.text, attachments: [], references: [] }
      for (const a of payload.attachments) snapshot.attachments.push({ name: a.name, mimeType: a.mimeType, blob: await this.writeBlob(a.bytes, current) })
      const record = { key, ticket, phase: 'unknown' as const, snapshot }
      const staged = this.withRewind(data, key, record)
      let dispatched = false
      let inFlight = false
      try {
        await this.publish(staged, current, 'stage')
        current()
        dispatched = inFlight = true
        let leafId: string | undefined
        try {
          leafId = await invoke(() => {
            if (!inFlight) fail()
            current()
            if (this.document !== staged || this.rewind(staged, key) !== record || invoked) fail()
            this.empty(staged, key, expected)
            invoked = true
          })
        } finally { inFlight = false }
        if (!invoked || !label(leafId)) fail()
        current()
        return await this.promoteRewind(staged, record, expected, current, leafId)
      } catch {
        // A missing/failed receipt after dispatch is ambiguous. Never replace
        // or clear that backup, even if the beforeAppend callback was unseen.
        const fact = this.document && this.rewind(this.document, key)
        if (fact?.ticket === ticket && fact.phase === 'accepted') return this.rewindReceipt(fact)
        const retained = this.document === staged
        if (retained && !this.blocked) return { ticket, phase: 'unknown', recoveryAvailable: true }
        return dispatched || retained || this.uncertainPublication ? { ticket, phase: 'unknown' } : { ticket, phase: 'pre-mutation-rejected' }
      }
    })
  }
  /** Recover stable local UUIDs after restart without loading private content. */
  list(guard: NativeDraftGuard): Promise<NativeDraftWriteReceipt[]> {
    return this.enqueue(guard, async current => {
      const data = await this.journal(current); current()
      return data.records.filter(r => r.snapshot !== null).map(r => ({ key: { ...r.key }, revision: r.revision, present: true }))
    })
  }
  load(keyValue: NativeDraftKey, guard: NativeDraftGuard): Promise<NativeDraftLoadResult> {
    const key = validateNativeDraftKey(keyValue)
    return this.enqueue(guard, async current => {
      const data = await this.journal(current); current()
      const record = this.record(data, key)
      let snapshot: NativeDraftSnapshot | null = null
      if (record?.snapshot) {
        try {
          snapshot = await this.readSnapshot(record.snapshot, current)
        } catch (error) {
          this.unreadSnapshots.set(nativeDraftKeyId(key), error)
          current(); throw error
        }
      }
      this.unreadSnapshots.delete(nativeDraftKeyId(key))
      // Caller guard MUST capture the original empty draft/text/IME revision.
      // Only composition may re-admit snapshots; this result stays host-private.
      current()
      return { key, revision: record?.revision ?? 0, present: snapshot !== null, snapshot }
    })
  }
  save(params: NativeDraftParameters['drafts.save'], snapshot: NativeDraftSnapshotProvider, guard: NativeDraftGuard): Promise<NativeDraftWriteReceipt> {
    return this.enqueue(guard, async current => {
      const data = await this.journal(current); current()
      const previous = this.record(data, params.key)
      if ((previous?.revision ?? 0) !== params.expectedRevision || params.expectedRevision >= Number.MAX_SAFE_INTEGER) fail()
      const id = nativeDraftKeyId(params.key)
      if (this.unreadSnapshots.has(id)) throw this.unreadSnapshots.get(id)
      // Synchronous owner-checked private Store callbacks resolve IDs only.
      const inputs = snapshot(params, current); current()
      const payload: NativeDraftSnapshot = { text: params.text,
        attachments: inputs.attachments.map(a => ({ ...a, bytes: Uint8Array.from(a.bytes) })),
        references: inputs.references.map(r => ({ ...r })) }
      if (payload.attachments.length !== params.attachmentIds.length || payload.references.length !== params.referenceIds.length) fail()
      validateNativeDraftSnapshot(payload)
      await this.ensureDirectory(current)
      const stored: StoredSnapshot = { text: payload.text, attachments: [], references: [] }
      for (const a of payload.attachments) stored.attachments.push({ name: a.name, mimeType: a.mimeType, blob: await this.writeBlob(a.bytes, current) })
      for (const r of payload.references) stored.references.push({ name: r.name, path: r.path, blob: await this.writeBlob(Buffer.from(r.content, 'utf8'), current) })
      const revision = params.expectedRevision + 1
      const candidate: Journal = { ...data, records: [...data.records.filter(r => r !== previous), { key: params.key, revision, snapshot: stored }] }
      await this.publish(candidate, current)
      return { key: params.key, revision, present: true }
    })
  }
  clear(params: NativeDraftParameters['drafts.clear'], guard: NativeDraftGuard): Promise<NativeDraftWriteReceipt> {
    return this.clearRecord(params, guard, false)
  }
  /** Explicit, selection-free removal. An absent draft needs no disk write. */
  discardLocal(params: NativeDraftParameters['drafts.discardLocal'], guard: NativeDraftGuard): Promise<NativeDraftWriteReceipt> {
    return this.clearRecord(params, guard, true)
  }
  private clearRecord(params: { key: NativeDraftKey; expectedRevision: number }, guard: NativeDraftGuard, absentNoop: boolean): Promise<NativeDraftWriteReceipt> {
    return this.enqueue(guard, async current => {
      const data = await this.journal(current); current()
      const previous = this.record(data, params.key)
      const revisionBefore = previous?.revision ?? 0
      if (revisionBefore !== params.expectedRevision) fail()
      if (absentNoop && !previous?.snapshot) return { key: params.key, revision: revisionBefore, present: false }
      if (revisionBefore >= Number.MAX_SAFE_INTEGER) fail()
      const id = nativeDraftKeyId(params.key)
      if (this.unreadSnapshots.has(id)) throw this.unreadSnapshots.get(id)
      await this.ensureDirectory(current)
      const revision = params.expectedRevision + 1
      await this.publish({ ...data, records: [...data.records.filter(r => r !== previous), { key: params.key, revision, snapshot: null }] }, current)
      return { key: params.key, revision, present: false }
    })
  }
}
