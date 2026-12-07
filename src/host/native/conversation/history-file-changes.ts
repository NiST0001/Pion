import { isAbsolute, relative, resolve } from 'node:path'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { WireEntry } from '../../../shared/types'
import type { NativeCapturedFileChange } from '../../../shared/desktop-protocol/native-file-change'
import { historyRedacted } from './history-branch'
import { finishHistory } from './history-work'

// Match legacy text-preview exclusions, including textual SVG.
const nonText = new Set(`png jpg jpeg gif webp bmp ico svg avif heic heif tif tiff psd exr raw
mp4 webm mov mkv avi m4v mpeg mpg wmv flv 3gp mp3 wav ogg flac aac m4a aiff opus mid midi
pdf doc docx xls xlsx ppt pptx odt ods odp zip gz tgz bz2 xz 7z rar tar zst exe dll so dylib bin wasm o obj a lib class jar
woff woff2 ttf otf eot db sqlite sqlite3 blend fbx glb`.split(/\s+/))
const sensitivePath = /(?:^|[\\/])(?:\.env(?:\.[^\\/]*)?|\.git|\.ssh|\.gnupg|\.aws|\.npmrc|\.netrc|\.pypirc|\.docker|\.config|auth\.json|id_(?:rsa|ed25519)|[^\\/]*(?:password|secret|credential|token)[^\\/]*)(?:[\\/]|$)|\.(?:pem|key|p12|pfx|jks|kdbx)$/i
// Conservative display exclusions for known credential and media forms. This
// is not a general-purpose secret detector. Never send a clipped unsafe prefix.
const unsafeText = /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f\uD800-\uDFFF\uFFFD\p{Bidi_Control}]|-----BEGIN[ -]|\b(?:sk[-_][\w-]{8,}|gh[pousr]_[\w-]{8,}|github_pat_[\w-]{8,}|(?:AKIA|ASIA)[A-Z0-9]{16}|xox[baprs]-[\w-]+|Bearer[\t ]+\S+)|(?:api[_ -]?key|access[_ -]?key|authorization|password|passwd|secret|(?:access|refresh|auth)[_ -]?token|client[_ -]?secret|private[_ -]?key|token)["']?\s*[:=]\s*\S|:\/\/[^\s/@]+:[^\s/@]+@|data:[^\s,]{0,128},|<svg\b|[A-Za-z0-9+/]{96,}={0,2}/iu
const record = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v)
const id = (v: unknown): v is string => typeof v === 'string' && v.length > 0 && v.length <= 512 && !v.includes('\0')
const nested = (r: Record<string, unknown>) => r.parentToolCallId != null || r.widgetKey !== undefined || r.widgetLines !== undefined
const encoded = (value: string) => Buffer.byteLength(JSON.stringify(value), 'utf8')
const MAX_DIFF_BYTES = 4096 // JSON-encoded per receipt
const PAGE_DIFF_BYTES = 16 * 1024
// Up to 200 physical rows; each receipt's metadata, including its enclosing
// key and JSON punctuation, is < 560 bytes. 200 * 560 + 16 KiB < 128 KiB.
export const FILE_CHANGE_WIRE_BYTES = 128 * 1024
const captures = new WeakMap<object, NativeCapturedFileChange>()
const verifiedPages = new WeakSet<object>()

export const isFileChangeHistoryPage = (value: object) => verifiedPages.has(value)
export const fileChangeForToolResult = (message: object) => captures.get(message)

function capture(cwd: string, userEntryId: string, call: Record<string, unknown>, result: Record<string, unknown>, limit: number): NativeCapturedFileChange | undefined {
  const kind = call.name
  const args = call.arguments
  const details = result.details
  if ((kind !== 'edit' && kind !== 'write') || result.toolName !== kind || result.isError !== false
    || historyRedacted(call) || historyRedacted(result) || nested(call) || nested(result) || !record(args) || nested(args)
    || result.binary === true || args.binary === true || historyRedacted(args) || historyRedacted(details)
    || (record(details) && (details.binary === true || nested(details)))
    || !Array.isArray(result.content) || !result.content.every(part => record(part) && !historyRedacted(part) && !nested(part)
      && part.type === 'text' && typeof part.text === 'string')) return
  const path = args.path
  if (typeof path !== 'string' || !path.trim() || encoded(path) > 256 || encoded(userEntryId) > 128
    || /[\\\r\n\t]|:\/\/|^~|(?:^|\/)\.\.(?:\/|$)/.test(path)
    || sensitivePath.test(path) || unsafeText.test(path) || unsafeText.test(userEntryId)) return
  const within = relative(cwd, resolve(cwd, path))
  if (!within || within === '..' || within.startsWith('../') || isAbsolute(within)) return
  const name = path.split(/[\\/]/).at(-1) ?? ''
  if (!name || (name.includes('.') && nonText.has(name.slice(name.lastIndexOf('.') + 1).toLowerCase()))) return
  const body = kind === 'write' ? args.content : record(details) ? details.diff : undefined
  if (typeof body !== 'string' || (!body && kind === 'edit')
    || (kind === 'write' && Object.keys(args).some(key => key !== 'path' && key !== 'content'))) return
  let additions = 0, deletions = 0, lines = 0, bytes = 2, clipped = false
  const preview: string[] = []
  for (let start = 0; body;) {
    const boundary = body.indexOf('\n', start)
    const line = body.slice(start, boundary === -1 ? undefined : boundary)
    lines++
    // SDK edit display diff contains numbered +/-/context lines and its gap
    // marker. Do not interpret a generic patch or extension result text as one.
    const prefix = kind === 'edit' ? /^(?:[+\- ] *[1-9]\d* | +\.\.\.$)/.exec(line) : null
    if (kind === 'edit' && !prefix) return
    const text = prefix ? line.slice(prefix[0].length) : line
    if (unsafeText.test(text) || /\r(?!$)/.test(text)) return
    if (kind === 'write' || line.startsWith('+')) additions++
    else if (line.startsWith('-')) deletions++
    if (!clipped) {
      // Avoid allocating a preview or JSON string for a line that is already too long.
      if (line.length > limit) clipped = true
      else {
        const display = kind === 'write' ? `+${lines} ${line}` : line
        const cost = encoded(display) - 2 + (preview.length ? 2 : 0)
        if (bytes + cost <= limit) { preview.push(display); bytes += cost }
        else clipped = true
      }
    }
    if (boundary === -1) break
    start = boundary + 1
  }
  return { version: 1, userEntryId, path, kind, additions, deletions, diff: preview.join('\n'), omittedLines: lines - preview.length }
}

export interface HistoryToolLink {
  assistantEntryId: string
  assistant: Record<string, unknown>
  name: string
  userEntryId: string
  call: Record<string, unknown>
  callPartIndex?: number
  result: Record<string, unknown>
}

/** Resolve original IDs before projecting any result text. Only page IDs are
 * indexed, but duplicates on the full selected ancestry invalidate the link.
 * Off-branch rows and custom replacements are not inputs. */
export function resolveHistoryTools(branch: readonly SessionEntry[], window: readonly SessionEntry[]): ReadonlyMap<string, HistoryToolLink> {
  const wanted = new Set<string>()
  for (const entry of window) {
    if (entry.type === 'message' && entry.message.role === 'toolResult' && id(entry.message.toolCallId)) {
      wanted.add(entry.message.toolCallId)
    }
  }
  return finishHistory(scanHistoryTools(branch, wanted))
}

export function* scanHistoryTools(branch: readonly SessionEntry[], wanted: ReadonlySet<string>): Generator<void, ReadonlyMap<string, HistoryToolLink>> {
  const links = new Map<string, HistoryToolLink>()
  if (!wanted.size) return links
  const calls = new Map<string, { assistantEntryId: string; assistant: Record<string, unknown>; userEntryId: string; group: number; call: Record<string, unknown>; callPartIndex: number } | null>()
  const results = new Map<string, { entryId: string; userEntryId: string; group: number; result: Record<string, unknown> } | null>()
  let userEntryId = '', group = 0
  for (const entry of branch) {
    yield
    if (entry.type === 'compaction' || entry.type === 'branch_summary') { group++; continue }
    if (entry.type !== 'message' || !record(entry.message)) continue
    const message: Record<string, unknown> = entry.message
    if (message.role === 'user') {
      userEntryId = !historyRedacted(message) && !nested(message) && (typeof message.content === 'string' || (Array.isArray(message.content)
        && !message.content.some(part => record(part) && nested(part))
        && (!message.content.length || message.content.some(part => record(part) && !historyRedacted(part)
          && part.type === 'text' && typeof part.text === 'string'))))
        ? entry.id : ''
      group++
    } else if (message.role === 'assistant') {
      group++
      if (!Array.isArray(message.content)) continue
      const opaque = historyRedacted(message) || nested(message) || message.content.some(p => !record(p) || !id(p.type) || nested(p)
        || (p.type === 'text' && typeof p.text !== 'string'))
      for (const [callPartIndex, part] of message.content.entries()) {
        yield
        if (!record(part) || part.type !== 'toolCall' || !id(part.id) || !wanted.has(part.id)) continue
        // A hidden ID still consumes its identity; a later duplicate stays ambiguous.
        calls.set(part.id, calls.has(part.id) || opaque || historyRedacted(part) || !id(part.name)
          ? null : { assistantEntryId: entry.id, assistant: message, userEntryId, group, call: part, callPartIndex })
      }
    } else if (message.role === 'toolResult' && id(message.toolCallId) && wanted.has(message.toolCallId)) {
      results.set(message.toolCallId, results.has(message.toolCallId) || historyRedacted(message)
        ? null : { entryId: entry.id, userEntryId, group, result: message })
    }
  }
  for (const [callId, result] of results) {
    yield
    const call = calls.get(callId)
    if (!call || !result || call.group !== result.group || call.userEntryId !== result.userEntryId) continue
    const name = call.call.name
    if (!id(name) || result.result.toolName !== name || nested(result.result)) continue
    // Context makes the whole tool-result row opaque on any redacted part.
    const { content } = result.result
    if (Array.isArray(content) && content.some(historyRedacted)) continue
    links.set(result.entryId, { assistantEntryId: call.assistantEntryId, assistant: call.assistant, name, userEntryId: call.userEntryId, call: call.call,
      callPartIndex: call.callPartIndex, result: result.result })
  }
  return links
}

/** Reuse full-body screening only for the same frozen row and exact diff
 * quota within one forward request. */
export type HistoryFileChangeTrials = WeakMap<object, { limit: number; cost: number; change?: NativeCapturedFileChange }>

/** Weak associations are intentionally absent from raw JSON. Body suppression
 * is decided before capture, regardless of preview eligibility or budget. */
export function attachHistoryFileChanges(page: object, cwd: string, links: ReadonlyMap<string, HistoryToolLink>,
  entries: readonly WireEntry[], trials?: HistoryFileChangeTrials): void {
  let remaining = PAGE_DIFF_BYTES
  for (const entry of entries) {
    const message = entry.message
    if (message?.role !== 'toolResult' || message.isError !== false) continue
    const link = links.get(entry.id)
    if (!link?.userEntryId || historyRedacted(link.assistant)) continue
    const limit = Math.min(remaining, MAX_DIFF_BYTES)
    let trial = trials?.get(message)
    if (trial?.limit !== limit) {
      const change = capture(cwd, link.userEntryId, link.call, link.result, limit)
      trial = { limit, cost: change ? encoded(change.diff) - 2 : 0, change: change && Object.freeze(change) }
      trials?.set(message, trial)
    }
    if (trial.change) captures.set(message, trial.change)
    else captures.delete(message)
    remaining -= trial.cost
  }
  verifiedPages.add(page)
}
