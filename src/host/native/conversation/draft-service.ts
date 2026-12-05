import { randomUUID } from 'node:crypto'
import { parseDesktopJson } from '../../../shared/desktop-protocol/handshake'
import { parseNativeConversationParams, type NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { nativeDraftKeyId, parseNativeDraftListParams, parseNativeDraftParams, type NativeDraftListPage, type NativeDraftMethod, type NativeDraftKey, type NativeDraftWriteReceipt } from '../../../shared/desktop-protocol/native-drafts'
import type { NativeAttachmentReceipt } from '../../../shared/desktop-protocol/native-attachments'
import type { NativeTextReferenceReceipt } from '../../../shared/desktop-protocol/native-text-references'
import type { NativeDraftSnapshot, NativeDraftStore } from './draft-store'
import type { NativeAttachmentStore } from '../media/attachments'
import type { NativeTextReferenceStore } from '../media/text-references'
import { nativeDisplayPayload } from './display-payload'

export interface NativeDraftServicePorts {
  store: Pick<NativeDraftStore, 'load' | 'save' | 'clear' | 'discardLocal' | 'list' | 'hasPending'>
  attachments: Pick<NativeAttachmentStore, 'snapshot' | 'restore' | 'release'>
  textReferences: Pick<NativeTextReferenceStore, 'snapshot' | 'restore' | 'release'>
  owner: { assertCurrent(): void }
  selectedTarget(): NativeConversationTarget | null
  canonicalTarget(target: NativeConversationTarget): NativeConversationTarget
  assertSelected(target: NativeConversationTarget): () => void
}
export interface NativeDraftDisplay extends NativeDraftWriteReceipt {
  target: NativeConversationTarget
  text: string
  attachments: NativeAttachmentReceipt[]
  references: NativeTextReferenceReceipt[]
}
export type NativeDraftServiceResult = NativeDraftDisplay | NativeDraftListPage | (NativeDraftWriteReceipt & { target?: NativeConversationTarget })
interface SelectionReceipt {
  target: NativeConversationTarget
  scope: NativeConversationTarget
  live: boolean
  writable: boolean
  loadGeneration: number
  attemptedLoad?: string
  key?: NativeDraftKey
  revision?: number
  acceptedClear?: { target: NativeConversationTarget }
}
function fail(): never { throw new Error('Native draft source rejected') }
function sameSnapshot(a: NativeDraftSnapshot | undefined, b: NativeDraftSnapshot | null): boolean {
  return !!a && !!b && a.text === b.text && a.attachments.length === b.attachments.length && a.references.length === b.references.length
    && a.attachments.every((v, i) => { const other = b.attachments[i]; return v.name === other.name && v.mimeType === other.mimeType
      && Buffer.from(v.bytes).equals(Buffer.from(other.bytes)) })
    && a.references.every((v, i) => { const other = b.references[i]; return v.name === other.name && v.path === other.path && v.content === other.content })
}
const sameScope = (a: NativeConversationTarget | NativeDraftKey, b: NativeConversationTarget | NativeDraftKey): boolean =>
  a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId
const sameTarget = (a: NativeConversationTarget, b: NativeConversationTarget): boolean => sameScope(a, b) && a.selectionRevision === b.selectionRevision
function target(value: unknown): NativeConversationTarget {
  const result = parseNativeConversationParams('conversation.select', JSON.stringify({ target: value })).target
  if (Buffer.byteLength(JSON.stringify(result), 'utf8') > 12 * 1024) fail()
  return result
}

/** Host-only admission. selected/acceptedSend are composition callbacks, never RPC methods.
 * Hidden composers retain their original loaded receipt; selecting the same scope
 * with a new revision retires its old incarnation (local null-target keys retire
 * at load/bind, once their stable identity is known). Metadata bind replaces only
 * draft authority and never restores input or generates snapshot IDs. Only a host-accepted Send
 * carries its original key's clear-only authority into a fresh actual selection.
 * The injected Store owns all FS
 * pending, shutdown and profile participation. This adapter acquires no lock.
 */
export function createNativeDraftService(ports: NativeDraftServicePorts) {
  let retired = false
  let selected: SelectionReceipt | undefined
  const receipts = new Set<SelectionReceipt>()
  const keys = new Map<string, SelectionReceipt>()
  // Connection-private evidence, retained across same-conversation incarnations.
  // The peer supplies a stable key, never an old source receipt.
  const loadedKeys = new Map<string, SelectionReceipt>()
  const uncertainWrites = new Map<string, { revision: number; clear: boolean; snapshot?: NativeDraftSnapshot }>()
  const pending = new Set<Promise<unknown>>()
  const clearingAllocations = new Set<string>()
  const discarding = new Set<string>()
  const discarded = new Set<string>()
  // Captured display metadata only; explicit discard suppresses an old row
  // without changing cursor positions. Writes still use the Store's latest CAS.
  let listing: { rows: NativeDraftWriteReceipt[]; position: number; cursor: string | null } | undefined
  // Index only the local rows actually returned, not the private paginated suffix.
  const listedLocalRevisions = new Map<string, number>()
  const owner = (): void => { ports.owner.assertCurrent(); if (retired) fail() }
  const source = (receipt: SelectionReceipt): void => {
    owner()
    if (!receipt.live || (receipt.key && keys.get(nativeDraftKeyId(receipt.key)) !== receipt)) fail()
  }
  const current = (receipt: SelectionReceipt): (() => void) => {
    const guard = ports.assertSelected(receipt.target)
    return () => {
      source(receipt); guard()
      const active = ports.selectedTarget()
      if (selected !== receipt || !active || !sameScope(active, receipt.scope) || active.selectionRevision !== receipt.target.selectionRevision) fail()
    }
  }
  function selectedTarget(value: NativeConversationTarget): void {
    owner()
    const intent = target(value)
    ports.assertSelected(intent)()
    const active = ports.selectedTarget()
    const scope = target(ports.canonicalTarget(intent))
    if (!active || !sameTarget(active, scope)) fail()
    if (selected?.live && sameTarget(selected.target, intent)) { selected.scope = scope; return }
    for (const receipt of receipts) {
      if (receipt.acceptedClear && sameScope(receipt.acceptedClear.target, scope)) {
        // New clears need this target. An already admitted allocation clear
        // retains the same private Send receipt and its original reply target.
        receipt.acceptedClear.target = scope
        continue
      }
      // Null targets share a cwd; their distinct local keys become known only
      // at load/bind. Retire that key there, preserving other hidden local drafts.
      if (!receipt.acceptedClear && receipt.key && (!sameScope(receipt.target, intent) || intent.sessionPath === null)) continue
      receipt.live = false
      receipts.delete(receipt)
      if (receipt.key && keys.get(nativeDraftKeyId(receipt.key)) === receipt) keys.delete(nativeDraftKeyId(receipt.key))
    }
    selected = { target: intent, scope, live: true, writable: true, loadGeneration: 0 }
    receipts.add(selected)
  }
  async function execute(method: NativeDraftMethod | 'drafts.list', raw: unknown): Promise<NativeDraftServiceResult> {
    owner()
    if (method === 'drafts.list') {
      const params = parseNativeDraftListParams(raw)
      let snapshot = listing
      if (params === null) {
        snapshot = { rows: [], position: 0, cursor: null }
        listing = snapshot // Retire old cursors before awaiting actual Store work.
        const captured = snapshot
        const guard = () => { owner(); if (listing !== captured) fail() }
        const rows = await ports.store.list(guard)
        guard()
        captured.rows = rows.map(row => ({ key: { ...row.key }, revision: row.revision, present: row.present }))
      } else if (!snapshot || params.cursor !== snapshot.cursor) fail()
      if (!snapshot) fail()
      owner()
      const rows: NativeDraftWriteReceipt[] = []
      const cursor = `draft-list-${randomUUID()}`
      let position = snapshot.position
      while (position < snapshot.rows.length) {
        if (discarded.has(nativeDraftKeyId(snapshot.rows[position].key))) { position++; continue }
        const candidate = [...rows, snapshot.rows[position]]
        // Charge the real display projector, including full response envelope.
        // Reserve a cursor even for a final page; no path/identity clipping.
        try { nativeDisplayPayload({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true,
          value: { drafts: candidate, nextCursor: cursor } }) } catch (error) {
          if (!rows.length) throw error
          break
        }
        rows.push(snapshot.rows[position++])
      }
      const nextCursor = position < snapshot.rows.length ? cursor : null
      for (const row of rows) {
        if (row.present && row.key.localDraftId !== null) listedLocalRevisions.set(nativeDraftKeyId(row.key), row.revision)
      }
      snapshot.position = position; snapshot.cursor = nextCursor
      return { drafts: rows, nextCursor }
    }
    if (method === 'drafts.discardLocal') {
      const params = parseNativeDraftParams(method, raw)
      const id = nativeDraftKeyId(params.key)
      if (discarding.has(id) || discarded.has(id) || clearingAllocations.has(id) || uncertainWrites.has(id)) fail()
      const { expectedRevision } = params
      if (expectedRevision !== 0 && loadedKeys.get(id)?.revision !== expectedRevision
        && listedLocalRevisions.get(id) !== expectedRevision) fail()
      // All on-disk records (including tombstones) have positive revisions.
      // CAS 0 can only succeed through the Store's absence no-op.
      discarding.add(id)
      const guard = () => { owner(); if (keys.get(id)?.acceptedClear || uncertainWrites.has(id)) fail() }
      try {
        const result = await ports.store.discardLocal(raw, guard)
        discarded.add(id)
        const receipt = keys.get(id)
        if (receipt) { receipt.live = false; receipts.delete(receipt); keys.delete(id) }
        loadedKeys.delete(id); listedLocalRevisions.delete(id)
        return result
      } finally { discarding.delete(id) }
    }
    const parsed = parseDesktopJson(raw, method === 'drafts.save' && typeof raw === 'string' ? Math.max(192 * 1024, raw.length) : 192 * 1024)
    if (!parsed.ok || !parsed.value || typeof parsed.value !== 'object' || Array.isArray(parsed.value)) fail()
    const { target: targetValue, ...rest } = parsed.value as Record<string, unknown>
    const intent = target(targetValue)
    const params = parseNativeDraftParams(method, JSON.stringify(rest))
    const id = nativeDraftKeyId(params.key)
    const available = () => { if (discarding.has(id) || discarded.has(id)) fail() }
    available()
    if (method === 'drafts.load' || method === 'drafts.bind') {
      const receipt = selected
      if (!receipt || !sameTarget(intent, receipt.target) || !sameScope(params.key, intent)) fail()
      const selectedGuard = current(receipt)
      const guard = () => { available(); selectedGuard() }; guard()
      if (receipt.key && nativeDraftKeyId(receipt.key) !== id) fail()
      // Metadata bind may recover an existing persisted identity, or a local key
      // previously admitted by this connection. It grants draft-only authority.
      if (method === 'drafts.bind' && !loadedKeys.has(id) && receipt.attemptedLoad !== id && params.key.sessionPath === null) fail()
      // A settled initial load may be retried as metadata-only after editing.
      // This records identity alone and grants no write or restore authority.
      receipt.attemptedLoad = id
      const loaded = await ports.store.load(params.key, guard)
      guard()
      const scope = target(ports.canonicalTarget(intent))
      if (nativeDraftKeyId(loaded.key) !== id || !Number.isSafeInteger(loaded.revision) || loaded.revision < 0
        || loaded.present !== (loaded.snapshot !== null)) fail()
      if (method === 'drafts.bind') {
        const uncertain = uncertainWrites.get(id)
        const previousSource = loadedKeys.get(id)
        if (!uncertain && previousSource && loaded.revision !== previousSource.revision) fail()
        if (uncertain && loaded.revision !== uncertain.revision) {
          // A post-rename guard can retire the RPC's reply. Reconcile that exact
          // private attempted snapshot; metadata alone grants no replay authority.
          if (loaded.revision !== uncertain.revision + 1) fail()
          if (uncertain.clear ? loaded.present : !sameSnapshot(uncertain.snapshot, loaded.snapshot)) fail()
        }
        uncertainWrites.delete(id)
        const previous = keys.get(id)
        if (previous && previous !== receipt) { previous.live = false; receipts.delete(previous) }
        receipt.loadGeneration += 1
        receipt.key = { ...loaded.key }; receipt.revision = loaded.revision; receipt.scope = scope
        receipt.writable = true; receipt.acceptedClear = undefined
        keys.set(id, receipt); loadedKeys.set(id, receipt)
        // No restore: the existing Entity owns current text/IME/chips. Snapshot
        // IDs already owned in the same conversation remain valid by Store scope.
        return { key: loaded.key, revision: loaded.revision, present: loaded.present, target: intent }
      }
      // Charge the exact G1 display shape before either Store publishes fresh IDs.
      // Keep its shared transport budgets; draft text has no separate character cap.
      // All generated IDs have the same fixed ASCII length; numeric receipt
      // fields have the display projector's constant scalar cost.
      const placeholder = '00000000-0000-4000-8000-000000000000'
      nativeDisplayPayload({ key: loaded.key, revision: loaded.revision, present: loaded.present, target: intent,
        text: { textReceipt: `text-${placeholder}` },
        attachments: loaded.snapshot?.attachments.map(a => ({ id: `attachment-${placeholder}`, name: a.name,
          mimeType: a.mimeType, width: 1, height: 1, byteLength: a.bytes.length })) ?? [],
        references: loaded.snapshot?.references.map(r => ({ id: `reference-${placeholder}`, name: r.name,
          path: r.path, mimeType: 'text/plain', byteLength: Buffer.byteLength(r.content, 'utf8') })) ?? [] })
      // Editable text is delivered separately through the private segmented lane.
      let attachments: NativeAttachmentReceipt[] = []
      let references: NativeTextReferenceReceipt[] = []
      try {
        if (loaded.snapshot) {
          attachments = ports.attachments.restore(ports.owner, scope, loaded.snapshot.attachments, guard)
          references = ports.textReferences.restore(ports.owner, scope, loaded.snapshot.references, guard)
        }
        guard()
      } catch (error) {
        // Synchronous admission has no external work. Roll back fresh IDs using
        // the original owner/scope even if its publication guard just retired.
        if (references.length) ports.textReferences.release(ports.owner, JSON.stringify({ target: scope, ids: references.map(r => r.id) }), () => {})
        if (attachments.length) ports.attachments.release(ports.owner, JSON.stringify({ target: scope, ids: attachments.map(a => a.id) }), () => {})
        throw error
      }
      const previous = keys.get(id)
      if (previous && previous !== receipt) { previous.live = false; receipts.delete(previous) }
      receipt.loadGeneration += 1
      receipt.key = { ...loaded.key }; receipt.revision = loaded.revision; receipt.scope = scope
      receipt.writable = true; receipt.acceptedClear = undefined
      keys.set(id, receipt); loadedKeys.set(id, receipt); uncertainWrites.delete(id)
      return { key: loaded.key, revision: loaded.revision, present: loaded.present, target: intent,
        text: loaded.snapshot?.text ?? '', attachments, references }
    }
    const expectedRevision = 'expectedRevision' in params ? params.expectedRevision : fail()
    const receipt = keys.get(id)
    if (!receipt || !receipt.key || receipt.revision !== expectedRevision) fail()
    source(receipt)
    const accepted = receipt.acceptedClear
    const acceptedClear = method === 'drafts.clear' && accepted && sameTarget(intent, accepted.target)
    if (accepted && !acceptedClear) fail()
    if (!sameTarget(intent, receipt.target) && !acceptedClear) fail()
    if (!sameScope(params.key, intent) && !acceptedClear) fail()
    const allocation = acceptedClear && params.key.localDraftId !== null && intent.sessionPath !== null ? accepted : undefined
    if (allocation && clearingAllocations.has(id)) fail()
    const loadGeneration = receipt.loadGeneration
    const guard = () => {
      source(receipt)
      if (receipt.loadGeneration !== loadGeneration) fail()
      if (method === 'drafts.save' && !receipt.writable) fail()
      if (method === 'drafts.clear') {
        const currentClear = receipt.acceptedClear
        if (allocation ? currentClear !== allocation
          : currentClear ? !sameTarget(intent, currentClear.target) : !receipt.writable) fail()
      }
    }
    guard()
    if (allocation) clearingAllocations.add(id)
    let result: NativeDraftWriteReceipt
    const attempt: { revision: number; clear: boolean; snapshot?: NativeDraftSnapshot } = {
      revision: expectedRevision, clear: method === 'drafts.clear'
    }
    try {
      if (method === 'drafts.save') {
        result = await ports.store.save(JSON.stringify(rest), (p, g) => {
          const inputs = {
            attachments: ports.attachments.snapshot(ports.owner, p.attachmentIds, receipt.scope, g),
            references: ports.textReferences.snapshot(ports.owner, p.referenceIds, receipt.scope, g)
          }
          attempt.snapshot = { text: p.text,
            attachments: inputs.attachments.map(a => ({ ...a, bytes: Uint8Array.from(a.bytes) })),
            references: inputs.references.map(r => ({ ...r })) }
          return inputs
        }, guard)
      } else result = await ports.store.clear(JSON.stringify(rest), guard)
    } catch (error) {
      uncertainWrites.set(id, attempt)
      throw error
    } finally {
      if (allocation) clearingAllocations.delete(id)
    }
    uncertainWrites.delete(id)
    // A positive Store receipt remains a published fact across UI selection.
    receipt.revision = result.revision
    if (method === 'drafts.clear') receipt.acceptedClear = undefined
    return { ...result, target: intent }
  }
  return {
    selected: selectedTarget,
    captureTextSource(intent: NativeConversationTarget, key: NativeDraftKey, revision: number): () => void {
      const id = nativeDraftKeyId(key)
      const receipt = keys.get(id)
      if (!receipt || !sameTarget(receipt.target, intent) || !sameScope(key, intent)
        || receipt.revision !== revision || !receipt.writable || receipt.acceptedClear) fail()
      const generation = receipt.loadGeneration
      const guard = () => {
        source(receipt)
        if (discarding.has(id) || !receipt.writable || receipt.acceptedClear || receipt.revision !== revision || receipt.loadGeneration !== generation) fail()
      }
      guard(); return guard
    },
    captureRewindSource(intent: NativeConversationTarget, key: NativeDraftKey, expectedRevision: number): () => void {
      const receipt = selected
      const id = nativeDraftKeyId(key)
      if (!receipt || !sameTarget(intent, receipt.target) || !sameScope(key, receipt.scope)) fail()
      const generation = receipt.loadGeneration
      const guard = current(receipt)
      const check = () => {
        guard()
        if (pending.size || !receipt.writable || receipt.acceptedClear || receipt.loadGeneration !== generation
          || !receipt.key || nativeDraftKeyId(receipt.key) !== id || receipt.revision !== expectedRevision || uncertainWrites.has(id)) fail()
      }
      check()
      return check
    },
    acceptedSend(originalTarget: NativeConversationTarget, actualTarget?: NativeConversationTarget): void {
      owner()
      const original = target(originalTarget)
      const receipt = [...receipts].find(r => r.live && sameTarget(r.target, original))
      if (!receipt?.key) return
      source(receipt)
      const actual = target(actualTarget ?? ports.canonicalTarget(original))
      if (actual.cwd !== original.cwd || actual.selectionRevision !== original.selectionRevision) fail()
      receipt.scope = actual
      receipt.writable = false
      receipt.acceptedClear = { target: actual }
    },
    execute(method: NativeDraftMethod | 'drafts.list', raw: unknown): Promise<NativeDraftServiceResult> {
      const actual = execute(method, raw)
      pending.add(actual)
      void actual.then(() => pending.delete(actual), () => pending.delete(actual))
      return actual
    },
    retire(): void { retired = true; listing = undefined },
    hasPending(): boolean { return pending.size > 0 || ports.store.hasPending() },
    async shutdown(): Promise<void> {
      retired = true; listing = undefined
      while (pending.size) await Promise.allSettled([...pending])
      // AgentService separately awaits the injected Store.shutdown().
    }
  }
}
