import { objectRecord as record } from './object-record'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import { NATIVE_ATTACHMENT_PREVIEW_MIME_TYPES } from '../../../shared/desktop-protocol/native-attachment-preview'
import { isNativeAttachmentMimeType, nativeAttachmentExtension } from '../../../shared/desktop-protocol/native-attachments'
import { NATIVE_USER_IMAGES, type NativeUserImages } from '../../../shared/desktop-protocol/native-user-images'
import { NATIVE_TOOL_IMAGES } from '../../../shared/desktop-protocol/native-tool-images'
import type { ImageContent, WireEntry } from '../../../shared/types'
import type { TurnTiming } from '../../../shared/conversation-timing'
import { deriveNativeAttachmentThumbnail } from '../media/attachment-preview'
import { encodeNativePreviewPng } from '../media/attachment-preview-codec'
import type { HistoryToolLink } from './history-file-changes'
import { historyToolImageCandidates, type HistoryAssistantImagePrivacy } from './history-tool-images'
import { historyRedacted } from './history-branch'
import type { HistoryCheckpoint } from './history-work'
import type { NativeDraftSnapshot } from './draft-store'
import { splitReferenceBlocks } from '../media/text-references'

export type HistoryJpegEncoder = Parameters<typeof deriveNativeAttachmentThumbnail>[3]
const privateSource = (v: Record<string, unknown>) => ['widgetKey', 'widgetLines', 'source', 'private',
  'parentToolCallId', 'toolCallId', 'toolName'].some(key => Object.hasOwn(v, key))
const inlineBytes = /^[A-Za-z0-9+/]+={0,2}$/

function userContent(original: unknown): string | unknown[] | undefined {
  if (!record(original) || original.role !== 'user' || historyRedacted(original) || privateSource(original)) return
  const { content } = original
  if (typeof content === 'string') return content
  if (Array.isArray(content) && !content.some(part => record(part) && privateSource(part))) return content
}

function userImage(part: unknown) {
  if (!record(part) || historyRedacted(part) || part.type !== 'image' || Object.keys(part).length !== 3
    || !isNativeAttachmentMimeType(part.mimeType) || typeof part.data !== 'string' || !part.data.length
    || part.data.length % 4 !== 0 || !inlineBytes.test(part.data)) return
  return { type: 'image' as const, data: part.data, mimeType: part.mimeType }
}

/** Host-only input. Use the same admitted parts and order as the image strip. */
export function historyUserDraft(entry: SessionEntry): NativeDraftSnapshot | undefined {
  if (entry.type !== 'message') return
  const content = userContent(entry.message)
  if (content === undefined) return
  const attachments: NativeDraftSnapshot['attachments'] = []
  let text = ''
  if (typeof content === 'string') text = content
  else for (const part of content) {
    if (!record(part) || historyRedacted(part)) continue
    if (part.type === 'text' && typeof part.text === 'string') text += part.text
    const image = userImage(part)
    if (image) attachments.push({ name: `image-${attachments.length + 1}.${nativeAttachmentExtension(image.mimeType)}`,
      mimeType: image.mimeType, bytes: Buffer.from(image.data, 'base64') })
  }
  if (text || attachments.length) return { ...splitReferenceBlocks(text), attachments }
}

type Candidate = { item: NativeUserImages['items'][number]; image: ImageContent }
async function derivePixels(candidates: Candidate[], check: () => void, jpeg?: HistoryJpegEncoder) {
  for (const { item, image } of candidates) {
    if (!(NATIVE_ATTACHMENT_PREVIEW_MIME_TYPES as readonly string[]).includes(image.mimeType)
      || (image.mimeType !== 'image/png' && !jpeg)) continue
    check()
    try {
      const thumbnail = await deriveNativeAttachmentThumbnail(image, check, async raster => {
        const ordinary = await encodeNativePreviewPng(raster)
        // A canonical PNG still needs a distinct derivative, never its original bytes.
        return Buffer.from(ordinary).toString('base64') === image.data ? encodeNativePreviewPng(raster, 1) : ordinary
      }, jpeg)
      if (image.mimeType !== 'image/png' || thumbnail.data !== image.data) item.thumbnail = thumbnail
    } catch { check() } // Keep the exact slot when the codec is unavailable.
  }
}

/** Encode only the selected SDK row admitted by the byte packer. The complete
 * receipt stays with the row even when its pixels need several physical frames. */
export async function historyImageField(entry: SessionEntry, slot: WireEntry, timing: TurnTiming | null | undefined,
  link: HistoryToolLink | undefined, edited: ReadonlySet<string>, check: () => void, jpeg?: HistoryJpegEncoder,
  assistantPrivacy?: HistoryAssistantImagePrivacy, checkpoint?: HistoryCheckpoint, deferToolPixels = false): Promise<string | undefined> {
  if (entry.type !== 'message' || slot.type === '_pion_omitted' || edited.has(entry.id)) return
  if (slot.message?.role === 'toolResult') {
    if (!link || !Object.is(entry.message, link.result) || edited.has(link.assistantEntryId)) return
    const tool = historyToolImageCandidates(link, assistantPrivacy)
    if (!tool) return
    if (!deferToolPixels) await derivePixels(tool.candidates, check, jpeg)
    return `,"${NATIVE_TOOL_IMAGES}":${JSON.stringify(tool.receipt)}`
  }
  const original = entry.message
  const content = userContent(original)
  if (!Array.isArray(content)) return
  const receipt: NativeUserImages = { version: 1, items: [], omitted: 0 }
  const candidates: Candidate[] = []
  for (const [partIndex, part] of content.entries()) {
    const pause = checkpoint?.(); if (pause) await pause
    const image = userImage(part)
    if (!image) continue
    const item = { partIndex, thumbnail: null }
    receipt.items.push(item)
    candidates.push({ item, image })
  }
  if (!candidates.length) return
  await derivePixels(candidates, check, jpeg)
  if (slot.message) return `,"${NATIVE_USER_IMAGES}":${JSON.stringify(receipt)}`
  // Image-only messages retain their real SDK position, identity and clock.
  return `,"message":${JSON.stringify({ role: 'user', content: [],
    ...(typeof original.timestamp === 'number' ? { timestamp: original.timestamp } : {}),
    ...(timing === undefined ? {} : { _pionTurnTiming: timing }), [NATIVE_USER_IMAGES]: receipt })}`
}
