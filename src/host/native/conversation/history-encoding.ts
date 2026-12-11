import type { NativeHistoryIndexResponse, NativeHistoryPageResponse } from '../../../shared/desktop-protocol/native-history'
import { NATIVE_TOOL_IMAGES } from '../../../shared/desktop-protocol/native-tool-images'
import { NATIVE_USER_IMAGES } from '../../../shared/desktop-protocol/native-user-images'
import { NATIVE_FILE_CHANGE } from '../../../shared/desktop-protocol/native-file-change'
import { NATIVE_TOOL_OUTPUT, NATIVE_TOOL_SUMMARY } from '../../../shared/desktop-protocol/native-tool-summary'
import type { WireEntry } from '../../../shared/types'
import { projectHistoryRow } from './display-payload'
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

export interface EncodedHistoryRow {
  row: WireEntry
  /** Open slot shell and encoded message separately, to append receipts without re-encoding text. */
  slot: string
  message?: string
  bytes: number
  metadata: number
  nodes: number
  omitted: boolean
  output?: ReturnType<typeof historyToolSummary>
  /** Serialized full-page preview, shared by byte admission and publication. */
  outputField?: string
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
  const outputField = messagePrefix && output?.output ? member(NATIVE_TOOL_OUTPUT, output.output) : undefined
  return { row, slot, message: messagePrefix,
    bytes: bytes(slot) + (messagePrefix ? bytes(messagePrefix) + 1 : 0) + 1 + (outputField ? bytes(outputField) : 0),
    metadata, nodes, output, outputField, omitted: row.type === '_pion_omitted' }
}

function splitPage({ page: { entries: _, ...page }, ...rest }: NativeHistoryPageResponse) {
  return [JSON.stringify(rest).slice(0, -1) + ',"page":' + JSON.stringify(page).slice(0, -1) + ',"entries":[', ']}}'] as const
}

/** Numeric offsets in the seed bound final digits; ordinary rows pack by encoded bytes. */
export function historyFrameBudget(seed: NativeHistoryPageResponse, _numeric: boolean) {
  const shellBytes = splitPage(seed).reduce((sum, fragment) => sum + bytes(fragment), envelopeBytes)
  let used = shellBytes + 1 // `done: false` is a byte longer than a terminal seed.
  return (row: EncodedHistoryRow, count: number, liveBytes: number) => {
    const cost = row.bytes + Number(count !== 0) + liveBytes
    // Ordinary pages target one frame; a single large row uses response chunks.
    if (count && used + cost > frameBytes) return false
    used += cost
    return true
  }
}

export function registerEncodedHistoryPage(response: NativeHistoryPageResponse, rows: readonly EncodedHistoryRow[]): boolean {
  const [head, tail] = splitPage(response)
  const capture = historyImages(response)
  const plain = rows.map(row => `${row.slot}${row.message ? `${row.message}}` : ''}}`)
  const remaining = Infinity
  const append = (position: number, field: string, budget: number, _fieldNodes: number) => {
    const cost = bytes(field)
    if (cost > budget) return 0
    plain[position] = `${plain[position]!.slice(0, -2)}${field}}}`
    return cost
  }
  // Attach verified file receipts first. Their diff quota and privacy checks
  // are independent of text and retain canonical omitted-line counts.
  let fileBudget = FILE_CHANGE_WIRE_BYTES
  for (const [position, { row }] of rows.entries()) {
    const change = row.message && fileChangeForToolResult(row.message)
    if (change) fileBudget -= append(position, member(NATIVE_FILE_CHANGE, change), fileBudget, 10)
  }
  // Context joins run after packing; extra receipts use the same response chunks.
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
  let toolBudget = Infinity
  for (let position = rows.length - 1; position >= 0 && toolBudget > 0; position--) {
    const { message, output, outputField, contextToolName } = rows[position]!
    if (message && output?.output && (contextToolName === undefined || contextPreviews.has(position))) {
      toolBudget -= append(position, outputField ?? member(NATIVE_TOOL_OUTPUT, output.output), toolBudget, 4)
    }
  }
  const json = head + plain.join(',') + tail
  let withImages: string | undefined
  if (capture) {
    const rich = plain.slice()
    for (const [i, { row, message }] of rows.entries()) {
      const users = capture.rows.get(row)
      const tools = row.message && capture.tools.get(row.message)
      if (users) {
        const receipt = member(NATIVE_USER_IMAGES, users.receipt)
        const field = message ? receipt : `${member('message', users.shell).slice(0, -1)}${receipt}}`
        rich[i] = `${plain[i]!.slice(0, message ? -2 : -1)}${field}${message ? '}}' : '}'}`
      } else if (tools && message) {
        const field = member(NATIVE_TOOL_IMAGES, tools)
        rich[i] = `${plain[i]!.slice(0, -2)}${field}}}`
      }
    }
    withImages = head + rich.join(',') + tail
  }
  encodedHistoryPages.set(response, { plain: json, withImages, last: response.transfer?.done === true })
  return !capture || withImages !== undefined
}

/** Reader-minted index fields are already whitelisted, including userSnippet's
 * privacy projection. Pack their exact JSON once; retries over the whole index
 * would repeatedly walk and encode landmarks that belong to later frames. */
export function registerEncodedHistoryIndex(response: NativeHistoryIndexResponse): number {
  const { index: { landmarks, ...index }, ...rest } = response
  const shell = (end: number) => JSON.stringify({ ...rest, indexPage: { ...rest.indexPage, end } }).slice(0, -1)
    + ',"index":' + JSON.stringify(index).slice(0, -1) + ',"landmarks":['
  const tail = ']}}'
  let used = envelopeBytes + bytes(shell(rest.indexPage.end)) + bytes(tail)
  const rows: string[] = []
  for (const landmark of landmarks) {
    const json = JSON.stringify(landmark)
    const cost = bytes(json) + Number(rows.length !== 0)
    // As with body rows, an individual large landmark uses response chunks.
    if (rows.length && used + cost > frameBytes) break
    rows.push(json)
    used += cost
  }
  const plain = shell(rest.indexPage.start + rows.length) + rows.join(',') + tail
  encodedHistoryIndexes.set(response, { plain })
  return rows.length
}

/** A private record of a Reader projection; the pipe supplies the dispatch ID
 * and splits the logical response into actual G1 frames while retaining its owner. */
export function encodeHistoryEnvelope(id: number, json: string): Buffer {
  return Buffer.from(envelope(id) + json + '}')
}
