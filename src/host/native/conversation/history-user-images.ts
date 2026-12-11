import type { FileEntry, SessionEntry } from '@earendil-works/pi-coding-agent'
import { NATIVE_ATTACHMENT_PREVIEW_MIME_TYPES } from '../../../shared/desktop-protocol/native-attachment-preview'
import { isNativeAttachmentMimeType } from '../../../shared/desktop-protocol/native-attachments'
import type { NativeHistoryPageResponse } from '../../../shared/desktop-protocol/native-history'
import { NATIVE_USER_IMAGES, type NativeUserImages } from '../../../shared/desktop-protocol/native-user-images'
import type { ImageContent, WireMessage } from '../../../shared/types'
import type { TurnTiming } from '../../../shared/conversation-timing'
import { deriveNativeAttachmentThumbnail } from '../media/attachment-preview'
import { encodeNativePreviewPng } from '../media/attachment-preview-codec'
import { NATIVE_TOOL_IMAGES, type NativeToolImages } from '../../../shared/desktop-protocol/native-tool-images'
import type { HistoryToolLink } from './history-file-changes'
import { historyToolImageCandidates, type HistoryAssistantImagePrivacy } from './history-tool-images'
import { historyRedacted } from './history-branch'
import type { HistoryCheckpoint } from './history-work'

export type HistoryJpegEncoder = Parameters<typeof deriveNativeAttachmentThumbnail>[3]
type Thumbnail = Awaited<ReturnType<typeof deriveNativeAttachmentThumbnail>>
interface FrozenPreview { thumbnail: Thumbnail; viaHelper: boolean; check: () => void }
// The reader owns one working map per forward request. The frozen SDK entry
// fixes the role and original content array; shared bytes/part objects are not keys.
export type FrozenHistoryPreviews = Map<SessionEntry, ReadonlyMap<number, FrozenPreview>>

function usablePreview(preview: FrozenPreview | undefined, viaHelper: boolean): FrozenPreview | undefined {
  if (!preview || preview.viaHelper !== viaHelper) return
  try { preview.check(); return preview } catch { return undefined }
}

// Retain just the guards through serialization/queued write, not the SDK graph.
function imageGuard(checks: Set<() => void>): () => void {
  return () => { for (const check of checks) check() }
}

type ImageCapture = ReadonlyMap<object, { receipt: NativeUserImages; shell?: WireMessage }>
type ToolImageCapture = ReadonlyMap<object, NativeToolImages>
const captures = new WeakMap<object, { rows: ImageCapture; tools: ToolImageCapture; check: () => void }>()
export function historyImages(page: object) {
  const capture = captures.get(page)
  if (!capture) return
  try { capture.check(); return capture } catch { return undefined }
}

const record = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v)
const privateSource = (v: Record<string, unknown>) => ['widgetKey', 'widgetLines', 'source', 'private',
  'parentToolCallId', 'toolCallId', 'toolName'].some(key => Object.hasOwn(v, key))
const inlineBytes = /^[A-Za-z0-9+/]+={0,2}$/
const sameBytesPng = (image: ImageContent, thumbnail: NonNullable<NativeUserImages['items'][number]['thumbnail']>) =>
  image.mimeType === 'image/png' && thumbnail.data === image.data
const encoded = (value: unknown) => Buffer.byteLength(JSON.stringify(value), 'utf8')
const memberCost = (key: string, value: unknown) => key.length + 4 + encoded(value)

export interface HistoryImageSource {
  readonly blocked: boolean
  readonly edited: ReadonlySet<string>
}

/** Source facts only; they do not grant permission to display pixels. */
export function historyImageSource(branch: readonly SessionEntry[]): HistoryImageSource {
  const edited = new Set<string>()
  for (const entry of branch) if (entry.type === 'context_edit') edited.add(entry.targetId)
  return { blocked: false, edited }
}

/** Only exact image scalars from a real SDK window ever reach the codec. The
 * reader can supply precomputed source facts from the same pinned snapshot. */
export async function attachHistoryUserImages(response: NativeHistoryPageResponse, _source: readonly FileEntry[],
  branch: readonly SessionEntry[], window: readonly SessionEntry[], timings: ReadonlyMap<string, TurnTiming | null>,
  check: () => void, jpeg?: HistoryJpegEncoder, links?: ReadonlyMap<string, HistoryToolLink>,
  imageSource?: HistoryImageSource, assistantImagePrivacy?: HistoryAssistantImagePrivacy, previews?: FrozenHistoryPreviews,
  checkpoint?: HistoryCheckpoint, checkWork = check): Promise<void> {
  check()
  const { blocked, edited } = imageSource ?? historyImageSource(branch)
  if (blocked) return
  const page = new Map<object, { receipt: NativeUserImages; shell?: WireMessage }>()
  const tools = new Map<object, NativeToolImages>()
  const candidates: Array<{ entry: SessionEntry; item: NativeUserImages['items'][number]; image: ImageContent }> = []
  let remaining = 1024 * 1024 // Actual G1 frame; history serialization charges the complete envelope.
  for (const [position, entry] of window.entries()) {
    const pause = checkpoint?.(); if (pause) await pause
    if (entry.type !== 'message' || entry.message.role !== 'user' || edited.has(entry.id)) continue
    const original: unknown = entry.message
    if (!record(original) || historyRedacted(original) || privateSource(original) || !Array.isArray(original.content)
      || original.content.some(part => record(part) && privateSource(part))) continue
    const slot = response.page.entries[position]!
    const receipt: NativeUserImages = { version: 1, items: [], omitted: 0 }
    const images: typeof candidates = []
    for (const [partIndex, part] of original.content.entries()) {
      const pause = checkpoint?.(); if (pause) await pause
      if (!record(part) || historyRedacted(part) || part.type !== 'image' || Object.keys(part).length !== 3 || typeof part.mimeType !== 'string'
        || !isNativeAttachmentMimeType(part.mimeType) || typeof part.data !== 'string' || !part.data.length
        || part.data.length % 4 !== 0 || !inlineBytes.test(part.data)) continue
      const item = { partIndex, thumbnail: null }
      receipt.items.push(item)
      images.push({ entry, item, image: { type: 'image', data: part.data, mimeType: part.mimeType } })
    }
    if (!receipt.items.length) continue
    // Expand a previously opaque image-only user's display shell. Keep the
    // original SDK slot ID, cursor and clock; no synthetic message identity.
    const timing = timings.get(entry.id)
    const shell: WireMessage | undefined = slot.message ? undefined : { role: 'user', content: [],
      ...(typeof original.timestamp === 'number' ? { timestamp: original.timestamp } : {}),
      ...(timing === undefined ? {} : { _pionTurnTiming: timing }) }
    const cost = memberCost(NATIVE_USER_IMAGES, receipt) + (shell ? memberCost('message', shell) : 0)
    if (cost > remaining) continue
    remaining -= cost
    page.set(slot, { receipt, shell })
    candidates.push(...images)
  }
  // User previews keep precedence; tool receipts spend the same page quota.
  for (const [position, entry] of window.entries()) {
    const pause = checkpoint?.(); if (pause) await pause
    const row = response.page.entries[position]?.message
    const link = links?.get(entry.id)
    if (row?.role !== 'toolResult' || !link || entry.type !== 'message' || !Object.is(entry.message, link.result)
      || edited.has(entry.id) || edited.has(link.assistantEntryId)) continue
    const tool = historyToolImageCandidates(link, assistantImagePrivacy)
    if (!tool) continue
    const cost = memberCost(NATIVE_TOOL_IMAGES, tool.receipt)
    if (cost > remaining) continue
    remaining -= cost
    tools.set(row, tool.receipt)
    for (const candidate of tool.candidates) candidates.push({ entry, ...candidate })
  }
  // Reserve admitted placeholders before pixel work; only wire output consumes
  // the remaining frame space. Source bytes stay with the original owner.
  const checks = new Set([check])
  for (const { entry, item, image } of candidates) {
    if (!(NATIVE_ATTACHMENT_PREVIEW_MIME_TYPES as readonly string[]).includes(image.mimeType)
      || (image.mimeType !== 'image/png' && !jpeg)) continue
    checkWork()
    const parts = previews?.get(entry)
    const cached = usablePreview(parts?.get(item.partIndex), !!jpeg)
    let thumbnail = cached?.thumbnail
    if (!thumbnail) {
      try {
        thumbnail = await deriveNativeAttachmentThumbnail(image, checkWork, async raster => {
          const ordinary = await encodeNativePreviewPng(raster)
          // Re-encode an already canonical source with a distinct zlib level.
          return Buffer.from(ordinary).toString('base64') === image.data ? encodeNativePreviewPng(raster, 1) : ordinary
        }, jpeg)
      } catch { checkWork(); continue }
      checkWork()
      if (sameBytesPng(image, thumbnail)) continue
      // Save the validated derivative even if this trial has too little wire
      // space. A later range must reserve its own slots and charge the pixels.
      previews?.set(entry, new Map(parts).set(item.partIndex, { thumbnail: Object.freeze(thumbnail), viaHelper: !!jpeg, check }))
    }
    const cost = encoded(thumbnail) - 4 // replaces `null`
    if (cost <= remaining) {
      remaining -= cost
      item.thumbnail = thumbnail
      if (cached) checks.add(cached.check)
    }
  }
  const checkCapture = imageGuard(checks)
  checkCapture()
  if (page.size || tools.size) captures.set(response, { rows: page, tools, check: checkCapture })
}
