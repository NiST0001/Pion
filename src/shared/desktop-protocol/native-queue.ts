import { parseDesktopJson } from './handshake'
import { isNativeAttachmentMimeType } from './native-attachments'

export const NATIVE_QUEUE_METHODS = ['queue.remove', 'queue.edit', 'queue.send', 'queue.move'] as const
export type NativeQueueMethod = typeof NATIVE_QUEUE_METHODS[number]
export interface NativeQueueTarget {
  cwd: string
  sessionPath: string
  sessionId: string
  selectionRevision: number
}
export interface NativeQueueIdentity {
  backendId: string
  revision: number
  runId: string
}
export interface NativeQueueParameters {
  target: NativeQueueTarget
  queue: NativeQueueIdentity
  toRunId?: string
}
export interface NativeQueuePreviewParams extends NativeQueueParameters {
  imageIndex: number
}
/** Private retained attachment handle; image bytes remain in the owning host. */
export interface NativeQueueAttachment {
  id: string
  mimeType: string
  byteLength: number
  name?: string
  width?: number
  height?: number
}
export interface NativeQueueEditPayload {
  text: string
  attachments: NativeQueueAttachment[]
}
export type NativeQueueErrorCode = 'scope-unverified' | 'stale-owner' | 'operation-pending'
  | 'operation-unknown'
export interface NativeQueueResponse {
  target: NativeQueueTarget
  runId: string
  phase: 'moved' | 'removed' | 'edited' | 'accepted' | 'unknown' | 'rejected'
  /** A completed mutation remains a fact after retirement; GUI publication is separate. */
  publishable: boolean
  payload?: NativeQueueEditPayload
  errorCode?: NativeQueueErrorCode
}
const fields = (value: unknown, keys: string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && keys.every(key => Object.hasOwn(value, key))
const text = (value: unknown): value is string =>
  typeof value === 'string' && value.trim().length > 0 && !value.includes('\0')
const integer = (value: unknown, min: number): value is number =>
  typeof value === 'number' && Number.isSafeInteger(value) && value >= min

/** Raw JSON preserves duplicate decoded keys and canonical safe-integer tokens. */
export function parseNativeQueueParams(method: NativeQueueMethod, raw: unknown): NativeQueueParameters {
  const parsed = parseDesktopJson(raw, 1024 * 1024)
  return validateNativeQueueParams(method, parsed.ok ? parsed.value : undefined)
}
export function validateNativeQueueParams(method: NativeQueueMethod, p: unknown): NativeQueueParameters {
  if (!(NATIVE_QUEUE_METHODS as readonly string[]).includes(method)) throw new Error('Invalid native queue method')
  return queueParams(p, method === 'queue.move')
}
export function validateNativeQueuePreviewParams(p: unknown): NativeQueuePreviewParams {
  if (!fields(p, ['imageIndex']) || !integer(p.imageIndex, 0)) throw new Error('Invalid queue image index')
  return { ...queueParams(p, false), imageIndex: p.imageIndex }
}
function queueParams(p: unknown, move: boolean): NativeQueueParameters {
  if (!fields(p, move ? ['target', 'queue', 'toRunId'] : ['target', 'queue'])
    || (move && !text(p.toRunId))
    || !fields(p.target, ['cwd', 'sessionPath', 'sessionId', 'selectionRevision'])
    || !text(p.target.cwd) || !text(p.target.sessionPath)
    || !text(p.target.sessionId) || !integer(p.target.selectionRevision, 1)
    || !fields(p.queue, ['backendId', 'revision', 'runId'])
    || !text(p.queue.backendId) || !integer(p.queue.revision, 0) || !text(p.queue.runId)) {
    throw new Error('Invalid native queue parameters')
  }
  return Object.freeze({
    target: Object.freeze({ cwd: p.target.cwd, sessionPath: p.target.sessionPath,
      sessionId: p.target.sessionId, selectionRevision: p.target.selectionRevision }),
    ...(move ? { toRunId: p.toRunId as string } : {}),
    queue: Object.freeze({ backendId: p.queue.backendId, revision: p.queue.revision, runId: p.queue.runId })
  })
}

/** Copy only whitelisted opaque metadata. Never spread a retention result into G1. */
export function projectNativeQueueEdit(value: NativeQueueEditPayload): NativeQueueEditPayload {
  if (!value || typeof value.text !== 'string'
    || !Array.isArray(value.attachments)) {
    throw new Error('Invalid retained queue edit')
  }
  const ids = new Set<string>()
  const attachments = value.attachments.map(item => {
    if (!item || !text(item.id) || !isNativeAttachmentMimeType(item.mimeType) || !integer(item.byteLength, 0)
      || ids.has(item.id)) throw new Error('Invalid retained queue attachment')
    ids.add(item.id)
    // Source dimensions are display metadata, independent of preview admission.
    // Keep an absent pair for older retainers and 0×0 for undecoded originals.
    if ((item.name !== undefined && !text(item.name))
      || ((item.width !== undefined || item.height !== undefined)
        && (!integer(item.width, 0) || !integer(item.height, 0) || (item.width === 0) !== (item.height === 0)))) {
      throw new Error('Invalid retained queue attachment metadata')
    }
    return { id: item.id, mimeType: item.mimeType, byteLength: item.byteLength,
      ...(item.name === undefined ? {} : { name: item.name }), ...(item.width === undefined ? {} : { width: item.width }),
      ...(item.height === undefined ? {} : { height: item.height }) }
  })
  return { text: value.text, attachments }
}
