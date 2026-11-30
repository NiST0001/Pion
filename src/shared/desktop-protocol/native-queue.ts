import { parseDesktopJson } from './handshake'
import { isNativeAttachmentMimeType, NATIVE_ATTACHMENT_LIMITS } from './native-attachments'

export const NATIVE_QUEUE_METHODS = ['queue.remove', 'queue.edit', 'queue.send'] as const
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
  | 'edit-recovery-pending' | 'operation-unknown'
export interface NativeQueueResponse {
  target: NativeQueueTarget
  runId: string
  phase: 'removed' | 'edited' | 'accepted' | 'unknown' | 'rejected'
  /** A completed mutation remains a fact after retirement; GUI publication is separate. */
  publishable: boolean
  payload?: NativeQueueEditPayload
  errorCode?: NativeQueueErrorCode
}
const fields = (value: unknown, keys: string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key))
const text = (value: unknown, max: number): value is string =>
  typeof value === 'string' && value.trim().length > 0 && value.length <= max && !value.includes('\0')
const integer = (value: unknown, min: number): value is number =>
  typeof value === 'number' && Number.isSafeInteger(value) && value >= min

/** Raw JSON preserves duplicate decoded keys and canonical safe-integer tokens. */
export function parseNativeQueueParams(method: NativeQueueMethod, raw: unknown): NativeQueueParameters {
  const parsed = parseDesktopJson(raw, 24 * 1024)
  const p = parsed.ok ? parsed.value : undefined
  if (!(NATIVE_QUEUE_METHODS as readonly string[]).includes(method)
    || !fields(p, ['target', 'queue'])
    || !fields(p.target, ['cwd', 'sessionPath', 'sessionId', 'selectionRevision'])
    || !text(p.target.cwd, 4096) || !text(p.target.sessionPath, 4096)
    || !text(p.target.sessionId, 512) || !integer(p.target.selectionRevision, 1)
    || !fields(p.queue, ['backendId', 'revision', 'runId'])
    || !text(p.queue.backendId, 512) || !integer(p.queue.revision, 0) || !text(p.queue.runId, 256)) {
    throw new Error('Invalid native queue parameters')
  }
  return Object.freeze({
    target: Object.freeze({ ...p.target }) as unknown as NativeQueueTarget,
    queue: Object.freeze({ ...p.queue }) as unknown as NativeQueueIdentity
  })
}

/** Copy only whitelisted opaque metadata. Never spread a retention result into G1. */
export function projectNativeQueueEdit(value: NativeQueueEditPayload): NativeQueueEditPayload {
  if (!value || typeof value.text !== 'string'
    || !Array.isArray(value.attachments) || value.attachments.length > NATIVE_ATTACHMENT_LIMITS.count) {
    throw new Error('Invalid retained queue edit')
  }
  const ids = new Set<string>()
  const attachments = value.attachments.map(item => {
    if (!item || !text(item.id, 512) || !isNativeAttachmentMimeType(item.mimeType) || !integer(item.byteLength, 0)
      || ids.has(item.id)) throw new Error('Invalid retained queue attachment')
    ids.add(item.id)
    // Source dimensions are display metadata, independent of preview admission.
    // Keep an absent pair for older retainers and 0×0 for undecoded originals.
    if ((item.name !== undefined && !text(item.name, 512))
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
