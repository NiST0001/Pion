import { isAbsolute } from 'node:path'
import { parseNativeConversationParams } from '../../../shared/desktop-protocol/native-conversation'
import { parseNativeRemoteResourceParams } from '../../../shared/desktop-protocol/native-remote-resources'
import { NATIVE_ATTACHMENT_PREVIEW_LIMITS, parseNativeAttachmentPreviewParams } from '../../../shared/desktop-protocol/native-attachment-preview'

/** G1 display projection only: SDK/RunStore originals and their identities remain
 * untouched. Text clipping is explicit and local to the object owning the field.
 * Native consumers must propagate the receipt through content parts/snapshots;
 * a clipped final is display-only, while an actual empty final stays authoritative.
 */
export const NATIVE_DISPLAY_TEXT_BYTES = 96 * 1024
export const NATIVE_DISPLAY_FIELD_BYTES = 64 * 1024
export const NATIVE_DISPLAY_METADATA_BYTES = 192 * 1024
export const NATIVE_DISPLAY_TRUNCATION = '_pionDisplayTruncation'

// UTF-8 bytes expanded at most sixfold by JSON quoting (including lone UTF-16
// surrogates). Metadata includes all keys, containers, scalars and receipts.
// Ordinary serialized output <= 192 KiB + 6 * 96 KiB = 768 KiB. A trusted
// preview response adds <=128 KiB canonical ASCII base64: total <=896 KiB.
// Both stay below G1's unchanged 1 MiB frame budget.
const displayFields = new Set(['content', 'text', 'body', 'delta', 'thinking', 'errorMessage', 'snapshotMessage'])
const fail = (): never => { throw new Error('Native display payload budget exceeded') }

function prefix(value: string, limit: number): string {
  let bytes = 0, end = 0
  for (const point of value) {
    const size = Buffer.byteLength(point, 'utf8')
    if (bytes + size > limit) break
    bytes += size; end += point.length
  }
  return value.slice(0, end)
}

/** The second argument comes only from the actual successful request dispatch,
 * never from an event, response value, or any flag carried by the payload. */
export function nativeDisplayPayload(value: unknown, successfulMethod?: 'attachments.preview' | 'generated.preview' | 'resources.preview'): unknown {
  if (successfulMethod) validatePreviewResponse(value, successfulMethod)
  let nodes = 0, metadata = 0, textRemaining = NATIVE_DISPLAY_TEXT_BYTES
  const charge = (bytes: number) => {
    metadata += bytes
    if (metadata > NATIVE_DISPLAY_METADATA_BYTES) fail()
  }
  const keyCharge = (key: string) => charge(6 * Buffer.byteLength(key, 'utf8') + 4)
  const visit = (input: unknown, depth: number, display = false, previewPath = -1): unknown => {
    if (++nodes > 16000 || depth > 64) return fail()
    if (typeof input === 'string') {
      if (previewPath === 3) {
        // Exactly response.value.thumbnail.data, already validated below. ASCII
        // base64 needs no JSON escaping; its quotes remain ordinary metadata.
        charge(2)
      } else if (display) {
        // Caller supplies an already clipped prefix. Quotes are metadata;
        // worst-case escaped text bytes are covered by the shared text quota.
        charge(2)
        textRemaining -= Buffer.byteLength(input, 'utf8')
      } else charge(6 * Buffer.byteLength(input, 'utf8') + 2)
      return input
    }
    if (input === null) { charge(4); return null }
    if (typeof input === 'boolean') { charge(5); return input }
    if (typeof input === 'number' && Number.isFinite(input)) { charge(32); return input }
    if (typeof input !== 'object') return fail()
    if (Array.isArray(input)) {
      charge(2 + input.length)
      // Array lengths and tiny values share the structural/metadata budget;
      // no truncation of membership or identity is permitted.
      // JSON arrays retain absent/undefined members as null; object optionals
      // remain omitted below. Preserve the exact indices and cardinality.
      return Array.from(input, item => visit(item === undefined ? null : item, depth + 1))
    }
    const raw = input as Record<string, unknown>
    // Receipts are minted by this projection only, even on redacted images.
    if (Object.hasOwn(raw, NATIVE_DISPLAY_TRUNCATION)) return fail()
    // Drop the whole opaque image payload, including nested/unknown properties.
    // MIME is metadata and follows the same fail-closed budget as identities.
    const object = raw.type === 'image' ? imageSlot(raw.mimeType)
      : raw.type === 'toolCall' ? { type: 'toolCall', id: raw.id, name: raw.name }
        : raw.type === 'tool_execution_start' ? { type: raw.type, toolCallId: raw.toolCallId, toolName: raw.toolName,
          ...(raw.parentToolCallId === undefined ? {} : { parentToolCallId: raw.parentToolCallId }),
          ...(raw._pionLive === undefined ? {} : { _pionLive: raw._pionLive }) } : raw
    charge(2)
    const output: Record<string, unknown> = {}
    const fields: string[] = []
    for (const [key, item] of Object.entries(object)) {
      if (key === NATIVE_DISPLAY_TRUNCATION) return fail()
      // Match JSON's treatment of absent optional object properties.
      if (item === undefined) continue
      keyCharge(key)
      let projected = item
      const isText = typeof item === 'string' && displayFields.has(key)
      if (isText) {
        projected = prefix(item, Math.min(NATIVE_DISPLAY_FIELD_BYTES, textRemaining))
        if (projected !== item) fields.push(key)
      }
      const nextPath = (previewPath === 0 && key === 'value') ? 1
        : (previewPath === 1 && key === 'thumbnail') ? 2
          : (previewPath === 2 && key === 'data') ? 3 : -1
      Object.defineProperty(output, key, { value: visit(projected, depth + 1, isText, nextPath), enumerable: true })
    }
    if (fields.length) {
      keyCharge(NATIVE_DISPLAY_TRUNCATION)
      const receipt = { version: 1, displayOnly: true, truncated: true, fields }
      Object.defineProperty(output, NATIVE_DISPLAY_TRUNCATION, { value: visit(receipt, depth + 1), enumerable: true })
    }
    return output
  }
  return visit(value, 0, false, successfulMethod ? 0 : -1)
}

function record(value: unknown, keys: string[]): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)
    || Object.keys(value).length !== keys.length || keys.some(key => !Object.hasOwn(value, key))) return fail()
  return value as Record<string, unknown>
}

/** Service already validates the derived PNG codec output. Recheck the complete
 * wire shape, canonical bytes, PNG chunk boundaries and declared dimensions here;
 * no decoding, resampling, quality fallback or original-image forwarding. */
function validatePreviewResponse(value: unknown, method: 'attachments.preview' | 'generated.preview' | 'resources.preview'): void {
  const response = record(value, ['kind', 'id', 'ok', 'value'])
  if (response.kind !== 'response' || response.ok !== true || !Number.isSafeInteger(response.id)
    || (response.id as number) <= 0) return fail()
  const result = record(response.value, method === 'resources.preview' ? ['target', 'url', 'thumbnail'] : ['target', 'id', 'thumbnail'])
  const thumbnail = record(result.thumbnail, ['mimeType', 'width', 'height', 'data'])
  const { dimension, bytes: maxBytes } = NATIVE_ATTACHMENT_PREVIEW_LIMITS
  if (thumbnail.mimeType !== 'image/png' || !Number.isSafeInteger(thumbnail.width)
    || !Number.isSafeInteger(thumbnail.height) || (thumbnail.width as number) < 1
    || (thumbnail.height as number) < 1 || (thumbnail.width as number) > dimension
    || (thumbnail.height as number) > dimension || typeof thumbnail.data !== 'string'
    || thumbnail.data.length > 4 * Math.ceil(maxBytes / 3)
    || !/^[A-Za-z0-9+/]*={0,2}$/.test(thumbnail.data)) return fail()
  const bytes = Buffer.from(thumbnail.data, 'base64')
  if (bytes.length > maxBytes || bytes.length < 57 || bytes.toString('base64') !== thumbnail.data
    || !bytes.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]))) return fail()
  let offset = 8, hasData = false, ended = false
  while (offset + 12 <= bytes.length) {
    const length = bytes.readUInt32BE(offset)
    const type = bytes.toString('latin1', offset + 4, offset + 8)
    if (length > bytes.length - offset - 12) return fail()
    if (offset === 8) {
      if (type !== 'IHDR' || length !== 13 || bytes.readUInt32BE(offset + 8) !== thumbnail.width
        || bytes.readUInt32BE(offset + 12) !== thumbnail.height
        || bytes[offset + 16] !== 8 || bytes[offset + 17] !== 6
        || bytes[offset + 18] !== 0 || bytes[offset + 19] !== 0 || bytes[offset + 20] !== 0) return fail()
    } else if (type === 'IDAT') {
      if (!length) return fail()
      hasData = true
    } else if (type === 'IEND') {
      if (length || !hasData || offset + 12 !== bytes.length) return fail()
      ended = true
    } else return fail()
    offset += length + 12
  }
  if (!ended || offset !== bytes.length) return fail()
  if (method === 'generated.preview' && (typeof result.id !== 'string'
    || !/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(result.id))) return fail()
  const { target } = method === 'resources.preview'
    ? parseNativeRemoteResourceParams(JSON.stringify({ target: result.target, url: result.url }))
    : method === 'attachments.preview'
      ? parseNativeAttachmentPreviewParams(JSON.stringify({ target: result.target, id: result.id }))
      : parseNativeConversationParams('conversation.select', JSON.stringify({ target: result.target }))
  if (!isAbsolute(target.cwd) || (target.sessionPath !== null && !isAbsolute(target.sessionPath))) return fail()
}

function imageSlot(mimeType: unknown): Record<string, unknown> {
  return { type: 'image', ...(typeof mimeType === 'string' ? { mimeType } : {}) }
}
