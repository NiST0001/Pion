import { stat, open, readdir, type FileHandle } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { setImmediate } from 'node:timers/promises'
import type { SessionMeta } from '../../shared/types'
import { MetadataLine, MetadataTokens, metadataFileStamp, scanMetadataLines } from './session-metadata-projection'

type RecordValue = Record<string, unknown>
const record = (value: unknown): value is RecordValue => !!value && typeof value === 'object' && !Array.isArray(value)
const text = (value: unknown): value is string => typeof value === 'string' && value.length > 0
const validTime = (value: number): boolean => Number.isFinite(value) && Number.isFinite(new Date(value).getTime())
const missing = (error: unknown): boolean => record(error) && error.code === 'ENOENT'

/** SDK bucket encoding, without getDefaultSessionDir's mkdir side effect. */
export function sessionDiscoveryDirectory(cwd: string, agentDir: string): string {
  const name = `--${resolve(cwd).replace(/^[/\\]/, '').replace(/[/\\:]/g, '-')}--`
  return join(resolve(agentDir), 'sessions', name)
}

export class SessionDiscoveryError extends Error {
  constructor() { super('Session discovery unavailable') }
}

interface CachedFile { stamp: string; meta: SessionMeta }
interface Scan {
  rows: CachedFile[]
  changed: Promise<void>
  wake: () => void
  done: boolean
  partial: boolean
  result: Promise<CachedFile[]>
}
interface Bucket { files: Map<string, CachedFile>; pending?: Scan }

/** Cold read-only metadata. Each scan owns its FS work, including actual close.
 * Stream yields each ready file in discovery order; list returns final mtime order.
 * Retired consumers leave the shared scan running for its remaining subscribers.
 */
export class SessionDiscovery {
  private readonly buckets = new Map<string, Bucket>()

  constructor(
    private readonly agentDir: () => string,
    private readonly yieldRead: () => Promise<void> = () => setImmediate(),
    private readonly maxBuckets = 64,
    private readonly botDirectory?: (cwd: string) => string | undefined
  ) {}

  private acquire(cwd: string, options?: { signal?: AbortSignal }) {
    options?.signal?.throwIfAborted()
    const owner = resolve(cwd), root = resolve(this.agentDir())
    const directory = this.botDirectory?.(owner) ?? sessionDiscoveryDirectory(owner, root)
    let bucket = this.buckets.get(directory)
    if (!bucket) {
      // Capacity is a settled-cache hint. Actual scans may temporarily exceed it.
      for (const [key, value] of this.buckets) {
        if (this.buckets.size < this.maxBuckets) break
        if (!value.pending) this.buckets.delete(key)
      }
      bucket = { files: new Map() }
    }
    this.buckets.delete(directory)
    this.buckets.set(directory, bucket)
    if (!bucket.pending) {
      const captured = bucket
      const scan: Scan = { rows: [], changed: Promise.resolve(), wake: () => {}, done: false, partial: false, result: Promise.resolve([]) }
      const nextChange = () => { scan.changed = new Promise<void>(accept => { scan.wake = accept }) }
      nextChange()
      captured.pending = scan
      scan.result = this.scan(directory, captured, row => {
        scan.rows.push(row)
        scan.wake()
        nextChange()
      }, () => { scan.partial = true }).catch(() => { throw new SessionDiscoveryError() }).finally(() => {
        scan.done = true
        captured.pending = undefined
        scan.wake()
      })
      // Rejection observation only; drain() awaits the actual scan and file closes
      // even after the last stream consumer has retired.
      void scan.result.catch(() => {})
    }
    return { owner, root, scan: bucket.pending! }
  }

  async list(cwd: string, options?: { signal?: AbortSignal }): Promise<SessionMeta[]> {
    const { owner, root, scan } = this.acquire(cwd, options)
    const sessions = await scan.result
    options?.signal?.throwIfAborted()
    if (root !== resolve(this.agentDir())) throw new SessionDiscoveryError()
    return sessions.filter(row => row.meta.projectCwd === owner).map(row => ({ ...row.meta }))
  }

  async *stream(cwd: string, options?: { signal?: AbortSignal }): AsyncIterable<SessionMeta> {
    const { owner, root, scan } = this.acquire(cwd, options)
    let index = 0
    for (;;) {
      options?.signal?.throwIfAborted()
      if (root !== resolve(this.agentDir())) throw new SessionDiscoveryError()
      while (index < scan.rows.length) {
        const { meta } = scan.rows[index++]
        if (meta.projectCwd === owner) yield { ...meta }
        options?.signal?.throwIfAborted()
        if (root !== resolve(this.agentDir())) throw new SessionDiscoveryError()
      }
      if (scan.done) {
        await scan.result
        if (scan.partial) throw new SessionDiscoveryError()
        return
      }
      await scan.changed
    }
  }

  /** Wait for actual scans and their file closes, including abandoned streams. */
  async drain(): Promise<void> {
    await Promise.allSettled([...this.buckets.values()].flatMap(bucket => bucket.pending ? [bucket.pending.result] : []))
  }

  private async scan(directory: string, bucket: Bucket, publish: (row: CachedFile) => void, markPartial: () => void): Promise<CachedFile[]> {
    let names: string[]
    try { names = (await readdir(directory)).filter(name => name.endsWith('.jsonl')).sort((a, b) => b.localeCompare(a)) }
    catch (error) {
      if (missing(error)) { bucket.files.clear(); return [] }
      // Keep existing displayed facts; the failed refresh still reports its error.
      for (const row of bucket.files.values()) publish(row)
      throw error
    }
    const discovered = new Map<string, CachedFile>()
    let failed = false
    for (const name of names) {
      const path = join(directory, name)
      let row: CachedFile | undefined
      try { row = await this.readFile(path, bucket.files.get(path)) }
      catch { row = bucket.files.get(path); failed = true; markPartial() }
      if (row) { discovered.set(path, row); publish(row) }
      await this.yieldRead()
    }
    if (!discovered.size && failed) throw new SessionDiscoveryError()
    bucket.files = discovered
    return [...discovered.values()].sort((a, b) => b.meta.mtime - a.meta.mtime)
  }

  private async readFile(path: string, cached?: CachedFile): Promise<CachedFile> {
    const named = await stat(path, { bigint: true })
    if (!named.isFile()) throw new SessionDiscoveryError()
    const hint = metadataFileStamp(named)
    if (cached?.stamp === hint) return cached
    const handle = await open(path, 'r')
    try { return { stamp: hint, meta: await readMetadata(handle, path, this.yieldRead) } }
    finally { await handle.close() }
  }
}

/** Same header identity for discovery and single-row favorites. */
export function sessionDiscoveryHeader(entry: RecordValue) {
  if (entry.type !== 'session' || !text(entry.id) || !text(entry.cwd) || !text(entry.timestamp)) throw new SessionDiscoveryError()
  const time = Date.parse(entry.timestamp)
  if (!validTime(time)) throw new SessionDiscoveryError()
  return { id: entry.id, projectCwd: resolve(entry.cwd), time }
}

/** Retain only the current physical line and the bounded sidebar preview. */
async function readMetadata(handle: FileHandle, path: string, yieldRead: () => Promise<void>): Promise<SessionMeta> {
  let meta: SessionMeta | undefined
  let headerTime = 0, lastActivity: number | undefined, preview: string | undefined
  const tokens = new MetadataTokens()
  const consume = (line: Buffer): void => {
    if (!line.length || !line.some(byte => byte > 32)) return
    const entry = new MetadataLine(line).project(preview === undefined)
    tokens.consume(entry)
    if (!meta) {
      const header = sessionDiscoveryHeader(entry)
      headerTime = header.time
      meta = { projectCwd: header.projectCwd, path, id: header.id, timestamp: new Date(headerTime).toISOString(),
        mtime: headerTime, preview: '(no messages)', messageCount: 0 }
      return
    }
    if (entry.type === 'session_info') meta.name = typeof entry.name === 'string'
      ? entry.name.trim().replace(/[\uD800-\uDFFF]/gu, '\uFFFD') || undefined : undefined
    if (entry.type !== 'message') return
    meta.messageCount++
    const message = entry.message
    if (!record(message) || !Object.hasOwn(message, 'content') || (message.role !== 'user' && message.role !== 'assistant')) return
    const activity = typeof message.timestamp === 'number' ? message.timestamp
      : typeof entry.timestamp === 'string' ? Date.parse(entry.timestamp) : undefined
    if (typeof activity === 'number' && validTime(activity)) lastActivity = Math.max(lastActivity ?? 0, activity)
    if (message.role !== 'user' || preview !== undefined || Object.hasOwn(message, 'widgetKey') || Object.hasOwn(message, 'widgetLines')) return
    // MetadataLine already decodes only the visible 120-scalar prefix.
    if (typeof message.content === 'string' && message.content) preview = message.content
  }
  const scan = await scanMetadataLines(handle, consume, yieldRead)
  if (!meta) throw new SessionDiscoveryError()
  meta.mtime = lastActivity !== undefined && lastActivity > 0 ? lastActivity : headerTime
  meta.preview = preview ?? '(no messages)'
  const total = scan.complete ? tokens.value() : undefined
  if (total !== undefined) meta.totalTokens = total
  return meta
}
