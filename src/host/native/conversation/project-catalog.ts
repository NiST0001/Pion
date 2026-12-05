import { basename, isAbsolute, resolve } from 'node:path'
import { setImmediate } from 'node:timers/promises'
import type { ProjectMeta, SessionMeta } from '../../../shared/types'
import {
  NATIVE_PROJECT_CATALOG_LABEL_POINTS, NATIVE_PROJECT_CATALOG_PAGE_ITEMS, NATIVE_PROJECT_CATALOG_WIRE_BYTES,
  parseNativeWorkspaceParams, type NativeProjectCatalogItem, type NativeProjectCatalogPage, type NativeWorkspaceResponses
} from '../../../shared/desktop-protocol/native-workspace'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { CatalogRegistration } from './workspace'
import { NATIVE_DISPLAY_METADATA_BYTES } from './display-payload'

type Guard = () => void
type Worktrees = NativeWorkspaceResponses['project.worktrees']
interface Sources {
  listProjects(): Promise<ProjectMeta[]>
  readWorktrees(cwd: string, guard: Guard): Promise<Worktrees | null>
  listSessions(cwd: string): Promise<SessionMeta[]>
  captureRegistration?(): Promise<CatalogRegistration>
  captureWorktree?(projectCwd: string, cwd: string, registry: Worktrees | null, registration: CatalogRegistration, guard: Guard): Promise<((guard: Guard) => Promise<void>) | undefined>
  captureSession?(session: SessionMeta): (() => Promise<void>) | undefined
}
export type CatalogPublication = (settle: (published: boolean) => void) => void
type RowProof = { worktree: (guard: Guard) => Promise<void>; session: () => Promise<void>; registration: CatalogRegistration }
const rowKey = (cwd: string, path: string, id: string) => JSON.stringify([cwd, path, id])

const IDLE_MS = 60_000
const boundary = Symbol('publish before reading another source')
export const isExactPath = (value: string) => typeof value === 'string' && value.length <= 4096
  && isAbsolute(value) && resolve(value) === value && !/\0|[\uD800-\uDFFF]/u.test(value)

function label(value: string | undefined): string {
  let result = '', points = 0
  for (const point of value?.trim() ?? '') {
    if (points++ === NATIVE_PROJECT_CATALOG_LABEL_POINTS) break
    result += point.replace(/[\u0000-\u001f\u007f]/u, ' ').replace(/[\uD800-\uDFFF]/u, '\uFFFD')
  }
  return result.trimEnd()
}

function catalogSession(cwd: string, session: SessionMeta): NativeProjectCatalogItem | undefined {
  if (session.projectCwd !== cwd || !isExactPath(session.path)
    || typeof session.id !== 'string' || session.id.length > 512
    || !/^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$/.test(session.id)) return
  const { path, id, name, preview, mtime, totalTokens } = session
  return {
    kind: 'session', cwd, path, id, label: label(name) || (preview !== '(no messages)' && label(preview)) || '未命名',
    ...(Number.isFinite(mtime) ? { mtime } : {}),
    ...(typeof totalTokens === 'number' && Number.isSafeInteger(totalTokens) && totalTokens >= 0 ? { totalTokens } : {})
  }
}

// The fixed G1 response and page envelopes (including maximum-width id and
// cursors) fit this reserve in both meters. Flat rows use at most eight value
// nodes each: 512 rows plus the envelope fit both G1 and nativeDisplayPayload.
const ENVELOPE_RESERVE = 512
function rowCost(row: NativeProjectCatalogItem) {
  // Same all-metadata charges as nativeDisplayPayload, including array entry.
  let metadata = 3
  for (const [key, value] of Object.entries(row)) {
    metadata += 6 * Buffer.byteLength(key) + 4
    metadata += typeof value === 'string' ? 6 * Buffer.byteLength(value) + 2 : 32
  }
  return { metadata, wire: Buffer.byteLength(JSON.stringify(row)) + 1 }
}
const fits = (wire: number, metadata: number) => wire <= NATIVE_PROJECT_CATALOG_WIRE_BYTES && metadata <= NATIVE_DISPLAY_METADATA_BYTES
const representable = (row: NativeProjectCatalogItem) => {
  const { wire, metadata } = rowCost(row)
  return fits(ENVELOPE_RESERVE + wire, ENVELOPE_RESERVE + metadata)
}

type Item = NativeProjectCatalogItem | typeof boundary
interface Cursor {
  generation: number
  nextOffset: number
  stream: AsyncGenerator<Item, void>
  carry?: NativeProjectCatalogItem
  proofs: Map<string, RowProof | undefined>
}

/** One actual page operation and one progressive snapshot per connection. The
 * project order is captured once; each registry / exact-cwd bucket freezes on
 * first read. Retain only exact click receipts in addition to the streaming
 * cursor. No global display array, rescan or replay on continuation. */
export function createNativeProjectCatalog(sources: Sources) {
  let cursor: Cursor | undefined
  let idle: ReturnType<typeof setTimeout> | undefined
  let highWater = 0, pending = false, verifying = false, retired = false
  let published: Pick<Cursor, 'generation' | 'proofs'> | undefined
  let awaitingPublication = false
  let closeUnknown: unknown
  const rowProofs = new WeakMap<NativeProjectCatalogItem, RowProof>()

  const clearIdle = () => { clearTimeout(idle); idle = undefined }
  const discard = () => { clearIdle(); cursor = undefined }
  const check = (guard: Guard) => {
    guard()
    if (retired || closeUnknown) throw new Error('Project catalog unavailable')
  }
  async function read<T>(guard: Guard, operation: () => Promise<T>) {
    check(guard)
    let value: T
    try {
      value = await operation()
    } catch (error) {
      if ((error as { closeUnknown?: boolean } | null)?.closeUnknown === true) {
        closeUnknown = error
        throw error
      }
      check(guard)
      return { ok: false } as const
    }
    check(guard)
    return { ok: true, value } as const
  }

  async function* rows(guard: Guard): AsyncGenerator<Item, void> {
    const result = sources.captureRegistration && await read(guard, sources.captureRegistration)
    const registration = result?.ok ? result.value : undefined
    const grouped = await read(guard, () => sources.listProjects())
    if (!grouped.ok) throw new Error('Project list unavailable')
    const projects = grouped.value
    const registered = new Set<string>()
    for (const { cwd } of projects) {
      if (!isExactPath(cwd) || registered.has(cwd)) throw new Error('Invalid grouped project identity')
      registered.add(cwd)
    }
    for (const { cwd, name } of projects) {
      yield { kind: 'project', cwd, name: label(name) || label(basename(cwd)) || '未命名' }
    }
    if (projects.length) yield boundary // First paint needs no session discovery.
    const ownedBranches = new Set<string>()
    for (const [index, { cwd, name }] of projects.entries()) {
      await setImmediate()
      const topology = await read(guard, () => sources.readWorktrees(cwd, () => check(guard)))
      const registry = topology.ok ? topology.value : undefined
      // Keep independently grouped records in their own project. Git can
      // still list a missing linked worktree that ProjectStore kept separate.
      const separate = (directory: string) => directory !== cwd && registered.has(directory)
      let worktrees = registry?.worktrees?.filter(tree => !separate(tree.cwd))
      if (registry === undefined || (registry && (registry.projectCwd !== cwd || !worktrees || !worktrees.some(tree => tree.cwd === cwd)
        || registry.worktrees.some(tree => !isExactPath(tree.cwd) || tree.projectCwd !== cwd)
        || worktrees.some(tree => ownedBranches.has(tree.cwd))))) {
        worktrees = undefined
        yield { kind: 'topologyUnavailable', cwd }
      }
      // Preserve the original Git registry evidence, but never use a separate
      // project's record as the registration anchor for one of these rows.
      const branchRegistration = registration && worktrees && worktrees.length !== registry?.worktrees.length
        ? { registered: new Set(worktrees.map(tree => tree.cwd).filter(directory => registration.registered.has(directory))), verify: registration.verify }
        : registration
      const branches = worktrees ?? [{ cwd, isMain: true, gitBranch: label(name) || label(basename(cwd)) }]
      for (const [branchIndex, tree] of branches.entries()) {
        const directory = tree.cwd
        ownedBranches.add(directory)
        yield { kind: 'worktree', projectCwd: cwd, cwd: directory,
          name: label(tree.gitBranch) || (tree.isMain ? 'main' : label(basename(directory))) || '未命名' }
        await setImmediate()
        const capture = sources.captureWorktree
        const authority = branchRegistration && capture && (registry === null || worktrees)
          && await read(guard, () => capture(cwd, directory, worktrees ? registry! : null, branchRegistration, () => check(guard)))
        const sessions = await read(guard, () => sources.listSessions(directory))
        let unavailable = !sessions.ok
        if (sessions.ok) {
          for (const session of sessions.value) {
            const item = catalogSession(directory, session)
            if (item && representable(item)) {
              const proof = sources.captureSession?.(session)
              if (registration && authority && authority.ok && authority.value && proof) {
                rowProofs.set(item, { worktree: authority.value, session: proof, registration })
              }
              yield item
            } else unavailable = true
          }
        }
        if (unavailable) yield { kind: 'unavailable', cwd: directory }
        // The next segment has at least a branch identity. No empty terminal
        // page is needed after the last (possibly empty) source.
        if (branchIndex + 1 < branches.length || index + 1 < projects.length) yield boundary
      }
    }
  }

  async function page(current: Cursor, offset: number, guard: Guard): Promise<NativeProjectCatalogPage> {
    const items: NativeProjectCatalogItem[] = []
    let wire = ENVELOPE_RESERVE, metadata = ENVELOPE_RESERVE, done = false
    for (;;) {
      check(guard)
      let item: Item
      if (current.carry) {
        item = current.carry
        current.carry = undefined
      } else {
        const next = await current.stream.next()
        check(guard)
        if (next.done) { done = true; break }
        item = next.value
      }
      if (item === boundary) {
        if (items.length) break
        continue
      }
      const cost = rowCost(item)
      if (items.length === NATIVE_PROJECT_CATALOG_PAGE_ITEMS || !fits(wire + cost.wire, metadata + cost.metadata)) {
        if (!items.length) throw new Error('Project catalog identity exceeds page budget')
        current.carry = item
        break
      }
      items.push(item)
      wire += cost.wire
      metadata += cost.metadata
    }
    const nextOffset = offset + items.length
    if (!Number.isSafeInteger(nextOffset)) throw new Error('Project catalog offset exhausted')
    return { generation: current.generation, offset, nextOffset: done ? null : nextOffset, items }
  }

  return {
    async request(raw: unknown, guard: Guard, onPublication?: CatalogPublication): Promise<NativeProjectCatalogPage> {
      check(guard)
      const { generation, offset } = parseNativeWorkspaceParams('project.catalog', raw)
      if (pending || awaitingPublication) throw new Error('Project catalog read pending')
      if (offset === 0 && generation > highWater) {
        highWater = generation
        published = undefined
        discard()
        cursor = { generation, nextOffset: 0, stream: rows(guard), proofs: new Map() }
      }
      const current = cursor
      if (!current || current.generation !== generation || current.nextOffset !== offset) throw new Error('Project catalog cursor retired')
      clearIdle()
      pending = true
      try {
        const result = await page(current, offset, guard)
        check(guard)
        let settled = false
        const settle = (delivered: boolean) => {
          if (settled) return
          settled = true
          awaitingPublication = false
          if (cursor !== current) return
          if (!delivered) { discard(); return }
          for (const row of result.items) {
            if (row.kind !== 'session') continue
            const key = rowKey(row.cwd, row.path, row.id)
            // Invalidate duplicate evidence rather than picking an owner.
            current.proofs.set(key, current.proofs.has(key) ? undefined : rowProofs.get(row))
          }
          if (result.nextOffset === null) {
            published = { generation, proofs: current.proofs }
            discard()
          } else {
            current.nextOffset = result.nextOffset
            idle = setTimeout(discard, IDLE_MS)
            idle.unref()
          }
        }
        awaitingPublication = true
        if (onPublication) onPublication(settle)
        else settle(true)
        return result
      } catch (error) {
        awaitingPublication = false
        discard()
        throw error
      } finally { pending = false }
    },
    async verifySelection<T>(generation: number, target: NativeConversationTarget, guard: Guard, commit: (check: Guard) => T): Promise<T> {
      check(guard)
      const snapshot = published
      if (verifying || !snapshot || snapshot.generation !== generation || !target.sessionPath || !target.sessionId) {
        throw new Error('Catalog source unavailable')
      }
      const proof = snapshot.proofs.get(rowKey(target.cwd, target.sessionPath, target.sessionId))
      if (!proof) throw new Error('Catalog row unavailable')
      const current = () => {
        check(guard)
        if (published !== snapshot) throw new Error('Catalog generation retired')
      }
      verifying = true
      try {
        current()
        await proof.worktree(current)
        current()
        await proof.registration.verify()
        current()
        await proof.session()
        current()
        return commit(current)
      } catch (error) {
        if ((error as { closeUnknown?: boolean } | null)?.closeUnknown === true) closeUnknown = error
        throw error
      } finally { verifying = false }
    },
    retire() { retired = true; published = undefined; awaitingPublication = false; discard() },
    assertClosed() {
      if (closeUnknown) throw closeUnknown
      if (pending || verifying || awaitingPublication) throw new Error('Project catalog read still pending')
    }
  }
}
