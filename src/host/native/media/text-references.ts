import { randomUUID } from 'node:crypto'
import type { NativeAttachmentStore } from './attachments'
import { isNativeReferencePath } from '../../../shared/desktop-protocol/native-references'
import { constants } from 'node:fs'
import * as fs from 'node:fs/promises'
import { basename, dirname, isAbsolute, parse, resolve } from 'node:path'
import { TextDecoder } from 'node:util'
import type { ImageInputFileHandle, ImageInputFileStat, ImageInputFileSystem } from '../../../main/agent/image-inputs'
import { parseNativeConversationParams, type NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import {
  NATIVE_TEXT_REFERENCE_LIMITS as LIMITS, parseNativeTextReferenceParams, validateNativeTextReferenceIds,
  type NativeTextReferenceReceipt
} from '../../../shared/desktop-protocol/native-text-references'

export type NativeTextReferenceGuard = () => void
/** HOST ONLY: complete frozen reference content, excluded from G1. */
export interface NativeTextReferenceSnapshot { name: string; path: string; content: string }
interface Entry { scope: NativeConversationTarget; receipt: NativeTextReferenceReceipt; content: string; cost: number }
const localFiles: ImageInputFileSystem = {
  realpath: path => fs.realpath(path),
  lstat: path => fs.lstat(path, { bigint: true }),
  open: async (path, flags) => {
    const handle = await fs.open(path, flags)
    return { stat: () => handle.stat({ bigint: true }), read: (bytes, offset, length, position) => handle.read(bytes, offset, length, position), close: () => handle.close() }
  }
}
function fail(): never { throw new Error('Native text reference operation rejected') }
const sameScope = (a: NativeConversationTarget, b: NativeConversationTarget): boolean =>
  a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId
function target(value: NativeConversationTarget): NativeConversationTarget {
  const result = parseNativeConversationParams('conversation.select', JSON.stringify({ target: value })).target
  if (!isAbsolute(result.cwd) || resolve(result.cwd) !== result.cwd || (result.sessionPath !== null && !isAbsolute(result.sessionPath))) fail()
  return result
}
function identity(stat: ImageInputFileStat): string {
  if ([stat.dev, stat.ino].some(value => typeof value !== 'bigint' && !Number.isSafeInteger(value))) fail()
  return `${stat.dev}:${stat.ino}`
}
function stamp(stat: ImageInputFileStat): string {
  if (!stat.isFile() || stat.isSymbolicLink() || stat.size < 0 || stat.size > LIMITS.bytes
    || [stat.size, stat.mtimeNs, stat.ctimeNs].some(value => typeof value !== 'bigint' && !Number.isSafeInteger(value))) fail()
  return `${identity(stat)}:${stat.size}:${stat.mtimeNs}:${stat.ctimeNs}`
}
function block(entry: Pick<Entry, 'receipt' | 'content'>): string {
  return `[文件参考 @${entry.receipt.name.replace(/\s+/g, '_')}]\n<reference-content>\n${entry.content}\n</reference-content>`
}

/** Private, bounded Node snapshots. Metadata receipts carry no source text.
 * No SDK, authentication, model, network or input writes. Text is inert data.
 * Composition alone grants interactive access and checks the final combined
 * UTF-8 message bytes plus image base64 against the shared 24 MiB budget.
 */
export class NativeTextReferenceStore {
  private retired = false
  private readonly entries = new Map<string, Entry>()
  private readonly pending = new Set<Promise<unknown>>()
  private readonly unknownClosures = new Map<ImageInputFileHandle, Promise<void>>()
  constructor(private readonly owner: object, private readonly files: ImageInputFileSystem = localFiles) {
    if (!owner || typeof owner !== 'object') fail()
  }
  private check(owner: object, guard: NativeTextReferenceGuard): void {
    if (owner !== this.owner || this.retired || this.unknownClosures.size || typeof guard !== 'function') fail()
    guard()
    if (this.retired || this.unknownClosures.size) fail()
  }
  hasPending(): boolean { return this.pending.size > 0 || this.unknownClosures.size > 0 }
  private budget(scope: NativeConversationTarget, extra: readonly Entry[]): void {
    const all = [...this.entries.values(), ...extra]
    const scoped = all.filter(entry => sameScope(entry.scope, scope))
    if (all.length > LIMITS.groups * LIMITS.count || scoped.length > LIMITS.count
      || all.reduce((n, entry) => n + entry.cost, 0) > LIMITS.groups * LIMITS.messageBytes
      || scoped.reduce((n, entry) => n + entry.cost, 0) > LIMITS.messageBytes) fail()
  }
  private async directories(path: string, check: () => void): Promise<string[]> {
    const paths: string[] = []
    for (let current = dirname(path); ; current = dirname(current)) {
      paths.unshift(current)
      if (current === parse(current).root) break
    }
    const stamps: string[] = []
    for (const parent of paths) {
      const before = await this.files.lstat(parent); check()
      if (!before.isDirectory() || before.isSymbolicLink()) fail()
      const canonical = await this.files.realpath(parent); check()
      if (canonical !== parent) fail()
      const after = await this.files.lstat(parent); check()
      if (!after.isDirectory() || after.isSymbolicLink() || identity(before) !== identity(after)) fail()
      stamps.push(identity(before))
    }
    return stamps
  }
  private async read(path: string, check: () => void): Promise<Uint8Array> {
    if (!Number.isSafeInteger(constants.O_NOFOLLOW) || constants.O_NOFOLLOW <= 0
      || !Number.isSafeInteger(constants.O_NONBLOCK) || constants.O_NONBLOCK <= 0) fail()
    const parents = await this.directories(path, check); check()
    const before = await this.files.lstat(path); check()
    const expected = stamp(before)
    const canonical = await this.files.realpath(path); check()
    if (canonical !== path) fail()
    let handle: ImageInputFileHandle | undefined
    try {
      // Retain the actual late-opened handle before checking owner/selection.
      handle = await this.files.open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK); check()
      const opened = await handle.stat(); check()
      if (stamp(opened) !== expected) fail()
      const bytes = new Uint8Array(Number(before.size))
      let position = 0
      while (position < bytes.length) {
        const length = Math.min(64 * 1024, bytes.length - position)
        const { bytesRead } = await handle.read(bytes, position, length, position); check()
        if (!Number.isSafeInteger(bytesRead) || bytesRead < 1 || bytesRead > length) fail()
        position += bytesRead
      }
      const eof = await handle.read(new Uint8Array(1), 0, 1, position); check()
      if (eof.bytesRead !== 0) fail()
      const afterFd = await handle.stat(); check()
      const afterPath = await this.files.lstat(path); check()
      const afterCanonical = await this.files.realpath(path); check()
      const afterParents = await this.directories(path, check); check()
      const finalFd = await handle.stat(); check()
      if ([afterFd, afterPath, finalFd].some(value => stamp(value) !== expected) || afterCanonical !== path
        || JSON.stringify(afterParents) !== JSON.stringify(parents)) fail()
      return bytes
    } finally {
      if (handle) {
        const owned = handle
        const closing = Promise.resolve().then(() => owned.close())
        try { await closing }
        catch {
          this.unknownClosures.set(owned, closing)
          throw new Error('Native text reference FD closure unconfirmed')
        }
        check()
      }
    }
  }
  prepare(owner: object, raw: unknown, guard: NativeTextReferenceGuard): Promise<{ target: NativeConversationTarget; reference: NativeTextReferenceReceipt }> {
    this.check(owner, guard)
    const params = parseNativeTextReferenceParams('references.prepare', raw)
    if (!isNativeReferencePath(params.path)) fail()
    const scope = target(params.target)
    if (this.hasPending()) fail()
    this.budget(scope, [])
    if (this.entries.size >= LIMITS.groups * LIMITS.count
      || [...this.entries.values()].filter(entry => sameScope(entry.scope, scope)).length >= LIMITS.count) fail()
    const operation = (async () => {
      const check = () => this.check(owner, guard)
      try {
        const bytes = await this.read(resolve(scope.cwd, params.path), check); check()
        const content = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(bytes)
        if (content.includes('\0')) fail()
        const receipt: NativeTextReferenceReceipt = { id: `reference-${randomUUID()}`, name: basename(params.path), path: params.path, byteLength: bytes.length, mimeType: 'text/plain' }
        const entry: Entry = { scope: { ...scope }, receipt, content, cost: 0 }
        entry.cost = Buffer.byteLength(block(entry), 'utf8') + 2
        this.budget(scope, [entry]); check()
        this.entries.set(receipt.id, entry)
        return { target: scope, reference: { ...receipt } }
      } catch { throw new Error(this.unknownClosures.size ? 'Native text reference FD closure unconfirmed' : 'Native text reference preparation rejected') }
    })()
    this.pending.add(operation)
    void operation.then(() => this.pending.delete(operation), () => this.pending.delete(operation))
    return operation
  }
  release(owner: object, raw: unknown, guard: NativeTextReferenceGuard): { target: NativeConversationTarget } {
    this.check(owner, guard)
    const params = parseNativeTextReferenceParams('references.release', raw)
    const scope = target(params.target)
    for (const id of params.ids) {
      const entry = this.entries.get(id)
      if (entry && !sameScope(entry.scope, scope)) fail()
    }
    this.check(owner, guard)
    for (const id of params.ids) this.entries.delete(id)
    return { target: scope }
  }
  resolve(owner: object, ids: unknown, candidateScopes: readonly NativeConversationTarget[], guard: NativeTextReferenceGuard, message: string): string {
    this.check(owner, guard)
    const selected = validateNativeTextReferenceIds(ids)
    if (typeof message !== 'string' || !Array.isArray(candidateScopes) || candidateScopes.length < 1 || candidateScopes.length > 2) fail()
    const scopes = candidateScopes.map(target)
    if (scopes.some(scope => scope.cwd !== scopes[0].cwd)
      || (scopes.length === 2 && !sameScope(scopes[0], scopes[1]) && scopes.every(scope => scope.sessionPath !== null))) fail()
    if (Buffer.byteLength(message, 'utf8') > LIMITS.messageBytes) fail()
    const parts = selected.map(id => {
      const entry = this.entries.get(id)
      if (!entry || !scopes.some(scope => sameScope(entry.scope, scope))) fail()
      return block(entry)
    })
    const result = [message, ...parts].filter(Boolean).join('\n\n')
    if (Buffer.byteLength(result, 'utf8') > LIMITS.messageBytes) fail()
    this.check(owner, guard)
    return result
  }
  rebind(owner: object, from: NativeConversationTarget, to: NativeConversationTarget, guard: NativeTextReferenceGuard): void {
    this.rebindWithRollback(owner, from, to, guard)
  }
  /** Exact-entry, memory-only undo for the synchronous invoke-boundary transaction. */
  rebindWithRollback(owner: object, from: NativeConversationTarget, to: NativeConversationTarget, guard: NativeTextReferenceGuard, ids?: readonly string[]): () => void {
    this.check(owner, guard)
    const source = target(from), actual = target(to)
    if (source.cwd !== actual.cwd || (source.sessionPath !== null && !sameScope(source, actual))
      || actual.sessionPath === null || actual.sessionId === null) fail()
    const moving = ids === undefined
      ? [...this.entries.values()].filter(entry => sameScope(entry.scope, source))
      : validateNativeTextReferenceIds(ids).map(id => {
        const entry = this.entries.get(id)
        if (!entry || (!sameScope(entry.scope, source) && !sameScope(entry.scope, actual))) fail()
        return entry
      }).filter(entry => !sameScope(entry.scope, actual))
    if (!moving.length) return () => {}
    const existing = [...this.entries.values()].filter(entry => sameScope(entry.scope, actual) && !moving.includes(entry))
    if (existing.length + moving.length > LIMITS.count || [...existing, ...moving].reduce((n, entry) => n + entry.cost, 0) > LIMITS.messageBytes) fail()
    const changes = moving.map(entry => ({ entry, before: entry.scope, after: { ...actual } }))
    this.check(owner, guard)
    for (const change of changes) change.entry.scope = change.after
    return () => { for (const change of changes) change.entry.scope = change.before }
  }
  consume(owner: object, ids: unknown, guard: NativeTextReferenceGuard): void {
    this.check(owner, guard)
    const selected = validateNativeTextReferenceIds(ids)
    if (selected.some(id => !this.entries.has(id))) fail()
    this.check(owner, guard)
    for (const id of selected) this.entries.delete(id)
  }
  snapshot(owner: object, ids: unknown, scopeValue: NativeConversationTarget, guard: NativeTextReferenceGuard): NativeTextReferenceSnapshot[] {
    this.check(owner, guard)
    const scope = target(scopeValue)
    const result = validateNativeTextReferenceIds(ids).map(id => {
      const entry = this.entries.get(id)
      if (!entry || !sameScope(entry.scope, scope)) fail()
      return { name: entry.receipt.name, path: entry.receipt.path, content: entry.content }
    })
    this.check(owner, guard)
    return result
  }
  restore(owner: object, scopeValue: NativeConversationTarget, snapshots: readonly NativeTextReferenceSnapshot[], guard: NativeTextReferenceGuard): NativeTextReferenceReceipt[] {
    this.check(owner, guard)
    const scope = target(scopeValue)
    if (!Array.isArray(snapshots) || snapshots.length > LIMITS.count) fail()
    const entries = snapshots.map(snapshot => {
      if (!snapshot || typeof snapshot.name !== 'string' || snapshot.name.length > 512 || snapshot.name.includes('\0')
        || !isNativeReferencePath(snapshot.path) || typeof snapshot.content !== 'string' || snapshot.content.includes('\0')
        || Buffer.byteLength(snapshot.content, 'utf8') > LIMITS.bytes) fail()
      const receipt: NativeTextReferenceReceipt = { id: `reference-${randomUUID()}`, name: snapshot.name,
        path: snapshot.path, byteLength: Buffer.byteLength(snapshot.content, 'utf8'), mimeType: 'text/plain' }
      const entry: Entry = { scope: { ...scope }, receipt, content: snapshot.content, cost: 0 }
      entry.cost = Buffer.byteLength(block(entry), 'utf8') + 2
      return entry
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
    if (this.unknownClosures.size) throw new Error('Native text reference FD closure unconfirmed')
  }
}

export type NativeInputIds = { attachmentIds: readonly string[]; referenceIds: readonly string[] }

/** Commit only this invocation's IDs. A second-store or final guard rejection
 * restores the captured entries without rescanning either scope. */
export function rebindNativeInputScopes(
  attachments: Pick<NativeAttachmentStore, 'rebindWithRollback'>,
  references: Pick<NativeTextReferenceStore, 'rebindWithRollback'>,
  owner: object, logical: NativeConversationTarget, actual: NativeConversationTarget, guard: () => void, ids: NativeInputIds
): void {
  const rollbackAttachments = attachments.rebindWithRollback(owner, logical, actual, guard, ids.attachmentIds)
  let rollbackReferences: (() => void) | undefined
  try {
    rollbackReferences = references.rebindWithRollback(owner, logical, actual, guard, ids.referenceIds)
    guard()
  } catch (error) {
    rollbackReferences?.()
    rollbackAttachments()
    throw error
  }
}

// Final no-follow opens and directory stamps retain the existing reader's
// directory-race/hard-link limitations; they provide no OS sandbox guarantee.
