import { parseDesktopJson } from './handshake'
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
export type NativeExistingConversationTarget = NativeConversationTarget & { sessionPath: string; sessionId: string }
export interface NativeCopyIntent { ownerEpoch: number; documentId: string; requestId: number }
export interface NativeConversationParameters {
  'conversation.select': { target: NativeConversationTarget; viewEpoch?: number }
  'conversation.start': { target: NativeConversationTarget & { sessionPath: null; sessionId: null }; mode: 'build' | 'plan' }
  'conversation.resume': { target: NativeExistingConversationTarget; expectedLeafId?: string | null }
  'conversation.send': { target: NativeConversationTarget; message: string; kind: 'send' | 'queue'; mode: 'build' | 'plan'; attachmentIds?: string[]; referenceIds?: string[]; clipboard?: NativeCopyIntent }
  'conversation.abort': { target: NativeConversationTarget }
}
export type NativeConversationErrorCode = 'stale-selection' | 'operation-pending' | 'project-untrusted'
  | 'native-command' | 'empty-message' | 'scope-unverified' | 'preparation-failed' | 'dispatch-unknown'
  | 'cancelled' | 'owner-retired' | 'backend-quarantined' | 'resume-unknown' | 'model-unavailable' | 'sdk-host-patch-required'
export interface NativeConversationResponse {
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
  record(v) && Object.keys(v).length === keys.length && keys.every(key => Object.hasOwn(v, key))
const text = (v: unknown, max: number): v is string =>
  typeof v === 'string' && v.length > 0 && v.length <= max && !v.includes('\0')

/** Raw JSON only: retain duplicate-key/numeric-token rejection without evaluating accessors.
 * The serialized-parameter budget (96 * 1024 UTF-16 units) is a transport
 * boundary; message text has no independent character limit.
 * Path normalization and selection authority belong to the host. */
export function parseNativeConversationParams<M extends NativeConversationMethod>(method: M, raw: unknown): NativeConversationParameters[M] {
  const parsed = parseDesktopJson(raw, method === 'conversation.send' && typeof raw === 'string' ? Math.max(96 * 1024, raw.length) : 96 * 1024)
  const p = parsed.ok ? parsed.value : undefined
  const send = method === 'conversation.send'
  const start = method === 'conversation.start'
  if (!record(p) || !NATIVE_CONVERSATION_METHODS.includes(method)) {
    throw new Error('Invalid native conversation parameters')
  }
  if (!(send ? (['target', 'message', 'kind', 'mode'].every(key => Object.hasOwn(p, key))
      && Object.keys(p).every(key => ['target', 'message', 'kind', 'mode', 'attachmentIds', 'referenceIds', 'clipboard'].includes(key)))
      : start ? fields(p, ['target', 'mode'])
        : method === 'conversation.select' && Object.hasOwn(p, 'viewEpoch')
          ? fields(p, ['target', 'viewEpoch']) && typeof p.viewEpoch === 'number' && Number.isSafeInteger(p.viewEpoch) && p.viewEpoch > 0
          : method === 'conversation.resume' && Object.hasOwn(p, 'expectedLeafId')
            ? fields(p, ['target', 'expectedLeafId']) && (p.expectedLeafId === null || text(p.expectedLeafId, 512))
            : fields(p, ['target']))) {
    throw new Error('Invalid native conversation parameters')
  }
  if (!fields(p.target, ['cwd', 'sessionPath', 'sessionId', 'selectionRevision'])
    || !text(p.target.cwd, 4096)
    || !((p.target.sessionPath === null && p.target.sessionId === null)
      || (text(p.target.sessionPath, 4096) && text(p.target.sessionId, 512)))
    || (method === 'conversation.resume' && p.target.sessionPath === null)
    || (start && p.target.sessionPath !== null)
    || typeof p.target.selectionRevision !== 'number' || !Number.isSafeInteger(p.target.selectionRevision)
    || p.target.selectionRevision <= 0
    || ((start || send) && p.mode !== 'build' && p.mode !== 'plan')
    || (send && (typeof p.message !== 'string' || p.message.includes('\0')
      || (p.kind !== 'send' && p.kind !== 'queue')))) {
    throw new Error('Invalid native conversation parameters')
  }
  if (send && Object.hasOwn(p, 'clipboard')) {
    const c = p.clipboard
    if (p.kind !== 'send' || typeof p.message !== 'string' || p.message.trim() !== '/copy'
      || !fields(c, ['ownerEpoch', 'documentId', 'requestId'])
      || typeof c.ownerEpoch !== 'number' || !Number.isSafeInteger(c.ownerEpoch) || c.ownerEpoch <= 0
      || typeof c.requestId !== 'number' || !Number.isSafeInteger(c.requestId) || c.requestId <= 0
      || typeof c.documentId !== 'string' || !/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(c.documentId)) {
      throw new Error('Invalid native clipboard intent')
    }
  }
  if (send && Object.hasOwn(p, 'attachmentIds')) validateNativeAttachmentIds(p.attachmentIds)
  if (send && Object.hasOwn(p, 'referenceIds')) validateNativeTextReferenceIds(p.referenceIds)
  return p as unknown as NativeConversationParameters[M]
}
