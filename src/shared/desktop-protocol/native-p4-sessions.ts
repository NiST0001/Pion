import {
  validateSessionOrganizationChange,
  type SessionOrganizationChange, type SessionOrganization
} from '../session-organization'

import type { NativeConversationTarget } from './native-conversation'
import type { ImageContent } from '../types'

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
  /** Captured from the existing client's actual getEntries, then checked by core. */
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

export const NATIVE_P4_SESSIONS_OPERATIONS = ['snapshot', 'patch', 'forkPoints', 'copy', 'fork', 'revert', 'rename', 'delete', 'migrate'] as const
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
 * take/adopt. The panel neither starts an SDK nor synthesizes selection. */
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

function object(value: unknown, keys: readonly string[]): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Object.getPrototypeOf(value) !== Object.prototype) throw new Error('Invalid sessions arguments')
  const descriptors = Object.getOwnPropertyDescriptors(value)
  if (Reflect.ownKeys(value).length !== keys.length || keys.some(key => !descriptors[key]?.enumerable || !('value' in descriptors[key]))) throw new Error('Invalid sessions arguments')
  return value as Record<string, unknown>
}

/** Called with already duplicate-key-checked business args, not a second JSON parser. */
export function parseNativeP4SessionsArgs(operation: string, args: unknown): Record<string, never> | NativeP4SessionsPatch | NativeP4SessionMutationArgs {
  if (operation === 'snapshot' || operation === 'forkPoints') { object(args, []); return {} }
  if (isNativeP4SessionMutation(operation)) {
    const optionalLeaf = (operation === 'copy' || operation === 'fork') && typeof args === 'object' && args !== null
      && Object.prototype.hasOwnProperty.call(args, 'expectedLeafId')
    const keys = ['selectionEpoch', 'selectionIntent', 'confirmed',
      ...(operation === 'fork' ? ['entryId'] : operation === 'revert' ? ['entryId', 'expectedLeafId'] : operation === 'rename' ? ['name'] : operation === 'migrate' ? ['destinationCwd'] : []),
      ...(optionalLeaf ? ['expectedLeafId'] : [])]
    const value = object(args, keys)
    const id = (v: unknown, max: number): v is string => typeof v === 'string' && v.length > 0 && v.length <= max && !v.includes('\0')
    if (![value.selectionEpoch, value.selectionIntent].every(n => typeof n === 'number' && Number.isSafeInteger(n) && n > 0)
      || value.confirmed !== true
      || (operation === 'migrate' && (!id(value.destinationCwd, 16_000) || !value.destinationCwd.startsWith('/')))
      || ((operation === 'fork' || operation === 'revert') && !id(value.entryId, 200))
      || ((operation === 'revert' || optionalLeaf) && value.expectedLeafId !== null && !id(value.expectedLeafId, 200))
      || (operation === 'rename' && (!id(value.name, 120) || !value.name.trim() || /[\r\n]/.test(value.name)))) throw new Error('Invalid explicit session mutation intent')
    return value as unknown as NativeP4SessionMutationArgs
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
