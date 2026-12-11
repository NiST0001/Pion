import { randomUUID } from 'node:crypto'
import type { NativeAttachmentStore } from './attachments'
import { isNativeReferencePath } from '../../../shared/desktop-protocol/native-references'
import * as fs from 'node:fs/promises'
import { basename, isAbsolute, resolve } from 'node:path'
import { TextDecoder } from 'node:util'
import { readImageInputFile, type ImageInputFileSystem } from '../../../main/agent/image-inputs'
import { parseNativeConversationParams, type NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import {
  parseNativeTextReferenceParams, validateNativeTextReferenceIds,
  type NativeTextReferenceReceipt
} from '../../../shared/desktop-protocol/native-text-references'
import { rebindMediaScope, sameScope } from './scope-rebind'

export type NativeTextReferenceGuard = () => void
/** HOST ONLY: complete frozen reference content, excluded from G1. */
export interface NativeTextReferenceSnapshot { name: string; path: string; content: string }
interface Entry { scope: NativeConversationTarget; receipt: NativeTextReferenceReceipt; content: string }
const localFiles: ImageInputFileSystem = {
  realpath: path => fs.realpath(path),
  lstat: path => fs.lstat(path, { bigint: true }),
  open: async (path, flags) => {
    const handle = await fs.open(path, flags)
    return { stat: () => handle.stat({ bigint: true }), read: (bytes, offset, length, position) => handle.read(bytes, offset, length, position), close: () => handle.close() }
  }
}
function fail(): never { throw new Error('Native text reference operation rejected') }
function target(value: NativeConversationTarget): NativeConversationTarget {
  const result = parseNativeConversationParams('conversation.select', JSON.stringify({ target: value })).target
  if (!isAbsolute(result.cwd) || resolve(result.cwd) !== result.cwd || (result.sessionPath !== null && !isAbsolute(result.sessionPath))) fail()
  return result
}
function block(entry: Pick<Entry, 'receipt' | 'content'>): string {
  return `[文件参考 @${entry.receipt.name.replace(/\s+/g, '_')}]\n<reference-content>\n${entry.content}\n</reference-content>`
}

/** Private Node snapshots. Metadata receipts carry no source text.
 * No SDK, authentication, model, network or input writes. Text is inert data.
 * Composition alone grants interactive access; actual SDK/wire errors remain local.
 */
export class NativeTextReferenceStore {
  private retired = false
  private readonly entries = new Map<string, Entry>()
  private readonly pending = new Set<Promise<unknown>>()
  constructor(private readonly owner: object, private readonly files: ImageInputFileSystem = localFiles) {
    if (!owner || typeof owner !== 'object') fail()
  }
  private check(owner: object, guard: NativeTextReferenceGuard): void {
    if (owner !== this.owner || this.retired || typeof guard !== 'function') fail()
    guard()
    if (this.retired) fail()
  }
  hasPending(): boolean { return this.pending.size > 0 }
  private read(path: string, check: () => void): Promise<Uint8Array> {
    return readImageInputFile(path, this.files, check)
  }
  prepare(owner: object, raw: unknown, guard: NativeTextReferenceGuard): Promise<{ target: NativeConversationTarget; reference: NativeTextReferenceReceipt }> {
    this.check(owner, guard)
    const params = parseNativeTextReferenceParams('references.prepare', raw)
    if (!isNativeReferencePath(params.path)) fail()
    const scope = target(params.target)
    const operation = (async () => {
      const check = () => this.check(owner, guard)
      try {
        const bytes = await this.read(resolve(scope.cwd, params.path), check); check()
        const content = new TextDecoder('utf-8').decode(bytes)
        const receipt: NativeTextReferenceReceipt = { id: `reference-${randomUUID()}`, name: basename(params.path), path: params.path, byteLength: bytes.length, mimeType: 'text/plain' }
        const entry: Entry = { scope: { ...scope }, receipt, content }
        check()
        this.entries.set(receipt.id, entry)
        return { target: scope, reference: { ...receipt } }
      } catch { throw new Error('Native text reference preparation rejected') }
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
    const parts = selected.map(id => {
      const entry = this.entries.get(id)
      if (!entry || !scopes.some(scope => sameScope(entry.scope, scope))) fail()
      return block(entry)
    })
    const result = [message, ...parts].filter(Boolean).join('\n\n')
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
    return rebindMediaScope(this.entries, source, actual, {
      selectIds: ids === undefined ? undefined : () => validateNativeTextReferenceIds(ids),
      assertBudget: () => {},
      beforeCommit: () => this.check(owner, guard),
      fail
    })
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
    if (!Array.isArray(snapshots)) fail()
    const entries = snapshots.map(snapshot => {
      if (!snapshot || typeof snapshot.name !== 'string' || snapshot.name.includes('\0')
        || !isNativeReferencePath(snapshot.path) || typeof snapshot.content !== 'string') fail()
      const receipt: NativeTextReferenceReceipt = { id: `reference-${randomUUID()}`, name: snapshot.name,
        path: snapshot.path, byteLength: Buffer.byteLength(snapshot.content, 'utf8'), mimeType: 'text/plain' }
      const entry: Entry = { scope: { ...scope }, receipt, content: snapshot.content }
      return entry
    })
    this.check(owner, guard)
    for (const entry of entries) this.entries.set(entry.receipt.id, entry)
    return entries.map(entry => ({ ...entry.receipt }))
  }
  retire(): void { this.retired = true }
  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
    this.entries.clear()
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
