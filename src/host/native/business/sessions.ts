import { isAbsolute, resolve } from 'node:path'
import type { SessionOrganizationStore } from '../../../main/session-organization'
import {
  applySessionOrganizationChange, orderedSessionOrganizationItems, sessionOrganizationItemKey,
  validateSessionOrganization, type SessionOrganization, type SessionOrganizationChange
} from '../../../shared/session-organization'
import {
  NATIVE_P4_SESSIONS_OPERATIONS, parseNativeP4SessionsArgs,
  isNativeP4SessionMutation, isNativeP4RevertOperation, NATIVE_P4_SESSION_MUTATIONS,
  type NativeP4RevertArgs, type NativeP4RevertReceipt,
  type NativeP4SessionMutation, type NativeP4SessionMutationArgs, type NativeP4SessionMutationReceipt,
  type NativeSidebarPatch, type NativeP4SessionForkPoints, type NativeP4SessionRow, type NativeP4SessionsPatch, type NativeP4SessionsSnapshot
} from '../../../shared/desktop-protocol/native-p4-sessions'
import type { NativeBusinessContext, NativeBusinessDomain } from './types'
import type { createNativeSessionRewind } from './session-rewind'

/** Composition captures exact backend/client/selection generation before any await.
 * invoke reuses Bridge nativeIntent and its ledger/stop/writer barriers. A lease
 * must reject before invocation when its captured owner changes (including ABA).
 * It must retain real accepted/unknown facts even when the UI owner retires.
 * Capture validates selectionEpoch against the connection incarnation, intent
 * against native selection, and actual entryId/expectedLeafId against the exact
 * source branch. Source-side preflight failures return pre-mutation-rejected;
 * after actual invocation, ambiguous results return unknown with no retry.
 * Fresh targets originate from actual SDK manager/header results; opaque effect
 * IDs bind the source's private payload journal, including stale accepted facts.
 * Root takes those effects through the HOST-only atomic source transaction after
 * checking its real empty composer and original selection/epoch receipt.
 * No legacy copy/fork fallback is permitted. */
export interface NativeP4SessionSourcePort {
  readonly mutations: readonly NativeP4SessionMutation[]
  /** Pure existing-source availability; no preparation, auth or SDK startup. */
  availableMutations?(context: NativeBusinessContext, assertCurrent: () => void): readonly NativeP4SessionMutation[]
  forkPoints(context: NativeBusinessContext, assertCurrent: () => void): Promise<NativeP4SessionForkPoints>
  capture(operation: NativeP4SessionMutation, args: Readonly<NativeP4SessionMutationArgs>,
    context: NativeBusinessContext, assertCurrent: () => void): {
      invoke(): Promise<Omit<NativeP4SessionMutationReceipt, 'operation' | 'selectionEpoch' | 'selectionIntent' | 'displayCurrent'>>
    }
  /** Composition-owned fact journal, independent of response/display admission. */
  record(receipt: NativeP4SessionMutationReceipt): void
}
export interface NativeP4SessionsPorts {
  /** Inject the composition-owned singleton; shutdown remains with its owner. */
  organization: Pick<SessionOrganizationStore, 'get'> & {
    update(change: SessionOrganizationChange, assertCurrent: () => void, expectedRevision: number): Promise<SessionOrganization>
  }
  /** Existing header-verified exact-cwd discovery; no SDK open, credentials or fallback scan. */
  listSessions(cwd: string): Promise<readonly NativeP4SessionRow[]>
  source?: NativeP4SessionSourcePort
  rewind?: ReturnType<typeof createNativeSessionRewind>
  /** Registered ProjectStore/Git worktrees only; never a text-path input. */
  listDestinations?(assertCurrent: () => void): Promise<readonly { cwd: string; title?: string }[]>
  captureWorktree?(cwd: string, assertCurrent: () => void): Promise<() => void>
}
function preMutationRejected(operation: NativeP4SessionMutation, intent: NativeP4SessionMutationArgs, warning: string): NativeP4SessionMutationReceipt {
  return { operation, phase: 'pre-mutation-rejected', selectionEpoch: intent.selectionEpoch,
    selectionIntent: intent.selectionIntent, displayCurrent: true, warning }
}
function exactPath(value: unknown): value is string {
  return typeof value === 'string' && !value.includes('\0') && isAbsolute(value) && resolve(value) === value
}
function rowsFor(cwd: string, rows: readonly NativeP4SessionRow[]): NativeP4SessionRow[] {
  const seen = new Set<string>()
  return rows.map(row => {
    if (row.cwd !== cwd || !exactPath(row.path) || seen.has(row.path)
      || (row.title !== undefined && typeof row.title !== 'string')) throw new Error('Invalid exact-cwd discovery snapshot')
    seen.add(row.path)
    if ((row.sessionId !== undefined && (typeof row.sessionId !== 'string' || !row.sessionId || row.sessionId.includes('\0')))
      || (row.temporary !== undefined && typeof row.temporary !== 'boolean') || (row.deleting !== undefined && typeof row.deleting !== 'boolean')) throw new Error('Invalid session source receipt')
    return { cwd, path: row.path, ...(row.title === undefined ? {} : { title: row.title }),
      ...(row.sessionId === undefined ? {} : { sessionId: row.sessionId }),
      ...(row.temporary === undefined ? {} : { temporary: row.temporary }), ...(row.deleting === undefined ? {} : { deleting: row.deleting }) }
  })
}
function scopedChange(change: SessionOrganizationChange, organization: SessionOrganization, cwd: string, rows: NativeP4SessionRow[]): void {
  if ('cwd' in change && change.cwd !== cwd) throw new Error('Cross-worktree organization change rejected')
  if ('id' in change && change.type !== 'createFolder'
    && !organization.folders.some(folder => folder.id === change.id && folder.cwd === cwd)) throw new Error('Unknown scoped folder')
  if (change.type === 'setSession') {
    const row = rows.find(item => item.path === change.path)
    const archivedMetadata = !row && (change.archived === false || ('archiveFolderId' in change && change.archived === undefined))
      && !('folderId' in change) && !('title' in change)
      && organization.sessions.some(item => item.cwd === cwd && item.path === change.path && item.archived === true)
    if (!archivedMetadata && (!row || row.temporary || row.deleting)) throw new Error('Unknown or unavailable scoped session path')
  }
  if (change.type === 'reorderItems') {
    const expected = new Set(orderedSessionOrganizationItems(organization, cwd, change.parentId, rows.map(row => row.path)).map(sessionOrganizationItemKey))
    const requested = change.items.map(sessionOrganizationItemKey)
    if (expected.size !== requested.length || requested.some(key => !expected.has(key))) throw new Error('Complete current sibling list required')
    const blocked = new Set(rows.filter(row => row.temporary || row.deleting).map(row => row.path))
    if (change.items.some(item => item.kind === 'session' && blocked.has(item.path))) throw new Error('Sibling session unavailable')
  }
  // Reuse the original complete-graph validator before calling the real Store.
  applySessionOrganizationChange(organization, change)
}
function snapshot(cwd: string, organization: SessionOrganization, sessions: NativeP4SessionRow[], mutations: readonly NativeP4SessionMutation[] = []): NativeP4SessionsSnapshot {
  return { cwd, organization: { version: 1, revision: organization.revision,
    folders: organization.folders.filter(folder => folder.cwd === cwd),
    sessions: organization.sessions.filter(session => session.cwd === cwd) }, sessions,
    unsupported: NATIVE_P4_SESSION_MUTATIONS.filter(op => !mutations.includes(op)),
    ...(mutations.length ? { mutations } : {}) }
}

/** Organizer plus composition-owned source leases; no SDK/file/selection ownership.
 * Original Store retains atomic CAS and latest-state local merge semantics. */
export function createNativeP4SessionsDomain(ports: NativeP4SessionsPorts): NativeBusinessDomain {
  let retired = false
  let pending: Promise<unknown> | undefined
  const mutations = NATIVE_P4_SESSION_MUTATIONS.filter(op => (op !== 'revert' || !!ports.rewind) && ports.source?.mutations.includes(op))
  return {
    domain: 'sessions', operations: NATIVE_P4_SESSIONS_OPERATIONS,
    execute(operation: string, input: unknown, context: NativeBusinessContext): Promise<NativeP4SessionsSnapshot | NativeP4SessionMutationReceipt | NativeP4SessionForkPoints | NativeP4RevertReceipt> {
      if (retired || pending) return Promise.reject(new Error('Sessions domain closed or operation pending'))
      const args = parseNativeP4SessionsArgs(operation, input)
      const assertCurrent = (): void => { if (retired) throw new Error('Sessions owner retired'); context.assertCurrent() }
      const work = async (): Promise<NativeP4SessionsSnapshot | NativeP4SessionMutationReceipt | NativeP4SessionForkPoints | NativeP4RevertReceipt> => {
        assertCurrent()
        const target = context.target
        if (operation === 'sidebar.patch') {
          const { cwd, expectedRevision, change: edit } = args as NativeSidebarPatch
          if (target || !exactPath(cwd)) throw new Error('Expected sidebar directory')
          const organization = validateSessionOrganization(await ports.organization.get())
          assertCurrent()
          if (organization.revision !== expectedRevision) throw new Error('Organization changed; refresh before saving')
          let guard = assertCurrent
          let rows: NativeP4SessionRow[] = []
          if (edit.type !== 'setFolderCollapsed') {
            if (!ports.captureWorktree) throw new Error('Sidebar worktree unavailable')
            guard = await ports.captureWorktree(cwd, assertCurrent)
            if (edit.type === 'archiveSession' || edit.type === 'reorderItems') {
              rows = rowsFor(cwd, await ports.listSessions(cwd))
            }
          }
          let change: SessionOrganizationChange
          if (edit.type === 'archiveSession') {
            const row = rows.find(item => item.path === edit.path && item.sessionId === edit.sessionId)
            if (!row) throw new Error('Sidebar session changed')
            const saved = organization.sessions.find(item => item.cwd === cwd && item.path === row.path)
            const title = saved?.title ?? row.title
            change = { type: 'setSession', cwd, path: row.path, archived: true, ...(title ? { title } : {}) }
          } else change = edit
          scopedChange(change, organization, cwd, rows)
          guard()
          const next = validateSessionOrganization(await ports.organization.update(change, guard, expectedRevision))
          return snapshot(cwd, next, [])
        }
        if (!target || !exactPath(target.cwd)
          || (target.sessionPath !== null && !exactPath(target.sessionPath))) throw new Error('Explicit native session scope required')
        if (isNativeP4RevertOperation(operation)) {
          if (!ports.rewind) throw new Error('Native rewind unavailable')
          return ports.rewind.execute(operation, args as NativeP4RevertArgs, context, assertCurrent)
        }
        const cwd = target.cwd
        const organization = validateSessionOrganization(await ports.organization.get())
        assertCurrent()
        const sessions = rowsFor(cwd, await ports.listSessions(cwd))
        assertCurrent()
        if (target.sessionPath !== null && !sessions.some(row => row.path === target.sessionPath)) {
          const warning = 'Selected session is absent from exact-cwd discovery'
          if (isNativeP4SessionMutation(operation)) {
            const intent = args as NativeP4SessionMutationArgs
            if (intent.selectionIntent === target.selectionRevision) return preMutationRejected(operation, intent, warning)
          }
          throw new Error(warning)
        }
        const selected = sessions.find(row => row.path === target.sessionPath && !row.temporary && !row.deleting
          && (row.sessionId === undefined || row.sessionId === target.sessionId))
        const sourceAvailable = selected ? (ports.source?.availableMutations?.(context, assertCurrent) ?? mutations) : []
        const available = mutations.filter(op => sourceAvailable.includes(op) && (op !== 'migrate' || !!ports.listDestinations))
        assertCurrent()
        if (operation === 'snapshot') {
          const result = snapshot(cwd, organization, sessions, available)
          if (available.includes('migrate')) {
            const destinations = await ports.listDestinations!(assertCurrent)
            assertCurrent()
            const seen = new Set<string>()
            result.destinations = destinations.filter(row => row.cwd !== cwd).map(row => {
              if (!exactPath(row.cwd) || seen.has(row.cwd) || (row.title !== undefined && typeof row.title !== 'string')) throw new Error('Invalid registered project destination')
              seen.add(row.cwd)
              return { cwd: row.cwd, ...(row.title === undefined ? {} : { title: row.title }) }
            })
          }
          return result
        }
        if (operation === 'forkPoints') {
          if (!ports.source || !selected || !available.some(op => op === 'fork' || op === 'revert')) throw new Error('Session source unavailable')
          const points = await ports.source.forkPoints(context, assertCurrent)
          assertCurrent()
          const ids = new Set<string>()
          for (const point of points.points) {
            if (!point.entryId || ids.has(point.entryId)
              || typeof point.preview !== 'string') throw new Error('Invalid source entry identity')
            ids.add(point.entryId)
          }
          if (points.leafId !== null && (typeof points.leafId !== 'string' || !points.leafId || points.leafId.includes('\0'))) throw new Error('Invalid source leaf')
          return { points: points.points.map(p => ({ entryId: p.entryId, preview: p.preview })), leafId: points.leafId }
        }
        if (isNativeP4SessionMutation(operation)) {
          if (!ports.source || !available.includes(operation) || target.sessionPath === null) throw new Error('Session mutation unavailable')
          const intent = args as NativeP4SessionMutationArgs
          if (intent.selectionIntent !== target.selectionRevision) throw new Error('Stale selection generation')
          if ((operation === 'delete' || operation === 'migrate') && ports.rewind) {
            try { await ports.rewind.assertNoRecovery(target, assertCurrent) } catch (error) {
              // The pipe masks thrown business errors. Project only the known
              // recovery refusal here, before capture; other errors still reject.
              if (!(error instanceof Error) || error.message !== 'Resolve the retained rewind recovery before moving or deleting its session') throw error
              assertCurrent()
              return preMutationRejected(operation, intent, error.message)
            }
          }
          assertCurrent()
          const lease = ports.source.capture(operation, Object.freeze({ ...intent }), context, assertCurrent)
          assertCurrent()
          let outcome: Awaited<ReturnType<typeof lease.invoke>>
          try { outcome = await lease.invoke() } catch { outcome = { phase: 'unknown' } }
          // Invocation facts survive retired UI; no post-effect throw or retry.
          let displayCurrent = true
          try { assertCurrent() } catch { displayCurrent = false }
          const receipt: NativeP4SessionMutationReceipt = { ...outcome, operation,
            selectionEpoch: intent.selectionEpoch, selectionIntent: intent.selectionIntent, displayCurrent }
          try { ports.source.record(receipt) } catch {
            // Keep accepted facts even if their display journal has retired.
            receipt.displayCurrent = false
          }
          return receipt
        }
        const { expectedRevision, change } = args as NativeP4SessionsPatch
        if (expectedRevision !== organization.revision) throw new Error('Organization changed; refresh before saving')
        scopedChange(change, organization, cwd, sessions)
        assertCurrent()
        const next = validateSessionOrganization(await ports.organization.update(change, assertCurrent, expectedRevision))
        return snapshot(cwd, next, sessions, available)
      }
      const result = work()
      pending = result
      void result.then(() => { if (pending === result) pending = undefined }, () => { if (pending === result) pending = undefined })
      return result
    },
    retire() { retired = true; ports.rewind?.retire() },
    async shutdown() { retired = true; ports.rewind?.retire(); await pending?.then(() => undefined, () => undefined) }
  }
}
