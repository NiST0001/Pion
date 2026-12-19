import {
  validateSessionOrganizationChange,
  type SessionOrganizationChange, type SessionOrganization
} from '../session-organization'

import type { NativeConversationTarget } from './native-conversation'
import type { ImageContent } from '../types'
import { isNativeAbsolutePath } from './native-workspace'
import type { NativeDraftWriteReceipt } from './native-drafts'

/** HOST-only publication evidence, retained with the original operation/source.
 * Recovery requires fresh FD/identity verification; never serialize to G1. */
export interface NativeP4SessionPublicationEvidence {
  path: string
  header: { id: string; cwd: string; parentSession?: string }
  bytesDigest: string
  source: { path: string; sessionId: string; bytesDigest: string; stamp: string }
  origin: 'sdk-existing' | 'host-link'
}

/** HOST-only synchronous hooks. Never serialize this object or its image payload. */
export interface NativeP4SessionCoreHooks {
  readonly source: Readonly<NativeConversationTarget>
  /** Live or selected fork leaf, checked against the private SDK writer. */
  readonly sourceLeafId?: string | null
  assertCurrent(): void
  beforeMutation(): void
  /** Positive existence/link fact, independently of sync/close or UI adoption. */
  published?(evidence: NativeP4SessionPublicationEvidence): void
  committed(createdPath?: string): void
  realTarget(target: Omit<NativeConversationTarget, 'selectionRevision'>, text: string, images: ImageContent[]): void
  completed(): void
  warning?(message: string): void
  /** Deletion creates a local draft, with no allocated SDK identity. */
  newDraft?(cwd: string): void
}

export const NATIVE_P4_REVERT_OPERATIONS = ['revert.prepare', 'revert.commit', 'revert.cancel', 'revert.status', 'revert.recover'] as const
export type NativeP4RevertOperation = typeof NATIVE_P4_REVERT_OPERATIONS[number]
export function isNativeP4RevertOperation(operation: string): operation is NativeP4RevertOperation {
  return (NATIVE_P4_REVERT_OPERATIONS as readonly string[]).includes(operation)
}
export const NATIVE_P4_SESSIONS_OPERATIONS = ['snapshot', 'patch', 'sidebar.patch', 'forkPoints', 'copy', 'fork', 'rename', 'delete', 'migrate', ...NATIVE_P4_REVERT_OPERATIONS] as const
// `revert` remains a capability name for history controls; never a callable operation.
export interface NativeP4RevertPrepare {
  entryId: string
  expectedLeafId: string
  selectionEpoch: number
  selectionIntent: number
  expectedDraftRevision: number
}
export interface NativeP4RevertTicket { ticket: string }
export interface NativeP4RevertCommit extends NativeP4RevertTicket { confirmed: true }
/** Explicit draft-only recovery. A missing/wrong ticket, non-empty draft, or CAS
 * mismatch rejects the request without changing the retained backup. */
export interface NativeP4RevertRecover extends NativeP4RevertCommit { expectedDraftRevision: number }
export type NativeP4RevertArgs = NativeP4RevertPrepare | NativeP4RevertTicket | NativeP4RevertRecover | Record<string, never>
/** `draft` is a historical publication receipt; load separately under the
 * current composer guards. Only `accepted` confirms a history append. */
export type NativeP4RevertReceipt =
  | { phase: 'none' }
  | { ticket: string; phase: 'prepared' | 'cancelled' | 'pre-mutation-rejected' }
  | { ticket: string; phase: 'unknown'; recoveryAvailable?: true }
  | { ticket: string; phase: 'accepted'; leafId: string; draft: NativeDraftWriteReceipt }
  | { ticket: string; phase: 'recovered'; draft: NativeDraftWriteReceipt }
export const isNativeP4RevertTicket = (v: unknown): v is string => typeof v === 'string'
  && /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(v)
export const NATIVE_P4_SESSION_MUTATIONS = ['copy', 'fork', 'revert', 'rename', 'delete', 'migrate'] as const
export type NativeP4SessionMutation = typeof NATIVE_P4_SESSION_MUTATIONS[number]
/** Explicit root selection generation plus this user gesture; never inferred from rows. */
export interface NativeP4SessionMutationArgs {
  selectionEpoch: number
  selectionIntent: number
  confirmed: true
  entryId?: string
  expectedLeafId?: string | null
  name?: string
  destinationCwd?: string
}
/** Private root owner resolves effectId to its retained draft/images. Root must
 * explicitly choose a fresh revision (adoptedTarget carries the next candidate),
 * confirm original epoch/receipt and an actually empty composer, then atomically
 * take/adopt. Rewind instead uses the durable draft journal. The panel neither
 * starts an SDK nor synthesizes selection. */
export interface NativeP4SessionEffect { effectId: string; adoptedTarget: NativeConversationTarget; kind?: 'new-draft' }
/** Root's explicit empty-composer takeover gesture; payload stays HOST-only.
 * Root validates draftRevision against its actual empty composer before calling
 * the private source transaction, and confirms source epoch/selection receipt. */
export interface NativeP4SessionTakeoverRequest {
  effectId: string
  target: NativeConversationTarget
  selectionEpoch: number
  selectionIntent: number
  draftRevision: number
}
/** IDs and leaf come from the existing Bridge history source, never UI row offsets. */
export interface NativeP4SessionForkPoints {
  points: readonly { entryId: string; preview: string }[]
  leafId: string | null
}
export interface NativeP4SessionMutationReceipt {
  operation: NativeP4SessionMutation
  phase: 'pre-mutation-rejected' | 'unknown' | 'accepted'
  selectionEpoch: number
  selectionIntent: number
  displayCurrent: boolean
  /** Durable file mutation succeeded; follow-up metadata/FD completion is isolated. */
  partial?: true
  warning?: string
  effect?: NativeP4SessionEffect
}
export function isNativeP4SessionMutation(operation: string): operation is NativeP4SessionMutation {
  return (NATIVE_P4_SESSION_MUTATIONS as readonly string[]).includes(operation)
}
export type NativeP4SessionsOperation = typeof NATIVE_P4_SESSIONS_OPERATIONS[number]
/** Actual discovery rows only; no derived SDK identity or session-file writes. */
export interface NativeP4SessionRow { cwd: string; path: string; title?: string; sessionId?: string; temporary?: boolean; deleting?: boolean }
export interface NativeP4SessionsSnapshot {
  cwd: string
  organization: SessionOrganization
  sessions: NativeP4SessionRow[]
  unsupported: readonly string[]
  mutations?: readonly NativeP4SessionMutation[]
  destinations?: readonly { cwd: string; title?: string }[]
}
export interface NativeP4SessionsPatch { expectedRevision: number; change: SessionOrganizationChange }
export interface NativeSidebarPatch {
  cwd: string
  expectedRevision: number
  change: Extract<SessionOrganizationChange, { type: 'setFolderCollapsed' | 'reorderItems' | 'createFolder' | 'renameFolder' | 'moveFolder' | 'deleteFolder' }>
    | { type: 'archiveSession'; path: string; sessionId: string }
}

function object(value: unknown, keys: readonly string[]): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Object.getPrototypeOf(value) !== Object.prototype) throw new Error('Invalid sessions arguments')
  const descriptors = Object.getOwnPropertyDescriptors(value)
  if (Reflect.ownKeys(value).length !== keys.length || keys.some(key => !descriptors[key]?.enumerable || !('value' in descriptors[key]))) throw new Error('Invalid sessions arguments')
  return value as Record<string, unknown>
}

/** Called with already duplicate-key-checked business args, not a second JSON parser. */
export function parseNativeP4SessionsArgs(operation: string, args: unknown): NativeP4RevertArgs | NativeP4SessionsPatch | NativeSidebarPatch | NativeP4SessionMutationArgs {
  const id = (v: unknown): v is string => typeof v === 'string' && v.length > 0 && !v.includes('\0')
  const integer = (v: unknown, min: number): v is number => typeof v === 'number' && Number.isSafeInteger(v) && v >= min
  const nextDraftRevisionFits = (v: unknown): boolean => typeof v === 'number' && integer(v, 0) && v < Number.MAX_SAFE_INTEGER
  if (operation === 'snapshot' || operation === 'forkPoints' || operation === 'revert.status') { object(args, []); return {} }
  if (operation === 'revert.prepare') {
    const p = object(args, ['entryId', 'expectedLeafId', 'selectionEpoch', 'selectionIntent', 'expectedDraftRevision'])
    if (!id(p.entryId) || !id(p.expectedLeafId) || !integer(p.selectionEpoch, 1) || !integer(p.selectionIntent, 1)
      || !nextDraftRevisionFits(p.expectedDraftRevision)) throw new Error('Invalid rewind prepare intent')
    return p as unknown as NativeP4RevertPrepare
  }
  if (operation === 'revert.cancel' || operation === 'revert.commit' || operation === 'revert.recover') {
    const keys = operation === 'revert.cancel' ? ['ticket'] : operation === 'revert.commit' ? ['ticket', 'confirmed'] : ['ticket', 'confirmed', 'expectedDraftRevision']
    const p = object(args, keys)
    if (!isNativeP4RevertTicket(p.ticket) || (operation !== 'revert.cancel' && p.confirmed !== true)
      || (operation === 'revert.recover' && !nextDraftRevisionFits(p.expectedDraftRevision))) throw new Error('Invalid rewind ticket intent')
    return p as unknown as NativeP4RevertTicket | NativeP4RevertCommit | NativeP4RevertRecover
  }
  if (isNativeP4SessionMutation(operation)) {
    if (operation === 'revert') throw new Error('Rewind requires prepare and commit')
    const optionalLeaf = (operation === 'copy' || operation === 'fork') && typeof args === 'object' && args !== null
      && Object.prototype.hasOwnProperty.call(args, 'expectedLeafId')
    const keys = ['selectionEpoch', 'selectionIntent', 'confirmed',
      ...(operation === 'fork' ? ['entryId'] : operation === 'rename' ? ['name'] : operation === 'migrate' ? ['destinationCwd'] : []),
      ...(optionalLeaf ? ['expectedLeafId'] : [])]
    const value = object(args, keys)
    if (![value.selectionEpoch, value.selectionIntent].every(n => typeof n === 'number' && Number.isSafeInteger(n) && n > 0)
      || value.confirmed !== true
      || (operation === 'migrate' && (!id(value.destinationCwd) || !isNativeAbsolutePath(value.destinationCwd)))
      || (operation === 'fork' && !id(value.entryId))
      || (optionalLeaf && value.expectedLeafId !== null && !id(value.expectedLeafId))
      || (operation === 'rename' && (!id(value.name) || !value.name.trim() || /[\r\n]/.test(value.name)))) throw new Error('Invalid explicit session mutation intent')
    return value as unknown as NativeP4SessionMutationArgs
  }
  if (operation === 'sidebar.patch') {
    const p = object(args, ['cwd', 'expectedRevision', 'change'])
    if (!id(p.cwd) || !integer(p.expectedRevision, 0)) throw new Error('Invalid sidebar patch')
    if (p.change && typeof p.change === 'object' && 'type' in p.change && p.change.type === 'archiveSession') {
      const row = object(p.change, ['type', 'path', 'sessionId'])
      if (!id(row.path) || !id(row.sessionId)) throw new Error('Invalid sidebar archive target')
      return { cwd: p.cwd, expectedRevision: p.expectedRevision,
        change: { type: 'archiveSession', path: row.path, sessionId: row.sessionId } }
    }
    const { change } = parseNativeP4SessionsArgs('patch', { expectedRevision: p.expectedRevision, change: p.change }) as NativeP4SessionsPatch
    if (change.type === 'setSession' || change.type === 'reorderFolders'
      || (change.type === 'createFolder' && change.archiveOnly)) throw new Error('Invalid sidebar layout change')
    return { cwd: p.cwd, expectedRevision: p.expectedRevision, change }
  }
  if (operation !== 'patch') throw new Error('Unsupported native sessions operation')
  const value = object(args, ['expectedRevision', 'change'])
  if (typeof value.expectedRevision !== 'number' || !Number.isSafeInteger(value.expectedRevision) || value.expectedRevision < 0) throw new Error('Invalid organization revision')
  const change = validateSessionOrganizationChange(value.change)
  // Mixed complete sibling order is the sole native reorder path.
  if (change.type === 'reorderFolders') throw new Error('Use complete sibling reorderItems')
  if (change.type === 'reorderItems' && change.expectedRevision !== value.expectedRevision) throw new Error('Conflicting organization revisions')
  return { expectedRevision: value.expectedRevision, change }
}
