import type { FileEntry, SessionEntry } from '@earendil-works/pi-coding-agent'
import { COMPUTER_USE_AGENT_SOURCE_FIELD, COMPUTER_USE_OBSERVE_TOOL, COMPUTER_USE_ACT_TOOL } from '../../../shared/computer-use-agent'
import { NATIVE_ATTACHMENT_PREVIEW_LIMITS as PREVIEW } from '../../../shared/desktop-protocol/native-attachment-preview'
import type { NativeHistoryPageResponse } from '../../../shared/desktop-protocol/native-history'
import { NATIVE_USER_IMAGES, NATIVE_USER_IMAGE_LIMITS as L, type NativeUserImages } from '../../../shared/desktop-protocol/native-user-images'
import type { ImageContent, WireMessage } from '../../../shared/types'
import type { TurnTiming } from '../../../shared/conversation-timing'
import { deriveNativeAttachmentThumbnail } from '../media/attachment-preview'
import { encodeNativePreviewPng } from '../media/attachment-preview-codec'
import { collectToolImages } from '../../../shared/tool-images'
import { NATIVE_TOOL_IMAGES, type NativeToolImages } from '../../../shared/desktop-protocol/native-tool-images'
import type { HistoryToolLink } from './history-file-changes'
import { historyToolImageCandidates } from './history-tool-images'

export type HistoryJpegEncoder = Parameters<typeof deriveNativeAttachmentThumbnail>[3]
type ImageCapture = ReadonlyMap<object, { receipt: NativeUserImages; shell?: WireMessage }>
type ToolImageCapture = ReadonlyMap<object, NativeToolImages>
const captures = new WeakMap<object, { rows: ImageCapture; tools: ToolImageCapture; check: () => void }>()
export function historyImages(page: object) {
  const capture = captures.get(page)
  if (!capture) return
  try { capture.check(); return capture } catch { return undefined }
}

const record = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v)
const privateSource = (v: Record<string, unknown>) => ['widgetKey', 'widgetLines', 'source', 'private', 'tainted', 'screenshot',
  'parentToolCallId', 'toolCallId', 'toolName', COMPUTER_USE_AGENT_SOURCE_FIELD].some(key => Object.hasOwn(v, key))
const computerUseTool = (name: unknown) => name === COMPUTER_USE_OBSERVE_TOOL || name === COMPUTER_USE_ACT_TOOL
const computerUseContent = (content: unknown): boolean => Array.isArray(content) && content.some(part => record(part)
  && (Object.hasOwn(part, COMPUTER_USE_AGENT_SOURCE_FIELD) || (part.type === 'toolCall' && computerUseTool(part.name))))
const imageMime = /^image\/[a-z0-9][a-z0-9.+-]{0,63}$/i
const inlineBytes = /^[A-Za-z0-9+/]+={0,2}$/
const sameBytesPng = (image: ImageContent, thumbnail: NonNullable<NativeUserImages['items'][number]['thumbnail']>) =>
  image.mimeType === 'image/png' && thumbnail.data === image.data
const encoded = (value: unknown) => Buffer.byteLength(JSON.stringify(value), 'utf8')
const memberCost = (key: string, value: unknown) => key.length + 4 + encoded(value)

/** The verified reader supplies the physical window and full tree. Only exact
 * image scalars from a real SDK user content array ever reach the codec. */
export async function attachHistoryUserImages(response: NativeHistoryPageResponse, source: readonly FileEntry[],
  branch: readonly SessionEntry[], window: readonly SessionEntry[], timings: ReadonlyMap<string, TurnTiming | null>,
  check: () => void, jpeg?: HistoryJpegEncoder, links?: ReadonlyMap<string, HistoryToolLink>): Promise<void> {
  // Known ComputerUse provenance is sticky across the full tree. A fork can
  // omit the marker; do not follow its parent path or assume media is public.
  check()
  const header: unknown = source[0]
  if (!record(header) || header.parentSession != null || source.some(entry => {
    if (Object.hasOwn(entry, COMPUTER_USE_AGENT_SOURCE_FIELD)) return true
    switch (entry.type) {
      case 'custom': return entry.customType === 'pion.computer-use.retained.v1'
      case 'custom_message': return computerUseContent(entry.content)
      case 'context_edit': return computerUseContent(entry.replacement?.content)
      case 'message': {
        const message = entry.message
        return Object.hasOwn(message, COMPUTER_USE_AGENT_SOURCE_FIELD)
          || ('toolName' in message && computerUseTool(message.toolName))
          || ('content' in message && computerUseContent(message.content))
      }
      default: return false
    }
  })) return
  const edited = new Set(branch.flatMap(entry => entry.type === 'context_edit' ? [entry.targetId] : []))
  const page = new Map<object, { receipt: NativeUserImages; shell?: WireMessage }>()
  const tools = new Map<object, NativeToolImages>()
  const candidates: Array<{ item: NativeUserImages['items'][number]; image: ImageContent; tool?: true }> = []
  let remaining = L.wireBytes
  for (const [position, entry] of window.entries()) {
    if (entry.type !== 'message' || entry.message.role !== 'user' || edited.has(entry.id)) continue
    const original: unknown = entry.message
    if (!record(original) || privateSource(original) || !Array.isArray(original.content)
      || original.content.some(part => record(part) && privateSource(part))) continue
    const slot = response.page.entries[position]!
    const receipt: NativeUserImages = { version: 1, items: [], omitted: 0 }
    const images: typeof candidates = []
    for (const [partIndex, part] of original.content.entries()) {
      if (!record(part) || part.type !== 'image' || Object.keys(part).length !== 3 || typeof part.mimeType !== 'string'
        || !imageMime.test(part.mimeType) || typeof part.data !== 'string' || !part.data.length
        || part.data.length % 4 !== 0 || !inlineBytes.test(part.data)) continue
      if (receipt.items.length >= L.perMessage) { receipt.omitted++; continue }
      const item = { partIndex, thumbnail: null }
      receipt.items.push(item)
      images.push({ item, image: { type: 'image', data: part.data, mimeType: part.mimeType } })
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
    const row = response.page.entries[position]?.message
    const link = links?.get(entry.id)
    if (row?.role !== 'toolResult' || !link || edited.has(entry.id) || edited.has(link.assistantEntryId)) continue
    const tool = historyToolImageCandidates(link)
    if (!tool) continue
    const cost = memberCost(NATIVE_TOOL_IMAGES, tool.receipt)
    if (cost > remaining) continue
    remaining -= cost
    tools.set(row, tool.receipt)
    for (const candidate of tool.candidates) candidates.push({ ...candidate, tool: true })
  }
  // Reserve every admitted placeholder before pixel work. Both source work and
  // output are bounded even when every item is invalid or compresses very well.
  let attempts = 4, jpegAttempts = 1, inputCharacters = 4 * Math.ceil(PREVIEW.sourceBytes / 3)
  for (const { item, image, tool } of candidates) {
    if (!attempts || remaining < 128 || !inputCharacters) break
    if (image.mimeType !== 'image/png' && !(image.mimeType === 'image/jpeg' && jpeg && jpegAttempts)) continue
    if (image.data.length > inputCharacters) continue
    inputCharacters -= image.data.length
    attempts--
    if (image.mimeType === 'image/jpeg') jpegAttempts--
    check()
    let thumbnail: NativeUserImages['items'][number]['thumbnail']
    try {
      // Reuse the legacy inline admission (MIME, dimensions, canonical base64,
      // animation/profile rules) under the same attempt budget as #100.
      if (tool && !collectToolImages([image]).images.length) continue
      thumbnail = await deriveNativeAttachmentThumbnail(image, check, async raster => {
        const ordinary = await encodeNativePreviewPng(raster)
        // An already canonical input can happen to byte-match the derived PNG.
        // In this case encode the same bounded raster with a distinct zlib level.
        return Buffer.from(ordinary).toString('base64') === image.data ? encodeNativePreviewPng(raster, 1) : ordinary
      }, jpeg)
    } catch { check(); continue }
    check()
    const cost = encoded(thumbnail) - 4 // replaces `null`
    if (cost <= remaining && !sameBytesPng(image, thumbnail)) { remaining -= cost; item.thumbnail = thumbnail }
  }
  check()
  if (page.size || tools.size) captures.set(response, { rows: page, tools, check })
}
