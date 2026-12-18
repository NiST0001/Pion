import { parseDesktopDocument, parseDesktopJson } from './handshake'
import { validClipboardDocument } from './native-clipboard'
import type { SessionInfo } from '../types'
import type { NativeP4CommandResult } from './native-p4-commands'
import { validateNativeAttachmentIds } from './native-attachments'
import { validateNativeTextReferenceIds } from './native-text-references'

export const NATIVE_CONVERSATION_METHODS = ['conversation.select', 'conversation.start', 'conversation.resume', 'conversation.send', 'conversation.abort'] as const
export type NativeConversationMethod = typeof NATIVE_CONVERSATION_METHODS[number]
export interface NativeConversationTarget {
  cwd: string
  sessionPath: string | null
  sessionId: string | null
  selectionRevision: number
}
type ConversationScope = Pick<NativeConversationTarget, 'cwd' | 'sessionPath' | 'sessionId'>
export const sameScope = (a: ConversationScope, b: ConversationScope): boolean =>
  a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId
export const sameTarget = (a: NativeConversationTarget | null | undefined, b: NativeConversationTarget): boolean =>
  !!a && sameScope(a, b) && a.selectionRevision === b.selectionRevision

export type NativeExistingConversationTarget = NativeConversationTarget & { sessionPath: string; sessionId: string }
export interface NativeCatalogSource {
  cwd: string
  selectionRevision: number
  target: NativeConversationTarget | null
  generation: number
}
export interface NativeCopyIntent { ownerEpoch: number; documentId: string; requestId: number }
export interface NativeConversationParameters {
  'conversation.select': { target: NativeConversationTarget; viewEpoch?: number; catalogSource?: NativeCatalogSource }
  'conversation.start': { target: NativeConversationTarget & { sessionPath: null; sessionId: null }; mode: 'build' | 'plan' }
  'conversation.resume': { target: NativeExistingConversationTarget; expectedLeafId?: string | null }
  'conversation.send': { target: NativeConversationTarget; message: string; kind: 'send' | 'queue'; mode: 'build' | 'plan'; attachmentIds?: string[]; referenceIds?: string[]; clipboard?: NativeCopyIntent }
  'conversation.abort': { target: NativeConversationTarget }
}
export type NativeConversationErrorCode = 'stale-selection' | 'operation-pending' | 'project-untrusted'
  | 'native-command' | 'empty-message' | 'scope-unverified' | 'preparation-failed' | 'dispatch-unknown'
  | 'cancelled' | 'owner-retired' | 'backend-quarantined' | 'resume-unknown' | 'model-unavailable' | 'sdk-host-patch-required'
export type NativeSendAccepted = (diverted?: NativeConversationResponse['diverted']) => void
export interface NativeConversationResponse {
  /** Accepted without an immediate transcript append. */
  diverted?: 'queued' | 'handled'
  target: NativeConversationTarget
  phase: 'accepted' | 'not-sent' | 'unknown'
  info?: SessionInfo
  /** Plain-text command notice only; never SDK history, usage or send acceptance. */
  command?: NativeP4CommandResult
  errorCode?: NativeConversationErrorCode
}

const record = (v: unknown): v is Record<string, unknown> =>
  v !== null && typeof v === 'object' && !Array.isArray(v)
const fields = (v: unknown, keys: string[]): v is Record<string, unknown> =>
  record(v) && keys.every(key => Object.hasOwn(v, key))
const text = (v: unknown): v is string =>
  typeof v === 'string' && v.length > 0 && !v.includes('\0')

const positive = (v: unknown): v is number => typeof v === 'number' && Number.isSafeInteger(v) && v > 0
export const isNativeConversationTarget = (v: unknown): v is NativeConversationTarget =>
  fields(v, ['cwd', 'sessionPath', 'sessionId', 'selectionRevision']) && text(v.cwd)
  && ((v.sessionPath === null && v.sessionId === null) || (text(v.sessionPath) && text(v.sessionId)))
  && positive(v.selectionRevision)

/** Take an owned identity snapshot from parameters already decoded by G1. */
export function nativeConversationTarget(value: unknown): NativeConversationTarget {
  if (!isNativeConversationTarget(value)) throw new Error('Invalid native conversation parameters')
  const { cwd, sessionPath, sessionId, selectionRevision } = value
  return { cwd, sessionPath, sessionId, selectionRevision }
}

/** Raw JSON only: retain duplicate-key/numeric-token rejection without evaluating accessors.
 * Actual G1 frames are bounded by transport; privately reassembled message
 * text keeps its complete value without an additional body limit.
 * Path normalization and selection authority belong to the host. */
export function parseNativeConversationParams<M extends NativeConversationMethod>(method: M, raw: unknown): NativeConversationParameters[M] {
  const parsed = method === 'conversation.send' ? parseDesktopDocument(raw) : parseDesktopJson(raw)
  return validateNativeConversationParams(method, parsed.ok ? parsed.value : undefined)
}

export function validateNativeConversationParams<M extends NativeConversationMethod>(method: M, p: unknown): NativeConversationParameters[M] {
  if (!record(p) || !NATIVE_CONVERSATION_METHODS.includes(method)) throw new Error('Invalid native conversation parameters')
  const target = nativeConversationTarget(p.target)
  const result: Record<string, unknown> = { target }
  if (method === 'conversation.select') {
    if (Object.hasOwn(p, 'viewEpoch') || Object.hasOwn(p, 'catalogSource')) {
      if (!positive(p.viewEpoch)) throw new Error('Invalid native conversation parameters')
      result.viewEpoch = p.viewEpoch
    }
    if (Object.hasOwn(p, 'catalogSource')) {
      const source = p.catalogSource
      if (!fields(source, ['cwd', 'selectionRevision', 'target', 'generation']) || !text(source.cwd)
        || !positive(source.generation) || !(positive(source.selectionRevision) || source.selectionRevision === 0)
        || target.sessionPath === null || target.selectionRevision <= source.selectionRevision
        || !(source.target === null || (isNativeConversationTarget(source.target) && source.target.cwd === source.cwd
          && source.target.selectionRevision === source.selectionRevision))) throw new Error('Invalid native catalog source')
      result.catalogSource = { cwd: source.cwd, generation: source.generation, selectionRevision: source.selectionRevision,
        target: source.target === null ? null : nativeConversationTarget(source.target) }
    }
  } else if (method === 'conversation.resume') {
    if (target.sessionPath === null) throw new Error('Invalid native conversation parameters')
    if (Object.hasOwn(p, 'expectedLeafId')) {
      if (p.expectedLeafId !== null && !text(p.expectedLeafId)) throw new Error('Invalid native conversation parameters')
      result.expectedLeafId = p.expectedLeafId
    }
  } else if (method === 'conversation.start' || method === 'conversation.send') {
    if ((method === 'conversation.start' && target.sessionPath !== null) || (p.mode !== 'build' && p.mode !== 'plan')) {
      throw new Error('Invalid native conversation parameters')
    }
    result.mode = p.mode
    if (method === 'conversation.send') {
      if (typeof p.message !== 'string' || (p.kind !== 'send' && p.kind !== 'queue')) throw new Error('Invalid native conversation parameters')
      result.message = p.message
      result.kind = p.kind
      if (Object.hasOwn(p, 'clipboard')) {
        const c = p.clipboard
        if (p.kind !== 'send' || p.message.trim() !== '/copy' || !record(c)
          || !validClipboardDocument(c.ownerEpoch, c.documentId) || !positive(c.requestId)) throw new Error('Invalid native clipboard intent')
        result.clipboard = { ownerEpoch: c.ownerEpoch, documentId: c.documentId, requestId: c.requestId }
      }
      if (Object.hasOwn(p, 'attachmentIds')) result.attachmentIds = validateNativeAttachmentIds(p.attachmentIds)
      if (Object.hasOwn(p, 'referenceIds')) result.referenceIds = validateNativeTextReferenceIds(p.referenceIds)
    }
  }
  return result as unknown as NativeConversationParameters[M]
}
