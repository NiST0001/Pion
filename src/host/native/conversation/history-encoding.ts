import { createHash } from 'node:crypto'
import type { NativeHistoryIndexResponse, NativeHistoryPageResponse } from '../../../shared/desktop-protocol/native-history'
import { NATIVE_FILE_CHANGE, type NativeCapturedFileChange } from '../../../shared/desktop-protocol/native-file-change'
import { NATIVE_TOOL_OUTPUT, NATIVE_TOOL_SUMMARY } from '../../../shared/desktop-protocol/native-tool-summary'
import type { WireEntry } from '../../../shared/types'
import { projectHistoryRow } from './display-payload'
import { encodedHistoryIndexes, encodedHistoryPages } from './history-transfer'
import type { historyToolSummary } from './tool-summary'
import { AGENT_FRAME_BYTES as frameBytes } from '../../frame-codec'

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
  imageField?: string
  output?: ReturnType<typeof historyToolSummary>
  /** Serialized full-page preview, shared by byte admission and publication. */
  outputField?: string
  /** A result name resolved after selecting the context tail. */
  contextToolName?: string
  media?: boolean
}

export function encodeHistoryRow(row: WireEntry, output?: ReturnType<typeof historyToolSummary>, change?: NativeCapturedFileChange): EncodedHistoryRow {
  const { output: projected } = projectHistoryRow(row, output)
  const { message, ...rest } = projected as WireEntry
  const slot = JSON.stringify(rest).slice(0, -1)
  const messagePrefix = message === undefined ? undefined
    : member('message', message).slice(0, -1) + (change ? member(NATIVE_FILE_CHANGE, change) : '')
  const outputField = messagePrefix && output?.output ? member(NATIVE_TOOL_OUTPUT, output.output) : undefined
  return { row, slot, message: messagePrefix,
    bytes: bytes(slot) + (messagePrefix ? bytes(messagePrefix) + 1 : 0) + 1 + (outputField ? bytes(outputField) : 0),
    output, outputField }
}

function splitPage({ page: { entries: _, ...page }, ...rest }: NativeHistoryPageResponse) {
  return [JSON.stringify(rest).slice(0, -1) + ',"page":' + JSON.stringify(page).slice(0, -1) + ',"entries":[', ']}}'] as const
}

/** Numeric offsets in the seed bound final digits; ordinary rows pack by encoded bytes. */
export function historyFrameBudget(seed: NativeHistoryPageResponse) {
  const shellBytes = splitPage(seed).reduce((sum, fragment) => sum + bytes(fragment), envelopeBytes)
  let used = shellBytes + 1 // `done: false` is a byte longer than a terminal seed.
  return (row: EncodedHistoryRow, count: number, liveBytes: number, mediaBytes: number) => {
    used += row.bytes + Number(count !== 0) + liveBytes
    // A required first message may span multiple response chunks.
    return count === 0 || used + mediaBytes <= frameBytes
  }
}

export function registerEncodedHistoryPage(response: NativeHistoryPageResponse, rows: readonly EncodedHistoryRow[],
  checkImages?: () => void, windowKeys?: readonly string[]): void {
  let plain = rows.map(row => `${row.slot}${row.message ? `${row.message}}` : ''}}`)
  for (const [position, { message, contextToolName, output, outputField }] of rows.entries()) {
    if (!message) continue
    let fields = ''
    if (contextToolName !== undefined) {
      fields += member('toolName', contextToolName)
      if (output) fields += member(NATIVE_TOOL_SUMMARY, output.text)
    }
    if (output?.output) fields += outputField ?? member(NATIVE_TOOL_OUTPUT, output.output)
    if (fields) plain[position] = plain[position]!.slice(0, -2) + fields + '}}'
  }
  // Hash the admitted wire row, including timing, privacy and file receipts.
  // A media row always travels with its current optional image publication.
  const held = windowKeys && new Set(windowKeys)
  if (held) {
    const keys = response.rowKeys = plain.map((row, i) => rows[i]!.imageField ? null
      : createHash('sha256').update(row).digest('base64url'))
    const missing = (_: unknown, i: number) => !keys[i] || !held.has(keys[i]!)
    response.page.entries = response.page.entries.filter(missing)
    rows = rows.filter(missing)
    plain = plain.filter(missing)
  }
  const [head, tail] = splitPage(response)
  const json = head + plain.join(',') + tail
  const encoded = { plain: json, last: response.transfer?.done === true }
  if (!checkImages || !rows.some(row => row.imageField)) {
    encodedHistoryPages.set(response, encoded)
    return
  }
  const rich = plain.map((text, i) => {
    const { imageField, message } = rows[i]!
    if (!imageField) return text
    const end = message ? -2 : -1
    return text.slice(0, end) + imageField + text.slice(end)
  })
  encodedHistoryPages.set(response, { ...encoded, checkImages, withImages: head + rich.join(',') + tail })
}

/** Reader-minted index fields are already whitelisted, including userSnippet's
 * privacy projection. Pack their exact JSON once; retries over the whole index
 * would repeatedly walk and encode landmarks that belong to later frames. */
export function registerEncodedHistoryIndex(response: NativeHistoryIndexResponse,
  source: NativeHistoryIndexResponse['index']['landmarks']): void {
  const { index: { landmarks, ...index }, ...rest } = response
  const shell = (end: number) => JSON.stringify({ ...rest, indexPage: { ...rest.indexPage, end } }).slice(0, -1)
    + ',"index":' + JSON.stringify(index).slice(0, -1) + ',"landmarks":['
  const tail = ']}}'
  let used = envelopeBytes + bytes(shell(rest.indexPage.end)) + bytes(tail)
  const rows: string[] = []
  for (let i = rest.indexPage.start; i < rest.indexPage.end; i++) {
    const landmark = source[i]!
    const json = JSON.stringify(landmark)
    const cost = bytes(json) + Number(rows.length !== 0)
    // As with body rows, an individual large landmark uses response chunks.
    if (rows.length && used + cost > frameBytes) break
    landmarks.push(landmark)
    rows.push(json)
    used += cost
  }
  response.indexPage.end = rest.indexPage.start + rows.length
  const plain = shell(response.indexPage.end) + rows.join(',') + tail
  encodedHistoryIndexes.set(response, { plain })
}

/** A private record of a Reader projection; the pipe supplies the dispatch ID
 * and splits the logical response into actual G1 frames while retaining its owner. */
export function encodeHistoryEnvelope(id: number, json: string): Buffer {
  return Buffer.from(envelope(id) + json + '}')
}
