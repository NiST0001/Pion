import type { NativeHistoryIndexResponse, NativeHistoryPageResponse } from '../../../shared/desktop-protocol/native-history'
import { NATIVE_TOOL_IMAGES } from '../../../shared/desktop-protocol/native-tool-images'
import { NATIVE_USER_IMAGES, NATIVE_USER_IMAGE_LIMITS } from '../../../shared/desktop-protocol/native-user-images'
import { NATIVE_FILE_CHANGE } from '../../../shared/desktop-protocol/native-file-change'
import { NATIVE_TOOL_OUTPUT, NATIVE_TOOL_SUMMARY } from '../../../shared/desktop-protocol/native-tool-summary'
import type { WireEntry } from '../../../shared/types'
import { nativeDisplayPayload, NATIVE_DISPLAY_METADATA_BYTES, NATIVE_DISPLAY_NODES, projectHistoryRow } from './display-payload'
import { FILE_CHANGE_WIRE_BYTES, fileChangeForToolResult } from './history-file-changes'
import { encodedHistoryIndexes, encodedHistoryPages } from './history-transfer'
import { historyImages } from './history-user-images'
import type { historyToolSummary } from './tool-summary'

const frameBytes = 1024 * 1024
const envelope = (id: number) => `{"kind":"response","id":${id},"ok":true,"value":`
const envelopeBytes = envelope(Number.MAX_SAFE_INTEGER).length + 1
export const NATIVE_HISTORY_RESPONSE_BYTES = frameBytes
const bytes = (json: string) => Buffer.byteLength(json, 'utf8')
const member = (key: string, value: unknown) => `,${JSON.stringify(key)}:${JSON.stringify(value)}`
const nodeReserve = 64 // Page/transport metadata, excluding separately charged evidence.
const receiptReserve = { file: FILE_CHANGE_WIRE_BYTES, media: NATIVE_USER_IMAGE_LIMITS.wireBytes }

export interface EncodedHistoryRow {
  row: WireEntry
  /** Open slot shell and encoded message separately, to append receipts without re-encoding text. */
  slot: string
  message?: string
  bytes: number
  metadata: number
  nodes: number
  omitted: boolean
  oversized?: boolean
  output?: ReturnType<typeof historyToolSummary>
  /** A result name resolved after selecting the context tail. */
  contextToolName?: string
  file?: boolean
  media?: boolean
}

export function encodeHistoryRow(row: WireEntry, output?: ReturnType<typeof historyToolSummary>): EncodedHistoryRow {
  const { output: projected, metadata, nodes } = projectHistoryRow(row, output)
  const { message, ...rest } = projected as WireEntry
  const slot = JSON.stringify(rest).slice(0, -1)
  const messagePrefix = message === undefined ? undefined : member('message', message).slice(0, -1)
  return { row, slot, message: messagePrefix, bytes: bytes(slot) + (messagePrefix ? bytes(messagePrefix) + 1 : 0) + 1,
    metadata, nodes, output, omitted: row.type === '_pion_omitted' }
}

function splitPage({ page: { entries: _, ...page }, ...rest }: NativeHistoryPageResponse) {
  return [JSON.stringify(rest).slice(0, -1) + ',"page":' + JSON.stringify(page).slice(0, -1) + ',"entries":[', ']}}'] as const
}

/** Numeric offsets in the seed are upper bounds on the final encoded digits.
 * Exact row costs accumulate once, with bounded space for separately verified receipts. */
export function historyFrameBudget(seed: NativeHistoryPageResponse, numeric: boolean) {
  const shellBytes = splitPage(seed).reduce((sum, fragment) => sum + bytes(fragment), envelopeBytes)
  let used = shellBytes + 1 // `done: false` is a byte longer than a terminal seed.
  let nodes = nodeReserve + (seed.liveMatches?.length ?? 0) * 4
  let metadata = 1024
  let file = false, media = false
  return (row: EncodedHistoryRow, count: number, liveBytes: number) => {
    const cost = row.bytes + Number(count !== 0) + liveBytes
    const nextFile = file || row.file, nextMedia = media || row.media
    const reserve = (nextFile ? receiptReserve.file : 0) + (nextMedia ? receiptReserve.media : 0)
    if (used + cost > frameBytes || (count && used + cost + reserve > frameBytes)
      || nodes + row.nodes + (liveBytes ? 4 : 0) > NATIVE_DISPLAY_NODES
      || (numeric && metadata + row.metadata > NATIVE_DISPLAY_METADATA_BYTES)) return false
    used += cost; nodes += row.nodes + (liveBytes ? 4 : 0); metadata += row.metadata
    file = !!nextFile; media = !!nextMedia
    return true
  }
}

export function registerEncodedHistoryPage(response: NativeHistoryPageResponse, rows: readonly EncodedHistoryRow[]): boolean {
  const [head, tail] = splitPage(response)
  const capture = historyImages(response)
  const plain = rows.map(row => `${row.slot}${row.message ? `${row.message}}` : ''}}`)
  let remaining = frameBytes - envelopeBytes - bytes(head) - bytes(tail) - Math.max(0, rows.length - 1)
    - rows.reduce((sum, row) => sum + row.bytes, 0)
  if (remaining < 0) throw new Error('Native history frame budget exceeded')

  let nodes = NATIVE_DISPLAY_NODES - nodeReserve - (response.liveMatches?.length ?? 0) * 4
    - rows.reduce((sum, row) => sum + row.nodes, 0)
  const append = (position: number, field: string, budget: number, fieldNodes: number) => {
    const cost = bytes(field)
    if (cost > remaining || cost > budget || fieldNodes > nodes) return 0
    plain[position] = `${plain[position]!.slice(0, -2)}${field}}}`
    remaining -= cost; nodes -= fieldNodes
    return cost
  }
  // Attach verified file receipts first. Their diff quota and privacy checks
  // are independent of text and retain canonical omitted-line counts.
  let fileBudget = FILE_CHANGE_WIRE_BYTES
  for (const [position, { row }] of rows.entries()) {
    const change = row.message && fileChangeForToolResult(row.message)
    if (change) fileBudget -= append(position, member(NATIVE_FILE_CHANGE, change), fileBudget, 10)
  }
  // Context joins run after packing, so their optional metadata spends only
  // the existing byte/node headroom and never squeezes out admitted text.
  const contextPreviews = new Set<number>()
  for (let position = rows.length - 1; position >= 0; position--) {
    const { message, contextToolName, output } = rows[position]!
    if (!message || contextToolName === undefined) continue
    const name = member('toolName', contextToolName)
    if (output && append(position, name + member(NATIVE_TOOL_SUMMARY, output.text), remaining, 2)) {
      if (output.output) contextPreviews.add(position)
    } else append(position, name, remaining, 1)
  }
  // Prefer newest eligible tool text previews, as in the ordinary projector.
  let toolBudget = 12 * 1024
  for (let position = rows.length - 1; position >= 0 && toolBudget > 0; position--) {
    const { message, output, contextToolName } = rows[position]!
    if (message && output?.output && (contextToolName === undefined || contextPreviews.has(position))) {
      toolBudget -= append(position, member(NATIVE_TOOL_OUTPUT, output.output), toolBudget, 4)
    }
  }
  const json = head + plain.join(',') + tail
  let withImages: string | undefined
  if (capture) {
    const rich = plain.slice()
    let complete = true
    for (const [i, { row, message }] of rows.entries()) {
      const users = capture.rows.get(row)
      const tools = row.message && capture.tools.get(row.message)
      if (users) {
        const receipt = member(NATIVE_USER_IMAGES, users.receipt)
        const field = message ? receipt : `${member('message', users.shell).slice(0, -1)}${receipt}}`
        remaining -= bytes(field)
        nodes -= 4 + users.receipt.items.length * 7 + (message ? 0 : 14)
        if (remaining < 0 || nodes < 0) { complete = false; break }
        rich[i] = `${plain[i]!.slice(0, message ? -2 : -1)}${field}${message ? '}}' : '}'}`
      } else if (tools && message) {
        const field = member(NATIVE_TOOL_IMAGES, tools)
        remaining -= bytes(field)
        nodes -= tools.kind === 'inline' ? 6 + tools.items.length * 7 : 4
        if (remaining < 0 || nodes < 0) { complete = false; break }
        rich[i] = `${plain[i]!.slice(0, -2)}${field}}}`
      }
    }
    if (complete) withImages = head + rich.join(',') + tail
  }
  encodedHistoryPages.set(response, { plain: json, withImages, last: response.transfer?.done === true })
  return !capture || withImages !== undefined
}

/** Charge the same G1 metadata projection (including the envelope). Keep the
 * admitted JSON for the pipe to wrap with its actual request ID. */
export function registerEncodedHistoryIndex(response: NativeHistoryIndexResponse): void {
  const projected = nativeDisplayPayload({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true, value: response }) as { value: unknown }
  const plain = JSON.stringify(projected.value)
  if (bytes(plain) + envelopeBytes > frameBytes - 16 * 1024) throw new Error('Native history index frame budget exceeded')
  encodedHistoryIndexes.set(response, { plain })
}

/** A private record of a Reader projection; the pipe supplies the dispatch ID
 * and still validates the actual byte length, queue admission and owner. */
export function encodeHistoryEnvelope(id: number, json: string): Buffer {
  return Buffer.from(envelope(id) + json + '}')
}
