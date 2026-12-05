import type { ImageContent } from '../../../shared/types'
import { COMPUTER_USE_AGENT_SOURCE_FIELD } from '../../../shared/computer-use-agent'
import { IMAGE_GENERATION_TOOL_NAME, generatedImageModelInfo } from '../../../shared/image-generation'
import { MAX_TOOL_IMAGE_BASE64_LENGTH, MAX_TOOL_IMAGES } from '../../../shared/tool-images'
import type { NativeToolImages } from '../../../shared/desktop-protocol/native-tool-images'
import { isNativeAttachmentMimeType } from '../../../shared/desktop-protocol/native-attachments'
import type { HistoryToolLink } from './history-file-changes'

const record = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === 'object' && !Array.isArray(value)
const privateKey = /^(?:_?pion.*(?:source|receipt|private|capture)|source|private|tainted|screenshot|capture|parentToolCallId|widgetKey|widgetLines)$/i
const privateRecord = (value: Record<string, unknown>) => Object.keys(value).some(key => key === COMPUTER_USE_AGENT_SOURCE_FIELD || privateKey.test(key))
const excludedTool = /(?:computer[-_ ]?(?:use|act|observe)|screenshot|screen[-_ ]?capture)/i

/** Only the frozen transfer may share this assistant-wide veto across results/pages. */
export type HistoryAssistantImagePrivacy = WeakMap<HistoryToolLink['assistant'], boolean>

function assistantIsPrivate(assistant: HistoryToolLink['assistant'], cache?: HistoryAssistantImagePrivacy): boolean {
  const cached = cache?.get(assistant)
  if (cached !== undefined) return cached
  const blocked = privateRecord(assistant) || !Array.isArray(assistant.content)
    || assistant.content.some(part => !record(part) || privateRecord(part))
  cache?.set(assistant, blocked)
  return blocked
}

/** The link is resolved from the original SDK branch, never a peer-supplied
 * display receipt. Ordinary result images carry no privileged source authority. */
export function historyToolImageCandidates(link: HistoryToolLink, assistantPrivacy?: HistoryAssistantImagePrivacy): {
  receipt: NativeToolImages; candidates: Array<{ item: Extract<NativeToolImages, { kind: 'inline' }>['items'][number]; image: ImageContent }>
} | undefined {
  const { assistantEntryId, assistant, name, call, result } = link
  if (result.isError !== false || excludedTool.test(name) || !Array.isArray(result.content) || result.content.length > 128
    || (name !== IMAGE_GENERATION_TOOL_NAME && !result.content.some(part => record(part) && part.type === 'image'))
    || privateRecord(call) || privateRecord(result) || (record(result.details) && privateRecord(result.details))
    || result.content.some(part => !record(part) || privateRecord(part)) || assistantIsPrivate(assistant, assistantPrivacy)) return
  const candidates: Array<{ item: Extract<NativeToolImages, { kind: 'inline' }>['items'][number]; image: ImageContent }> = []
  // A name or serialized imageGeneration detail never grants access to the
  // generated-image store. Likewise a copied generated receipt is not inline media.
  const generated = record(result.details) && Object.hasOwn(result.details, 'imageGeneration')
  if (name === IMAGE_GENERATION_TOOL_NAME) {
    if (!generated || !record(result.details) || !generatedImageModelInfo(result.details.imageGeneration)) return
    return { receipt: { version: 1, kind: 'generated-unavailable', assistantEntryId }, candidates }
  }
  if (generated) return
  const receipt: Extract<NativeToolImages, { kind: 'inline' }> = { version: 1, kind: 'inline', assistantEntryId, items: [], omitted: 0 }
  for (const [partIndex, part] of result.content.entries()) {
    if (!record(part) || part.type !== 'image' || Object.keys(part).length !== 3 || !Object.hasOwn(part, 'data') || !Object.hasOwn(part, 'mimeType')
      || !isNativeAttachmentMimeType(part.mimeType) || typeof part.data !== 'string'
      || !part.data.length || part.data.length > MAX_TOOL_IMAGE_BASE64_LENGTH || part.data.length % 4 !== 0
      || /^(?:data:|https?:|file:)/i.test(part.data)) continue
    if (receipt.items.length === MAX_TOOL_IMAGES) { receipt.omitted++; continue }
    const item = { partIndex, thumbnail: null }
    receipt.items.push(item)
    candidates.push({ item, image: { type: 'image', mimeType: part.mimeType, data: part.data } })
  }
  return receipt.items.length ? { receipt, candidates } : undefined
}
