import { parseDesktopDocument, parseDesktopJson } from './handshake'
import { isNativeAbsolutePath } from './native-workspace'
import { isNativeConversationTarget, nativeConversationTarget, sameScope, type NativeConversationTarget } from './native-conversation'
import { validateNativeAttachmentIds } from './native-attachments'
import { validateNativeTextReferenceIds } from './native-text-references'

/** Stable identity; selectionRevision/view epochs are deliberately absent. */
export interface NativeDraftKey {
  cwd: string
  sessionPath: string | null
  sessionId: string | null
  localDraftId: string | null
}
export interface NativeDraftParameters {
  'drafts.load': { key: NativeDraftKey }
  'drafts.bind': { key: NativeDraftKey }
  'drafts.save': { key: NativeDraftKey; expectedRevision: number; text: string; attachmentIds: string[]; referenceIds: string[] }
  'drafts.clear': { key: NativeDraftKey; expectedRevision: number }
  'drafts.discardLocal': { key: NativeDraftKey; expectedRevision: number }
}
export type NativeDraftMethod = keyof NativeDraftParameters
export interface NativeDraftWriteReceipt { key: NativeDraftKey; revision: number; present: boolean }
export interface NativeDraftListPage { drafts: NativeDraftWriteReceipt[]; nextCursor: string | null }
export type NativeDraftListParams = null | { cursor: string }
/** Connection-private lookup token, with source snapshot/position held only by host. */
export function parseNativeDraftListParams(raw: unknown): NativeDraftListParams {
  const parsed = parseDesktopJson(raw)
  if (!parsed.ok) fail()
  return validateNativeDraftListParams(parsed.value)
}
export function validateNativeDraftListParams(value: unknown): NativeDraftListParams {
  if (value === null) return null
  const p = value as Record<string, unknown>
  if (!p || typeof p !== 'object' || Array.isArray(p)
    || typeof p.cursor !== 'string' || !/^draft-list-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(p.cursor)) fail()
  return { cursor: p.cursor }
}
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/
function fail(): never { throw new Error('Invalid native draft parameters') }
export function validateNativeDraftKey(value: unknown): NativeDraftKey {
  if (!value || typeof value !== 'object' || Array.isArray(value)) fail()
  const p = value as Record<string, unknown>
  if (!['cwd', 'sessionPath', 'sessionId', 'localDraftId'].every(k => Object.hasOwn(p, k))) fail()
  const target = { cwd: p.cwd, sessionPath: p.sessionPath, sessionId: p.sessionId, selectionRevision: 1 }
  if (!isNativeConversationTarget(target)) fail()
  if (!isNativeAbsolutePath(target.cwd) || (target.sessionPath !== null && !isNativeAbsolutePath(target.sessionPath))) fail()
  if (target.sessionPath === null ? typeof p.localDraftId !== 'string' || !uuid.test(p.localDraftId) : p.localDraftId !== null) fail()
  return { cwd: target.cwd, sessionPath: target.sessionPath, sessionId: target.sessionId, localDraftId: p.localDraftId as string | null }
}
/** Metadata-only methods retain their parser budget. Save parses the privately assembled text;
 * actual G1 frames remain bounded independently in the transport. */
export function parseNativeDraftParams<M extends NativeDraftMethod>(method: M, raw: unknown): NativeDraftParameters[M] {
  const parsed = method === 'drafts.save' ? parseDesktopDocument(raw) : parseDesktopJson(raw)
  return validateNativeDraftParams(method, parsed.ok ? parsed.value : undefined)
}

export function validateNativeDraftParams<M extends NativeDraftMethod>(method: M, value: unknown): NativeDraftParameters[M] {
  const p = value as Record<string, unknown>
  const fields = method === 'drafts.load' || method === 'drafts.bind' ? ['key'] : (method === 'drafts.clear' || method === 'drafts.discardLocal') ? ['key', 'expectedRevision']
    : method === 'drafts.save' ? ['key', 'expectedRevision', 'text', 'attachmentIds', 'referenceIds'] : fail()
  if (!p || typeof p !== 'object' || Array.isArray(p) || !fields.every(k => Object.hasOwn(p, k))) fail()
  const key = validateNativeDraftKey(p.key)
  if (method === 'drafts.discardLocal' && key.localDraftId === null) fail()
  if (method !== 'drafts.load' && method !== 'drafts.bind' && (!Number.isSafeInteger(p.expectedRevision) || (p.expectedRevision as number) < 0)) fail()
  if (method === 'drafts.save') {
    if (typeof p.text !== 'string') fail()
    return { key, expectedRevision: p.expectedRevision, text: p.text,
      attachmentIds: validateNativeAttachmentIds(p.attachmentIds),
      referenceIds: validateNativeTextReferenceIds(p.referenceIds) } as NativeDraftParameters[M]
  }
  const params = Object.fromEntries(fields.map(name => [name, p[name]]))
  return { ...params, key } as unknown as NativeDraftParameters[M]
}
type SelectedDraftMethod = Exclude<NativeDraftMethod, 'drafts.discardLocal'>
export type SelectedDraftParams<M extends SelectedDraftMethod> = NativeDraftParameters[M] & { target: NativeConversationTarget }

export function selectedDraftParams<M extends SelectedDraftMethod>(method: M, value: unknown): SelectedDraftParams<M> {
  const draft = validateNativeDraftParams(method, value)
  const target = nativeConversationTarget((value as Record<string, unknown>).target)
  // An accepted send can clear a local draft after the SDK allocates its session.
  if (method === 'drafts.clear' ? target.cwd !== draft.key.cwd : !sameScope(target, draft.key)) fail()
  return { ...draft, target }
}

export function sameDraftKey(a: NativeDraftKey, b: NativeDraftKey): boolean {
  return sameScope(a, b) && a.localDraftId === b.localDraftId
}

export function nativeDraftKeyId(k: NativeDraftKey): string {
  return JSON.stringify([k.cwd, k.sessionPath, k.sessionId, k.localDraftId])
}
