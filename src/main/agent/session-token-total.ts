import { createHash } from 'node:crypto'
import { constants, type BigIntStats } from 'node:fs'
import { open, lstat, stat } from 'node:fs/promises'
import { isAbsolute, resolve } from 'node:path'
import type { TokenUsage } from '../../shared/operations'
import { MetadataLine, MetadataTokens, metadataFileStamp, scanMetadataLines } from './session-metadata-projection'

const ENTRY_TYPES = new Set([
  'message', 'thinking_level_change', 'model_change', 'usage', 'compaction',
  'branch_summary', 'custom', 'label', 'session_info', 'custom_message', 'context_edit'
])
type RecordValue = Record<string, unknown>
const record = (value: unknown): value is RecordValue => !!value && typeof value === 'object' && !Array.isArray(value)
const text = (value: unknown): value is string => typeof value === 'string' && value.length > 0
const boundedText = (value: unknown, max: number): value is string => text(value) && value.length <= max && !value.includes('\0')
const identity = (value: unknown): value is string => text(value) && value.length <= 256 && /^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$(?![\s\S])/.test(value)
const timestamp = (value: unknown): boolean => text(value) && Number.isFinite(Date.parse(value))
const tokens = (value: unknown): value is number => typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
const digest = (value: unknown): string => createHash('sha256').update(JSON.stringify(value)).digest('hex')

export interface SessionUsageReceipt {
  entryId: string
  digest: string
  event?: string
  eventDigest?: string
  source: 'model' | 'tool-summary'
  provider?: string
  modelId?: string
  at: number
  usage: TokenUsage
}

export interface SessionUsageSnapshot {
  id: string
  cwd: string
  createdAt: number
  parentSession?: string
  receipt: string
  stamp: string
  bytes: number
  total: number
  receipts: SessionUsageReceipt[]
}

/** A cache hint only after a complete validated read, not source authentication. */
export function sessionUsageFileStamp(stat: { dev: bigint; ino: bigint; size: bigint; mtimeNs: bigint; ctimeNs: bigint }): string {
  return digest([stat.dev, stat.ino, stat.size, stat.mtimeNs, stat.ctimeNs].map(value => value.toString()))
}

type SessionTokenStat = Pick<BigIntStats, 'isFile' | 'dev' | 'ino' | 'size' | 'mtimeNs' | 'ctimeNs'>
export interface SessionTokenFileHandle {
  stat(options: { bigint: true }): Promise<SessionTokenStat>
  read(buffer: Buffer, offset: number, length: number, position: null): Promise<{ bytesRead: number }>
  close(): Promise<void>
}

/** Injectable only for local file reads; no SDK, history writer or authentication. */
export interface SessionTokenFileSystem {
  open(path: string, flags: number): Promise<SessionTokenFileHandle>
  lstat(path: string, options: { bigint: true }): Promise<SessionTokenStat>
}
const localFilesystem: SessionTokenFileSystem = { open, lstat }
const localTokenFilesystem: SessionTokenFileSystem = { open, lstat: (path, options) => stat(path, options) }

/** Opaque, immutable sidebar receipt; only successful reads can seed a fast path. */
export interface SessionTokenSnapshot { readonly total: number }
const tokenSnapshots = new WeakMap<SessionTokenSnapshot, {
  path: string; id: string; cwd: string; filesystem: SessionTokenFileSystem; snapshot: { stamp: string; total: number }
}>()
interface SidebarReadOptions {
  filesystem?: SessionTokenFileSystem
  previous?: SessionTokenSnapshot
}

const isCloseUnknown = (error: unknown): boolean => error !== null
  && (typeof error === 'object' || typeof error === 'function')
  && (error as { closeUnknown?: unknown }).closeUnknown === true

// Retain the actual handle and close operation for explicitly uncertain reads.
const unknownReads = new Map<SessionTokenFileSystem, Map<string, {
  handle: SessionTokenFileHandle; close: Promise<void>; error: SessionUsageReadError
}[]>>()

export class SessionUsageReadError extends Error {
  declare readonly closeUnknown?: true
  constructor(readonly cause?: unknown) {
    super('Session usage unavailable')
    if (isCloseUnknown(cause)) this.closeUnknown = true
  }
}

export type SessionTokenOwner = Readonly<{ id: string; cwd: string }>

/** Capture the ordinary caller-owned fields once, before asynchronous admission. */
export function snapshotSessionTokenOwner({ id, cwd }: SessionTokenOwner): SessionTokenOwner {
  if (!text(id) || !text(cwd) || cwd.includes('\0')) throw new SessionUsageReadError()
  return Object.freeze({ id, cwd })
}

function usageTokens(value: unknown): number | undefined {
  if (!record(value)) return undefined
  for (const key of ['input', 'output', 'cacheRead', 'cacheWrite', 'totalTokens']) {
    if (!tokens(value[key])) return undefined
  }
  for (const key of ['cacheWrite1h', 'reasoning']) {
    if (value[key] !== undefined && !tokens(value[key])) return undefined
  }
  if (!record(value.cost)) return undefined
  for (const key of ['input', 'output', 'cacheRead', 'cacheWrite', 'total']) {
    const cost = value.cost[key]
    if (typeof cost !== 'number' || !Number.isFinite(cost) || cost < 0) return undefined
  }
  // Preserve the SDK's reported total; do not add reasoning/cacheWrite1h again
  // (pi-ai/types: these optional breakdowns are subsets, not extra tokens).
  return value.totalTokens as number
}

/**
 * Read-only total of reported usage in the ENTIRE persisted JSONL file, across
 * branches/compactions; not current context occupancy or remote billing truth.
 * Evidence: SDK core/session-manager appendMessage/appendUsage; cache-warmer
 * appends cache_warm usage; core/usage-totals includes assistant, usage,
 * toolResult, compaction and branch_summary. Pion subagents returns aggregate
 * tool-result usage (agent-loop persists it), NOT separate child usage entries.
 * Never recurse into child files, custom data, details, content or attachments.
 *
 * Sidebar reads share Discovery's selective scalar projection. Native entry,
 * provider-response and tool-result IDs deduplicate reported totals; independent
 * usage entries remain distinct. Missing/invalid totals stay unknown. Transcript
 * strings, display schema and tree proofs belong to their separate consumers.
 * Ledger receipts below retain complete source validation and content hashes.
 */
export async function readSessionTokenTotal(path: string, expected?: { id: string; cwd: string }): Promise<number | undefined> {
  try {
    const owner = expected === undefined ? undefined : snapshotSessionTokenOwner(expected)
    return (await readSidebarTokens(path, owner)).total
  } catch { return undefined }
}

/** Capture each caller before awaiting IO; unchanged sidebar receipts use one path stamp. */
export async function readSessionTokenSnapshot(
  path: string, expected: SessionTokenOwner, options?: SidebarReadOptions
): Promise<SessionTokenSnapshot> {
  const owner = snapshotSessionTokenOwner(expected)
  const filesystem = options?.filesystem ?? localTokenFilesystem
  const snapshot = await readSidebarTokens(path, owner, { filesystem, previous: options?.previous })
  const receipt = Object.freeze({ total: snapshot.total })
  tokenSnapshots.set(receipt, { path, ...owner, filesystem, snapshot })
  return receipt
}

/** Ledger reads every entry and never retains transcript content. */
export async function readSessionUsageSnapshot(
  path: string, expected?: { id: string; cwd: string }, options?: { yield?: () => Promise<void> }
): Promise<SessionUsageSnapshot> {
  const owner = expected === undefined ? undefined : snapshotSessionTokenOwner(expected)
  if (owner && !identity(owner.id)) throw new SessionUsageReadError()
  return readSessionUsage(path, owner, true, options)
}

async function readSessionUsage(
  path: string, owner: SessionTokenOwner | undefined, collectReceipts: boolean,
  options?: { yield?: () => Promise<void> }
): Promise<SessionUsageSnapshot> {
  if (!text(path) || path.includes('\0')) throw new SessionUsageReadError()
  const filesystem = localFilesystem
  const unknown = unknownReads.get(filesystem)?.get(resolve(path))
  if (unknown) throw unknown[0].error
  return readStableFile(path, collectReceipts, async (handle, before) => {
    const fileHash = createHash('sha256')
    const receipts: SessionUsageReceipt[] = []
    let header: SessionUsageHeader | undefined
    const entries = new Map<string, string>()
    const events = new Map<string, string>()
    const decoder = new TextDecoder('utf-8', { fatal: true })
    let hasHeader = false
    let total = 0
    const consume = (line: Buffer): void => {
      const value: unknown = JSON.parse(decoder.decode(line))
      if (!record(value)) throw new Error('record')
      if (!hasHeader) {
        header = parseSessionHeader(value, owner)
        hasHeader = true
        return
      }
      if (!text(value.type) || !ENTRY_TYPES.has(value.type)
        || !identity(value.id) || !timestamp(value.timestamp)
        || (value.parentId !== null && (!identity(value.parentId) || !entries.has(value.parentId)))) throw new Error('entry identity')
      const hash = digest(value)
      const old = entries.get(value.id)
      if (old !== undefined) {
        if (old !== hash) throw new Error('conflicting entry')
        return
      }
      let count = 0
      let eventId: string | undefined
      let eventHash: string | undefined
      let rawUsage: RecordValue | undefined
      let source: SessionUsageReceipt['source'] = 'tool-summary'
      let provider: string | undefined
      let modelId: string | undefined
      let at = Date.parse(value.timestamp as string)
      if (value.type === 'message') {
        if (!record(value.message) || !text(value.message.role)) throw new Error('message')
        const message = value.message
        if (!['assistant', 'toolResult', 'user', 'system', 'bashExecution', 'custom', 'hookMessage'].includes(message.role as string)) throw new Error('unknown message')
        if (message.role !== 'bashExecution' && (!tokens(message.timestamp)
          || (typeof message.content !== 'string' && !Array.isArray(message.content)))) throw new Error('message shape')
        if (message.role === 'assistant' || message.role === 'toolResult') {
          if (!Array.isArray(message.content) || !tokens(message.timestamp)) throw new Error('message shape')
          if (message.role === 'assistant') {
            if (!boundedText(message.provider, 256) || !boundedText(message.model, 256) || !text(message.api)
              || (message.responseModel !== undefined && !boundedText(message.responseModel, 256))
              || !['stop', 'length', 'toolUse', 'error', 'aborted', 'deferred'].includes(message.stopReason as string)) throw new Error('assistant')
            if (message.responseId !== undefined) {
              if (!text(message.responseId)) throw new Error('response identity')
              eventId = JSON.stringify(['assistant', message.provider, message.api, message.responseId])
              eventHash = digest(message)
            }
          } else {
            if (!text(message.toolCallId) || !text(message.toolName) || typeof message.isError !== 'boolean') throw new Error('tool result')
            eventId = JSON.stringify(['toolResult', message.toolCallId])
            eventHash = digest(message)
          }
          if (message.role === 'assistant' || message.usage !== undefined) {
            const parsed = usageTokens(message.usage)
            if (parsed === undefined) throw new Error('message usage')
            count = parsed
            rawUsage = message.usage as RecordValue
            at = message.timestamp as number
            if (message.role === 'assistant') {
              source = 'model'
              provider = message.provider as string
              modelId = (message.responseModel ?? message.model) as string
            }
          }
        } else if (message.usage !== undefined) throw new Error('unrecognized message usage')
      } else if (value.type === 'usage' || value.type === 'compaction' || value.type === 'branch_summary') {
        if (value.type === 'usage' && (!text(value.kind) || !boundedText(value.provider, 256) || !boundedText(value.model, 256))) throw new Error('usage attribution')
        if (value.type === 'compaction' && (typeof value.summary !== 'string' || !identity(value.firstKeptEntryId) || !tokens(value.tokensBefore))) throw new Error('compaction shape')
        if (value.type === 'branch_summary' && (typeof value.summary !== 'string' || !identity(value.fromId))) throw new Error('summary shape')
        if (value.type === 'usage' || value.usage !== undefined) {
          const parsed = usageTokens(value.usage)
          if (parsed === undefined) throw new Error('entry usage')
          count = parsed
          rawUsage = value.usage as RecordValue
          if (value.type === 'usage') {
            source = 'model'
            provider = value.provider as string
            modelId = value.model as string
          }
        }
      } else {
        if (value.usage !== undefined) throw new Error('unknown usage source')
        // Sidebar totals do not depend on display-only metadata payloads. Keep
        // entry identity/deduplication and reject unknown types/usage sources;
        // ledger coverage validation retains the complete existing schema.
        if (collectReceipts) switch (value.type) {
          case 'thinking_level_change':
            if (!text(value.thinkingLevel)) throw new Error('thinking level')
            break
          case 'model_change':
            if (!text(value.provider) || !text(value.modelId)) throw new Error('model')
            break
          case 'custom':
          case 'custom_message':
            if (!text(value.customType)) throw new Error('custom type')
            if (value.type === 'custom_message' && (typeof value.display !== 'boolean'
              || (typeof value.content !== 'string' && !Array.isArray(value.content)))) throw new Error('custom message')
            break
          case 'label':
            if (!identity(value.targetId) || (value.label !== undefined && typeof value.label !== 'string')) throw new Error('label')
            break
          case 'session_info':
            if (value.name !== undefined && typeof value.name !== 'string') throw new Error('session info')
            break
          case 'context_edit':
            if (!identity(value.targetId) || (value.replacement !== null && (!record(value.replacement)
              || (typeof value.replacement.content !== 'string' && !Array.isArray(value.replacement.content))))) throw new Error('context edit')
            break
        }
      }
      if (rawUsage && collectReceipts) {
        if (Math.abs(at) > 8_640_000_000_000_000) throw new Error('usage date')
        const cost = rawUsage.cost as RecordValue
        const usage: TokenUsage = {
          input: rawUsage.input as number, output: rawUsage.output as number,
          cacheRead: rawUsage.cacheRead as number, cacheWrite: rawUsage.cacheWrite as number,
          reasoning: (rawUsage.reasoning ?? 0) as number, total: rawUsage.totalTokens as number, costUsd: cost.total as number
        }
        // Only usage-bearing identity participates: fork re-chaining, labels,
        // summary targets and firstKeptEntryId are deliberately excluded.
        const payloadHash = value.type === 'message' ? digest(value.message)
          : value.type === 'usage' ? digest(value.kind) : digest(value.summary)
        receipts.push({ entryId: value.id, source, ...(provider ? { provider, modelId } : {}), at, usage,
          digest: digest([value.type, source, provider ?? null, modelId ?? null, at, payloadHash,
            usage, rawUsage.cacheWrite1h ?? null, rawUsage.reasoning ?? null,
            [cost.input, cost.output, cost.cacheRead, cost.cacheWrite, cost.total], eventId ?? null]),
          ...(eventId && eventHash ? { event: digest(eventId), eventDigest: eventHash } : {}) })
      }
      if (eventId && eventHash) {
        const previous = events.get(eventId)
        if (previous !== undefined) {
          if (previous !== eventHash) throw new Error('conflicting original event')
          count = 0
        } else events.set(eventId, eventHash)
      }
      entries.set(value.id, hash)
      total += count
      if (!Number.isSafeInteger(total)) throw new Error('total overflow')
    }
    const chunk = Buffer.alloc(64 * 1024)
    let pending: Buffer[] = []
    let pendingBytes = 0
    let bytes = 0
    while (true) {
      const { bytesRead } = await handle.read(chunk, 0, chunk.length, null)
      if (bytesRead === 0) break
      bytes += bytesRead
      fileHash.update(chunk.subarray(0, bytesRead))
      if (!Number.isSafeInteger(bytes) || BigInt(bytes) > before.size) throw new Error('file growth')
      const data = chunk.subarray(0, bytesRead)
      let start = 0
      for (let end = data.indexOf(10); end !== -1; end = data.indexOf(10, start)) {
        const segment = data.subarray(start, end)
        if (pendingBytes) {
          pending.push(segment)
          // Concatenate once per complete line, not once per chunk (quadratic for long lines).
          consume(Buffer.concat(pending, pendingBytes + segment.length))
          pending = []
          pendingBytes = 0
        } else consume(segment)
        start = end + 1
      }
      if (start < data.length) {
        pending.push(Buffer.from(data.subarray(start)))
        pendingBytes += data.length - start
      }
      await options?.yield?.()
    }
    // An incomplete final line may be an in-flight append, never a partial total.
    if (pendingBytes !== 0 || !hasHeader || BigInt(bytes) !== before.size) throw new Error('incomplete file')
    if (!header) throw new Error('header')
    return { ...header, receipt: fileHash.digest('hex'),
      stamp: sessionUsageFileStamp(before), bytes, total, receipts }
  }, filesystem)
}

async function readSidebarTokens(
  path: string, owner?: SessionTokenOwner, options?: SidebarReadOptions
): Promise<{ stamp: string; total: number }> {
  if (!text(path) || path.includes('\0')) throw new SessionUsageReadError()
  const filesystem = options?.filesystem ?? localTokenFilesystem
  const unknown = unknownReads.get(filesystem)?.get(resolve(path))
  if (unknown) throw unknown[0].error
  const previous = options?.previous && tokenSnapshots.get(options.previous)
  if (owner && previous && previous.path === path && previous.id === owner.id
    && previous.cwd === owner.cwd && previous.filesystem === filesystem) {
    const named = await filesystem.lstat(path, { bigint: true })
    if (!named.isFile()) throw new SessionUsageReadError()
    if (previous.snapshot.stamp === metadataFileStamp(named)) return previous.snapshot
  }
  return readStableFile(path, false, async (handle, before) => {
    const tokens = new MetadataTokens()
    let header = false
    const scan = await scanMetadataLines(handle, line => {
      const entry = new MetadataLine(line).project(false)
      if (!header) {
        if (entry.type !== 'session' || !text(entry.id) || !text(entry.cwd)
          || (owner && (entry.id !== owner.id || resolve(entry.cwd) !== resolve(owner.cwd)))) throw new SessionUsageReadError()
        header = true
      }
      tokens.consume(entry)
    })
    const total = tokens.value()
    if (!header || !scan.complete || total === undefined || BigInt(scan.bytes) !== before.size) throw new SessionUsageReadError()
    return { stamp: metadataFileStamp(before), total }
  }, filesystem)
}

type SessionUsageHeader = Pick<SessionUsageSnapshot, 'id' | 'cwd' | 'createdAt' | 'parentSession'>

function parseSessionHeader(value: RecordValue, owner?: SessionTokenOwner): SessionUsageHeader {
  if (value.type !== 'session' || (value.version !== 2 && value.version !== 3)
    || !identity(value.id) || !timestamp(value.timestamp) || !boundedText(value.cwd, 4096)
    || (value.parentSession !== undefined && (!boundedText(value.parentSession, 4096) || !isAbsolute(value.parentSession)))) throw new Error('header')
  if (owner && (value.id !== owner.id || resolve(value.cwd) !== resolve(owner.cwd))) throw new Error('changed owner')
  return { id: value.id, cwd: value.cwd, createdAt: Date.parse(value.timestamp as string),
    ...(value.parentSession !== undefined ? { parentSession: value.parentSession as string } : {}) }
}

async function readStableFile<T>(
  path: string, collectReceipts: boolean,
  read: (handle: SessionTokenFileHandle, before: SessionTokenStat) => Promise<T>,
  filesystem: SessionTokenFileSystem = localFilesystem
): Promise<T> {
  let handle: SessionTokenFileHandle | undefined
  let result: T | undefined
  let failure: unknown
  let failed = false
  let close: Promise<void> | undefined
  const check = (before: SessionTokenStat, after: SessionTokenStat): void => {
    if (!after.isFile() || after.dev !== before.dev || after.ino !== before.ino || after.size !== before.size
      || after.mtimeNs !== before.mtimeNs || after.ctimeNs !== before.ctimeNs) throw new Error('changed file')
  }
  try {
    handle = await filesystem.open(path, collectReceipts
      ? constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK
      : constants.O_RDONLY)
    const before = await handle.stat({ bigint: true })
    if (!before.isFile() || before.size === 0n) throw new Error('empty or non-file')
    if (collectReceipts) check(before, await filesystem.lstat(path, { bigint: true }))
    result = await read(handle, before)
    // Sidebar reads the actual header once and uses the next path stamp as a
    // cache hint. Ledger transactions retain their own complete source checks.
    if (collectReceipts) {
      check(before, await handle.stat({ bigint: true }))
      check(before, await filesystem.lstat(path, { bigint: true }))
    }
  } catch (error) {
    failed = true
    failure = error
  } finally {
    if (handle) {
      try {
        close = handle.close()
        await close
      } catch (error) {
        if (!close) { close = Promise.reject(error); void close.catch(() => undefined) }
        if (!isCloseUnknown(failure) || isCloseUnknown(error)) failure = error
        failed = true
      }
      if (isCloseUnknown(failure)) {
        const error = new SessionUsageReadError(failure)
        let paths = unknownReads.get(filesystem)
        if (!paths) { paths = new Map(); unknownReads.set(filesystem, paths) }
        const key = resolve(path)
        const entries = paths.get(key) ?? []
        entries.push({ handle, close, error })
        paths.set(key, entries)
      }
    }
  }
  if (failed || !result) throw new SessionUsageReadError(failure)
  return result
}
