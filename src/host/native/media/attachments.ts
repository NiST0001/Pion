import { randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import * as fs from 'node:fs/promises'
import { basename, dirname, isAbsolute, join, parse, resolve } from 'node:path'
import type { ImageContent } from '../../../shared/types'
import { decodeImageBase64 } from '../../../shared/tool-images'
import {
  NATIVE_ATTACHMENT_LIMITS as LIMITS, isNativeClipboardNonce, isNativeAttachmentMimeType, nativeAttachmentMimeType,
  parseNativeAttachmentParams, validateNativeAttachmentIds,
  type NativeAttachmentReceipt, type NativeAttachmentMimeType, type NativeAttachmentSnapshot, type NativeClipboardImageTransfer
} from '../../../shared/desktop-protocol/native-attachments'
import { parseNativeConversationParams, type NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { ImageInputFileHandle, ImageInputFileStat, ImageInputFileSystem } from '../../../main/agent/image-inputs'

export type NativeAttachmentGuard = () => void
export type { NativeAttachmentSnapshot } from '../../../shared/desktop-protocol/native-attachments'
interface Entry { scope: NativeConversationTarget; receipt: NativeAttachmentReceipt; bytes: Uint8Array; encoded: number }
interface Imported { scope: NativeConversationTarget; receipts: NativeAttachmentReceipt[] }
const localFiles: ImageInputFileSystem = {
  realpath: path => fs.realpath(path),
  lstat: path => fs.lstat(path, { bigint: true }),
  open: async (path, flags) => {
    const handle = await fs.open(path, flags)
    return { stat: () => handle.stat({ bigint: true }), read: (bytes, offset, length, position) => handle.read(bytes, offset, length, position), close: () => handle.close() }
  }
}
const sameScope = (a: NativeConversationTarget, b: NativeConversationTarget): boolean =>
  a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId
function fail(): never { throw new Error('Native attachment operation rejected') }
function target(value: NativeConversationTarget): NativeConversationTarget {
  const checked = parseNativeConversationParams('conversation.select', JSON.stringify({ target: value })).target
  if (!isAbsolute(checked.cwd) || (checked.sessionPath !== null && !isAbsolute(checked.sessionPath))) fail()
  return checked
}
function fileStamp(stat: ImageInputFileStat): string {
  if (!stat.isFile() || stat.isSymbolicLink() || stat.size < 1 || stat.size > LIMITS.bytes) fail()
  for (const value of [stat.dev, stat.ino, stat.size, stat.mtimeNs, stat.ctimeNs]) {
    if (typeof value !== 'bigint' && !Number.isSafeInteger(value)) fail()
  }
  return [stat.dev, stat.ino, stat.size, stat.mtimeNs, stat.ctimeNs].join(':')
}

/** Private Node-only original snapshots. Receipts contain no image bytes; IDs
 * supplement the explicit connection owner and exact conversation checks.
 * This service performs no SDK/auth/network calls and never writes inputs.
 * Original bytes INCLUDING metadata are resolved only for an explicit Send,
 * preserving ordinary attachment delivery to the existing SDK.
 */
export class NativeAttachmentStore {
  private clipboardSequence = 0
  private retired = false
  private unknownClose = false
  // Keep the original handle and close outcome, never reconstruct or retry a numeric FD.
  private readonly unknownClosures = new Map<ImageInputFileHandle, Promise<void>>()
  private readonly pending = new Set<Promise<unknown>>()
  private readonly entries = new Map<string, Entry>()
  private readonly imported = new Map<string, Imported>()
  constructor(private readonly owner: object, private readonly files: ImageInputFileSystem = localFiles) {
    if (!owner || typeof owner !== 'object') fail()
  }
  private check(owner: object, guard: NativeAttachmentGuard): void {
    if (owner !== this.owner || this.retired || this.unknownClose || typeof guard !== 'function') fail()
    guard()
    if (this.retired || this.unknownClose) fail()
  }
  private track<T>(operation: () => Promise<T>): Promise<T> {
    const promise = operation()
    this.pending.add(promise)
    void promise.then(() => this.pending.delete(promise), () => this.pending.delete(promise))
    return promise
  }
  private budget(scope: NativeConversationTarget, images: readonly Pick<Entry, 'encoded'>[], messageLength = 0): void {
    const scoped = [...this.entries.values()].filter(entry => sameScope(entry.scope, scope))
    if (!Number.isSafeInteger(messageLength) || messageLength < 0
      || scoped.length + images.length > LIMITS.count
      || scoped.reduce((n, e) => n + e.encoded, messageLength) + images.reduce((n, e) => n + e.encoded, 0) > LIMITS.encodedCharacters
      || this.entries.size + images.length > LIMITS.editGroups * LIMITS.count
      || [...this.entries.values(), ...images].reduce((n, e) => n + e.encoded, 0) > LIMITS.editGroups * LIMITS.encodedCharacters) fail()
  }
  private entry(scope: NativeConversationTarget, name: string, mimeType: NativeAttachmentMimeType, bytes: Uint8Array): Entry {
    // Original delivery and journaling are byte-only. Decoding/resource checks
    // belong to the separate bounded preview, including SVG and AVIF/HEIC.
    const receipt: NativeAttachmentReceipt = { id: `attachment-${randomUUID()}`, name, mimeType, width: 0, height: 0, byteLength: bytes.byteLength }
    return { scope: { ...scope }, receipt, bytes, encoded: Math.ceil(bytes.length / 3) * 4 }
  }
  private async directories(path: string): Promise<string[]> {
    const parents: string[] = []
    for (let current = dirname(path); ; current = dirname(current)) {
      parents.unshift(current)
      if (current === parse(current).root) break
    }
    const stamps: string[] = []
    for (const parent of parents) {
      const before = await this.files.lstat(parent)
      if (!before.isDirectory() || before.isSymbolicLink() || await this.files.realpath(parent) !== parent) fail()
      const after = await this.files.lstat(parent)
      if (!after.isDirectory() || after.isSymbolicLink() || before.dev !== after.dev || before.ino !== after.ino) fail()
      stamps.push(`${before.dev}:${before.ino}`)
    }
    return stamps
  }
  private async read(path: string, transfer?: NativeClipboardImageTransfer): Promise<Uint8Array> {
    const stampChecked = (stat: ImageInputFileStat) => {
      if (transfer) {
        const privateStat = stat as ImageInputFileStat & { nlink?: bigint; uid?: bigint; mode?: bigint }
        if (privateStat.nlink !== 1n || privateStat.uid !== BigInt(process.geteuid!())
          || privateStat.mode === undefined || (privateStat.mode & 0o7777n) !== 0o400n
          || `${stat.dev}:${stat.ino}` !== transfer.identity || Number(stat.size) !== transfer.byteLength) fail()
      }
      return fileStamp(stat)
    }
    if (!constants.O_NOFOLLOW || !constants.O_NONBLOCK) fail()
    // User-selected files follow ordinary file/parent symlinks. Keep the
    // private clipboard transfer's stricter path contract separate.
    const source = transfer ? path : await this.files.realpath(path)
    const parents = transfer ? await this.directories(path) : undefined
    const before = await this.files.lstat(source)
    const stamp = stampChecked(before)
    if (await this.files.realpath(path) !== source) fail()
    let handle: ImageInputFileHandle | undefined
    try {
      handle = await this.files.open(source, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
      if (stampChecked(await handle.stat()) !== stamp) fail()
      const bytes = new Uint8Array(Number(before.size))
      let position = 0
      for (let reads = 0; position < bytes.length; reads++) {
        if (reads >= 65536) fail()
        const length = Math.min(64 * 1024, bytes.length - position)
        const { bytesRead } = await handle.read(bytes, position, length, position)
        if (!Number.isSafeInteger(bytesRead) || bytesRead < 1 || bytesRead > length) fail()
        position += bytesRead
      }
      if ((await handle.read(new Uint8Array(1), 0, 1, position)).bytesRead !== 0
        || stampChecked(await handle.stat()) !== stamp || stampChecked(await this.files.lstat(source)) !== stamp
        || await this.files.realpath(path) !== source
        || (transfer && JSON.stringify(await this.directories(path)) !== JSON.stringify(parents))
        || stampChecked(await handle.stat()) !== stamp) fail()
      return bytes
    } finally {
      if (handle) {
        const owned = handle
        const closing = Promise.resolve().then(() => owned.close())
        try { await closing }
        catch {
          this.unknownClose = true
          this.unknownClosures.set(owned, closing)
          throw new Error('Native attachment FD closure unconfirmed')
        }
      }
    }
  }
  prepare(owner: object, raw: unknown, guard: NativeAttachmentGuard): Promise<{ target: NativeConversationTarget; attachment: NativeAttachmentReceipt }> {
    this.check(owner, guard)
    const params = parseNativeAttachmentParams('attachments.prepare', raw)
    const scope = target(params.target)
    if (!isAbsolute(params.path) || resolve(params.path) !== params.path) fail()
    // One actual read/close at a time; rejected/hung close keeps quarantine/slot.
    if (this.pending.size) fail()
    this.budget(scope, [])
    if ([...this.entries.values()].filter(entry => sameScope(entry.scope, scope)).length >= LIMITS.count
      || this.entries.size >= LIMITS.editGroups * LIMITS.count) fail()
    return this.track(async () => {
      try {
        const bytes = await this.read(params.path)
        this.check(owner, guard)
        const mimeType = nativeAttachmentMimeType(params.path)
        if (!mimeType) fail()
        const entry = this.entry(scope, basename(params.path), mimeType, bytes)
        this.budget(scope, [entry])
        this.check(owner, guard)
        this.entries.set(entry.receipt.id, entry)
        return { target: scope, attachment: { ...entry.receipt } }
      } catch { throw new Error(this.unknownClose ? 'Native attachment FD closure unconfirmed' : 'Native attachment preparation rejected') }
    })
  }
  /** Launch-scoped directory plus a nonce; never reopen or remove any caller-selected path. */
  importClipboard(owner: object, raw: unknown, profileRoot: string, windowNonce: string, guard: NativeAttachmentGuard, assertProfile: () => Promise<void>): Promise<{ target: NativeConversationTarget; attachment: NativeAttachmentReceipt }> {
    this.check(owner, guard)
    const { target: selected, transfer } = parseNativeAttachmentParams('attachments.importClipboard', raw)
    if (process.platform !== 'linux' || !process.geteuid || !isNativeClipboardNonce(windowNonce) || transfer.sequence <= this.clipboardSequence) fail()
    this.clipboardSequence = transfer.sequence
    if (this.pending.size) fail()
    const scope = target(selected)
    this.budget(scope, [{ encoded: Math.ceil(transfer.byteLength / 3) * 4 }])
    const directory = join(profileRoot, `.pion-clipboard-${windowNonce}`)
    return this.track(async () => {
      const verify = async () => {
        const stat = await fs.lstat(directory, { bigint: true })
        if (!stat.isDirectory() || stat.uid !== BigInt(process.geteuid!()) || (stat.mode & 0o7777n) !== 0o700n) fail()
        return `${stat.dev}:${stat.ino}`
      }
      try {
        const directoryIdentity = await verify()
        this.check(owner, guard)
        const bytes = await this.read(join(directory, transfer.nonce), transfer)
        if (await verify() !== directoryIdentity) fail()
        await assertProfile()
        this.check(owner, guard)
        const entry = this.entry(scope, transfer.mimeType === 'image/png' ? 'Clipboard image.png' : 'Clipboard image.jpg', transfer.mimeType, bytes)
        this.budget(scope, [entry])
        this.entries.set(entry.receipt.id, entry)
        return { target: scope, attachment: { ...entry.receipt } }
      } catch {
        throw new Error('Native clipboard image import rejected')
      }
    })
  }
  clipboardCloseUnknown(): boolean { return this.unknownClose }
  release(owner: object, raw: unknown, guard: NativeAttachmentGuard): { target: NativeConversationTarget } {
    this.check(owner, guard)
    const params = parseNativeAttachmentParams('attachments.release', raw)
    const scope = target(params.target)
    for (const id of params.ids) {
      const entry = this.entries.get(id)
      if (entry && !sameScope(entry.scope, scope)) fail()
    }
    this.check(owner, guard)
    for (const id of params.ids) this.entries.delete(id)
    // Explicit release ends retry retention for the affected edit result.
    for (const [key, value] of this.imported) if (value.receipts.some(r => params.ids.includes(r.id))) this.imported.delete(key)
    return { target: scope }
  }
  /** Candidates come only from the parent's positively prepared logical/actual
   * mapping. selectionRevision is UI correlation, never conversation identity.
   * Return values stay inside Node and go straight to the original SDK path. */
  resolve(owner: object, ids: unknown, candidateScopes: readonly NativeConversationTarget[], guard: NativeAttachmentGuard, messageLength = 0): ImageContent[] {
    this.check(owner, guard)
    const selected = validateNativeAttachmentIds(ids)
    if (!Array.isArray(candidateScopes) || candidateScopes.length < 1 || candidateScopes.length > 2) fail()
    const scopes = candidateScopes.map(target)
    if (scopes.some(scope => scope.cwd !== scopes[0].cwd)
      || (scopes.length === 2 && !sameScope(scopes[0], scopes[1]) && scopes.every(scope => scope.sessionPath !== null))) fail()
    const entries = selected.map(id => {
      const entry = this.entries.get(id)
      if (!entry || !scopes.some(scope => sameScope(scope, entry.scope))) fail()
      return entry
    })
    if (!Number.isSafeInteger(messageLength) || messageLength < 0
      || entries.reduce((n, entry) => n + entry.encoded, messageLength) > LIMITS.encodedCharacters) fail()
    this.check(owner, guard)
    return entries.map(entry => ({ type: 'image', mimeType: entry.receipt.mimeType, data: Buffer.from(entry.bytes).toString('base64') }))
  }
  /** Call on the original queue-edit result before serializing any G1 response.
   * An original runId is retry-idempotent; keep it until explicit release or
   * shutdown. A failed import leaves the parent's original result untouched. */
  importImages(owner: object, scopeValue: NativeConversationTarget, runId: string, images: readonly ImageContent[], guard: NativeAttachmentGuard, messageLength = 0): NativeAttachmentReceipt[] {
    this.check(owner, guard)
    const scope = target(scopeValue)
    if (typeof runId !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._:-]{0,511}$/.test(runId)) fail()
    const key = JSON.stringify([scope.cwd, scope.sessionPath, scope.sessionId, runId])
    if (Array.isArray(images) && images.length === 0) return []
    const existing = this.imported.get(key)
    if (existing) return existing.receipts.map(receipt => ({ ...receipt }))
    if (!Array.isArray(images) || images.length > LIMITS.count || this.imported.size >= LIMITS.editGroups) fail()
    if (!Number.isSafeInteger(messageLength) || messageLength < 0 || images.reduce((n, image) => n + (typeof image?.data === 'string' ? image.data.length : LIMITS.encodedCharacters + 1), messageLength) > LIMITS.encodedCharacters) fail()
    const entries = images.map((image, index) => {
      if (!image || image.type !== 'image' || !isNativeAttachmentMimeType(image.mimeType)) fail()
      const bytes = decodeImageBase64(image.data, LIMITS.bytes)
      if (!bytes) fail()
      return this.entry(scope, `Image ${index + 1}`, image.mimeType, bytes)
    })
    this.budget(scope, entries, messageLength)
    this.check(owner, guard)
    for (const entry of entries) this.entries.set(entry.receipt.id, entry)
    const receipts = entries.map(entry => ({ ...entry.receipt }))
    this.imported.set(key, { scope, receipts })
    return receipts.map(receipt => ({ ...receipt }))
  }
  /** Only the composition's positively prepared same-entity allocation may call this. */
  rebind(owner: object, from: NativeConversationTarget, to: NativeConversationTarget, guard: NativeAttachmentGuard): void {
    this.rebindWithRollback(owner, from, to, guard)
  }
  /** Synchronous receipt for the composition's invoke-boundary transaction.
   * Undo retains exact entries/scopes and performs no guard, IO or resource release. */
  rebindWithRollback(owner: object, from: NativeConversationTarget, to: NativeConversationTarget, guard: NativeAttachmentGuard, ids?: readonly string[]): () => void {
    this.check(owner, guard)
    const source = target(from), actual = target(to)
    if (source.cwd !== actual.cwd || (source.sessionPath !== null && !sameScope(source, actual))
      || actual.sessionPath === null || actual.sessionId === null) fail()
    const moving = ids === undefined
      ? [...this.entries.values()].filter(entry => sameScope(entry.scope, source))
      : validateNativeAttachmentIds(ids).map(id => {
        const entry = this.entries.get(id)
        if (!entry || (!sameScope(entry.scope, source) && !sameScope(entry.scope, actual))) fail()
        return entry
      }).filter(entry => !sameScope(entry.scope, actual))
    if (!moving.length) return () => {}
    const existing = [...this.entries.values()].filter(entry => sameScope(entry.scope, actual) && !moving.includes(entry))
    if (existing.length + moving.length > LIMITS.count || [...existing, ...moving].reduce((n,e) => n + e.encoded, 0) > LIMITS.encodedCharacters) fail()
    const changes = moving.map(entry => ({ entry, before: entry.scope, after: { ...actual } }))
    this.check(owner, guard)
    for (const change of changes) change.entry.scope = change.after
    return () => { for (const change of changes) change.entry.scope = change.before }
  }
  /** Private persistence port: copy admitted snapshots, never reopen source paths. */
  snapshot(owner: object, ids: unknown, scopeValue: NativeConversationTarget, guard: NativeAttachmentGuard): NativeAttachmentSnapshot[] {
    this.check(owner, guard)
    const scope = target(scopeValue)
    const result = validateNativeAttachmentIds(ids).map(id => {
      const entry = this.entries.get(id)
      if (!entry || !sameScope(entry.scope, scope)) fail()
      return { name: entry.receipt.name, mimeType: entry.receipt.mimeType, bytes: Uint8Array.from(entry.bytes) }
    })
    this.check(owner, guard)
    return result
  }
  /** Host-only dry run for rewind: no attachment IDs are admitted. */
  assertRewindCapacity(owner: object, scopeValue: NativeConversationTarget, snapshots: readonly NativeAttachmentSnapshot[],
    textBytes: number, guard: NativeAttachmentGuard): void {
    this.check(owner, guard)
    if (this.pending.size) fail()
    const scope = target(scopeValue)
    const encoded = snapshots.map(snapshot => ({ encoded: Math.ceil(snapshot.bytes.length / 3) * 4 }))
    this.budget(scope, encoded, textBytes)
  }
  /** All-or-nothing fresh admission; persisted IDs are never reused. */
  restore(owner: object, scopeValue: NativeConversationTarget, snapshots: readonly NativeAttachmentSnapshot[], guard: NativeAttachmentGuard): NativeAttachmentReceipt[] {
    this.check(owner, guard)
    const scope = target(scopeValue)
    if (!Array.isArray(snapshots) || snapshots.length > LIMITS.count) fail()
    const entries = snapshots.map(snapshot => {
      if (!snapshot || typeof snapshot.name !== 'string' || snapshot.name.length > 512 || snapshot.name.includes('\0')
        || !(snapshot.bytes instanceof Uint8Array) || snapshot.bytes.length < 1 || snapshot.bytes.length > LIMITS.bytes
        || !isNativeAttachmentMimeType(snapshot.mimeType)) fail()
      return this.entry(scope, snapshot.name, snapshot.mimeType, Uint8Array.from(snapshot.bytes))
    })
    this.budget(scope, entries)
    this.check(owner, guard)
    for (const entry of entries) this.entries.set(entry.receipt.id, entry)
    return entries.map(entry => ({ ...entry.receipt }))
  }
  retire(): void { this.retired = true }
  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
    this.entries.clear()
    this.imported.clear()
    if (this.unknownClose) throw new Error('Native attachment FD closure unconfirmed')
  }
}

// lstat/realpath checks and final O_NOFOLLOW opens are defense in depth. They
// retain directory-race/hard-link limitations of the existing image reader;
// they provide no OS sandbox or provenance guarantee. No ComputerUse input.
