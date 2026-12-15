import { mkdir, open, rename, writeFile } from 'node:fs/promises'
import { dirname, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import type {
  RunOperation,
  RunOperationState,
  RunTelemetryQuery,
  TokenUsage
} from '../shared/operations'

import { addTokenUsage, normalizeTokenUsage } from './agent/utils'
import { compareMetricsRuns, isRunMetricsCandidate } from '../shared/operations'

interface RunStoreFile {
  version: 1
  runs: RunOperation[]
  usageReceipts?: { key: string; at: number }[]
  usageReplayFloor?: number
}

const WRITE_DEBOUNCE_MS = 300
const ACTIVE_STATES = new Set<RunOperationState>(['dispatching', 'running', 'ending'])

export const EMPTY_TOKEN_USAGE: TokenUsage = {
  input: 0,
  output: 0,
  cacheRead: 0,
  cacheWrite: 0,
  reasoning: 0,
  total: 0,
  costUsd: 0
}

// Steering can run alongside its parent. Count shared wall time only once.
function runTimes(runs: RunOperation[], backendId?: string) {
  const startOf = (run: RunOperation) => run.agentStartedAt ?? run.dispatchedAt
  let runningSince: number | undefined, totalRunningSince: number | undefined, durationMs: number | undefined
  let timedCount = 0, finishedDurationMs = 0, coveredUntil = 0
  for (const run of runs.toSorted((a, b) => (startOf(a) ?? 0) - (startOf(b) ?? 0))) {
    const start = startOf(run)
    // interruptedAt alone can be the next launch's recovery clock.
    const end = run.agentEndedAt ?? run.settledAt
    if (start === undefined) continue
    if (end !== undefined && end >= start) {
      if (run === runs[0]) durationMs = end - start
      if (totalRunningSince === undefined) {
        finishedDurationMs += Math.max(0, end - Math.max(coveredUntil, start))
        coveredUntil = Math.max(coveredUntil, end)
      }
    } else if (end === undefined && run.state === 'running' && backendId && run.usageBackendId === backendId) {
      if (run === runs[0]) runningSince = start
      totalRunningSince ??= Math.max(coveredUntil, start)
    } else continue
    timedCount++
  }
  return { durationMs, runningSince, totalRunningSince, timedCount, finishedDurationMs }
}

function cloneRun(run: RunOperation): RunOperation {
  return structuredClone(run)
}

function normalizeRun(value: unknown): RunOperation | null {
  if (!value || typeof value !== 'object') return null
  const run = value as Partial<RunOperation>
  if (typeof run.id !== 'string' || typeof run.cwd !== 'string' || typeof run.createdAt !== 'number') {
    return null
  }
  const state: RunOperationState = typeof run.state === 'string'
    ? run.state as RunOperationState
    : 'interrupted'
  return {
    id: run.id,
    cwd: resolve(run.cwd),
    sessionPath: typeof run.sessionPath === 'string' ? resolve(run.sessionPath) : undefined,
    sessionId: run.sessionId,
    usageBackendId: typeof run.usageBackendId === 'string' ? run.usageBackendId : undefined,
    kind: run.kind ?? 'prompt',
    state,
    createdAt: run.createdAt,
    dispatchedAt: run.dispatchedAt,
    agentStartedAt: run.agentStartedAt,
    agentEndedAt: run.agentEndedAt,
    settledAt: run.settledAt,
    interruptedAt: run.interruptedAt,
    provider: run.provider,
    modelId: run.modelId,
    contextWindow: run.contextWindow,
    prompt: run.prompt && typeof run.prompt.message === 'string'
      ? { message: run.prompt.message, images: Array.isArray(run.prompt.images) ? run.prompt.images : [] }
      : { message: '', images: [] },
    promptPreview: typeof run.promptPreview === 'string' ? run.promptPreview : '',
    recoveredFromRunId: run.recoveredFromRunId,
    checkpoint: run.checkpoint && typeof run.checkpoint.id === 'string'
      ? { ...run.checkpoint }
      : undefined,
    usage: { ...EMPTY_TOKEN_USAGE, ...(run.usage ?? {}) },
    liveUsage: run.liveUsage ? { ...EMPTY_TOKEN_USAGE, ...run.liveUsage } : undefined,
    contextTokens: run.contextTokens,
    contextPressure: run.contextPressure,
    contextUsagePending: run.contextUsagePending === true,
    tools: Array.isArray(run.tools) ? run.tools : [],
    compactions: Array.isArray(run.compactions) ? run.compactions : [],
    stopReason: run.stopReason,
    error: run.error,
    revision: typeof run.revision === 'number' ? run.revision : 0
  }
}

/** Atomic ledger for Agent runs and recovery intents. */
export class RunStore {
  private readonly runs = new Map<string, RunOperation>()
  private readonly listeners = new Set<(run: RunOperation) => void>()
  private readonly invalidations = new Set<() => void>()
  readonly filePath: string
  private readonly usageReceipts = new Map<string, number>()
  // Older ledgers discarded IDs through this timestamp. Never advance it for new receipts.
  private usageReplayFloor = 0
  private loaded = false
  private loadPromise: Promise<void> | null = null
  private shutdownPromise: Promise<void> | null = null
  private closing = false
  private dirty = false
  private writeTimer: ReturnType<typeof setTimeout> | null = null
  private writeQueue: Promise<void> = Promise.resolve()

  constructor(filePath: string) {
    this.filePath = resolve(filePath)
  }

  load(): Promise<void> {
    if (this.closing) return Promise.reject(new Error('运行记录存储正在关闭'))
    if (this.loadPromise) return this.loadPromise
    this.loadPromise = this.loadFile().catch((error: unknown) => {
      this.loadPromise = null
      // A repaired file replaces the failed read, including any decoded prefix.
      this.runs.clear()
      this.usageReceipts.clear()
      this.usageReplayFloor = 0
      this.dirty = false
      throw error
    })
    return this.loadPromise
  }

  private async loadFile(): Promise<void> {
    let recovered = false
    let handle
    try {
      handle = await open(this.filePath, 'r')
    } catch (error) {
      if ((error as NodeJS.ErrnoException)?.code === 'ENOENT') {
        this.loaded = true
        return
      }
      throw error
    }
    let text: string
    try {
      text = await handle.readFile('utf8')
    } finally {
      await handle.close()
    }
    {
      const parsed: unknown = JSON.parse(text)
      if (!parsed || typeof parsed !== 'object' || (parsed as RunStoreFile).version !== 1
        || !Array.isArray((parsed as RunStoreFile).runs)) throw new Error('无效的运行记录文件')
      const ledger = parsed as RunStoreFile
      const floor = ledger.usageReplayFloor
      this.usageReplayFloor = typeof floor === 'number' && Number.isFinite(floor) && floor >= 0 ? floor : 0
      for (const receipt of Array.isArray(ledger.usageReceipts) ? ledger.usageReceipts : []) {
        if (receipt && typeof receipt.key === 'string' && Number.isFinite(receipt.at)) this.usageReceipts.set(receipt.key, receipt.at)
      }
      for (const value of ledger.runs) {
        const run = normalizeRun(value)
        if (!run) throw new Error('无效的运行记录文件')
        if (ACTIVE_STATES.has(run.state)) {
          const now = Date.now()
          run.state = 'interrupted'
          run.interruptedAt = now
          run.error = run.error ?? 'Oneiron 在本轮完成前退出；为避免重复工具副作用，未自动重放。'
          run.liveUsage = undefined
          run.tools = run.tools.map((tool) => tool.state === 'running'
            ? { ...tool, state: 'interrupted', endedAt: now, durationMs: Math.max(0, now - tool.startedAt) }
            : tool)
          run.revision += 1
          recovered = true
        }
        this.runs.set(run.id, run)
      }
    }
    if (recovered) {
      this.dirty = true
      await this.enqueueWrite()
    }
    this.loaded = true
  }

  private assertWritable(): void {
    if (this.closing) throw new Error('运行记录存储正在关闭')
    if (!this.loaded) throw new Error('运行记录存储尚未加载')
  }

  /** Stop producers first. All calls share the same actual drain and final flush. */
  shutdown(): Promise<void> {
    if (this.shutdownPromise) return this.shutdownPromise
    this.closing = true
    if (this.writeTimer) {
      clearTimeout(this.writeTimer)
      this.writeTimer = null
    }
    this.shutdownPromise = (async () => {
      let loadError: unknown
      let loadFailed = false
      try {
        if (this.loadPromise) await this.loadPromise
      } catch (error) {
        loadFailed = true
        loadError = error
      }
      await this.writeQueue
      if (loadFailed) throw loadError
      if (this.loaded && this.dirty) await this.enqueueWrite()
    })()
    return this.shutdownPromise
  }

  onChanged(listener: (run: RunOperation) => void): () => void {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  /** Native metrics are sampled at delivery, not at each token delta. */
  onInvalidated(listener: () => void): () => void {
    this.invalidations.add(listener)
    return () => this.invalidations.delete(listener)
  }

  create(run: RunOperation): RunOperation {
    this.assertWritable()
    const normalized = normalizeRun(run)
    if (!normalized) throw new Error('无效的运行记录')
    const stored = cloneRun(normalized)
    this.runs.set(stored.id, stored)
    this.changed(stored)
    return cloneRun(stored)
  }

  get(id: string): RunOperation | null {
    const run = this.runs.get(id)
    return run ? cloneRun(run) : null
  }

  bindSession(id: string, path: string, sessionId?: string): void {
    const run = this.runs.get(id)
    if (!run || (run.sessionPath === path && (!sessionId || run.sessionId === sessionId))) return
    this.update(id, current => {
      current.sessionPath = path
      if (sessionId) current.sessionId = sessionId
    })
  }

  async renameProject(paths: import('./project-paths').ProjectPaths): Promise<void> {
    await this.load()
    for (const run of this.runs.values()) {
      if (!paths.directories.has(run.cwd)) continue
      run.cwd = paths.cwd(run.cwd)
      if (run.sessionPath) run.sessionPath = paths.session(run.sessionPath)
      this.dirty = true
    }
    for (const [key, at] of [...this.usageReceipts]) {
      let pair: unknown
      try { pair = JSON.parse(key) } catch { continue }
      if (!Array.isArray(pair) || !paths.sessions.has(pair[0])) continue
      this.usageReceipts.delete(key)
      this.usageReceipts.set(JSON.stringify([paths.session(pair[0]), pair[1]]), at)
      this.dirty = true
    }
    await this.flush()
  }

  queuedRuns(cwd: string, sessionPath?: string): RunOperation[] {
    const target = resolve(cwd)
    const path = sessionPath && resolve(sessionPath)
    const queued: RunOperation[] = []
    for (const run of this.runs.values()) {
      if (run.state === 'queued' && run.cwd === target && run.sessionPath === path) queued.push(cloneRun(run))
    }
    return queued.sort((a, b) => a.createdAt - b.createdAt)
  }

  list(query: RunTelemetryQuery = {}): RunOperation[] {
    const sessionPath = query.sessionPath ? resolve(query.sessionPath) : undefined
    const cwd = query.cwd ? resolve(query.cwd) : undefined
    const limit = query.limit === undefined ? undefined : Math.max(1, query.limit)
    return [...this.runs.values()]
      .filter((run) => !sessionPath || run.sessionPath === sessionPath)
      .filter((run) => !cwd || run.cwd === cwd)
      .filter((run) => !query.metricsOnly || isRunMetricsCandidate(run))
      .sort(query.metricsOnly ? compareMetricsRuns : (left, right) => right.createdAt - left.createdAt)
      .slice(0, limit)
      .map(cloneRun)
  }

  /** Narrow display sample. Never clone prompts, images, or tool payloads for the meter. */
  metrics(cwd: string, path: string, sessionId: string, backendId?: string) {
    const runs = [...this.runs.values()].filter(run => run.cwd === cwd && run.sessionPath === path
      && run.sessionId === sessionId && isRunMetricsCandidate(run)).sort(compareMetricsRuns)
    const current = runs[0]
    if (!current) return undefined
    const usage = (r: RunOperation) => r.liveUsage && ACTIVE_STATES.has(r.state)
      ? addTokenUsage(r.usage, r.liveUsage) : r.usage
    const context = backendId && runs.find(r => r.usageBackendId === backendId
      && (r.contextUsagePending || r.contextTokens !== undefined))
    return {
      state: current.state, count: runs.length, current: usage(current),
      total: runs.reduce((sum, run) => addTokenUsage(sum, usage(run)), EMPTY_TOKEN_USAGE),
      ...runTimes(runs, backendId),
      tools: current.tools.length, compactions: current.compactions.length,
      ...(context && { pending: context.contextUsagePending, used: context.contextTokens, capacity: context.contextWindow })
    }
  }

  /** Pending checks examine the entire ledger. */
  hasUnsettledSessionRuns(sessionPath: string): boolean {
    const target = resolve(sessionPath)
    return [...this.runs.values()].some((run) => run.sessionPath === target
      && (run.state === 'queued' || ACTIVE_STATES.has(run.state)))
  }

  /** Destructive worktree gates use the complete ledger, not a display limit. */
  hasUnsettledCwdRuns(cwd: string): boolean {
    const target = resolve(cwd)
    return [...this.runs.values()].some((run) => run.cwd === target
      && (run.state === 'queued' || ACTIVE_STATES.has(run.state)))
  }

  update(id: string, mutate: (run: RunOperation) => void, result: 'discard'): void
  update(id: string, mutate: (run: RunOperation) => void): RunOperation | null
  update(id: string, mutate: (run: RunOperation) => void, result?: 'discard'): RunOperation | null | void {
    this.assertWritable()
    const current = this.runs.get(id)
    if (!current) return null
    const run = cloneRun(current)
    mutate(run)
    this.assertWritable()
    run.revision += 1
    const stored = cloneRun(run)
    this.runs.set(id, stored)
    this.changed(stored)
    if (result !== 'discard') return cloneRun(stored)
  }

  /** Account SDK standalone usage, never streaming/context occupancy. The SDK JSONL
   * remains authoritative when there is no retained dispatched run (external or
   * trimmed history); we neither invent a run nor attach that cost to a future one.
   */
  recordUsageEntry(source: { cwd: string; sessionPath?: string; backendId?: string }, event: unknown): RunOperation | null {
    this.assertWritable()
    if (!source.sessionPath || !source.backendId || !event || typeof event !== 'object') return null
    const envelope = event as { type?: string; entry?: unknown }
    if (envelope.type !== 'entry_appended' || !envelope.entry || typeof envelope.entry !== 'object') return null
    const entry = envelope.entry as { type?: string; id?: string; kind?: string; timestamp?: string; provider?: string; model?: string; usage?: unknown }
    if (entry.type !== 'usage' || typeof entry.id !== 'string' || !entry.id || typeof entry.timestamp !== 'string'
      || typeof entry.kind !== 'string' || !entry.kind || typeof entry.provider !== 'string' || !entry.provider
      || typeof entry.model !== 'string' || !entry.model) return null
    const at = Date.parse(entry.timestamp)
    const usage = normalizeTokenUsage(entry.usage)
    if (!Number.isFinite(at) || at <= this.usageReplayFloor || !usage) return null
    const sessionPath = resolve(source.sessionPath)
    const key = JSON.stringify([sessionPath, entry.id])
    if (this.usageReceipts.has(key)) return null
    // Timestamp is the entry's persistence time, not delivery time. In particular
    // an old entry must not be charged to a newer dispatched/queued prompt.
    const cwd = resolve(source.cwd)
    let target: RunOperation | undefined
    let latest = -Infinity
    for (const run of this.runs.values()) {
      // cache_warm can report a dated response model rather than the configured ID.
      if (run.cwd !== cwd || run.sessionPath !== sessionPath || run.usageBackendId !== source.backendId
        || run.provider !== entry.provider || (entry.kind !== 'cache_warm' && run.modelId !== entry.model)
        || run.state === 'queued') continue
      const start = run.dispatchedAt ?? run.agentStartedAt
      if (start !== undefined && start <= at && start > latest) {
        target = run
        latest = start
      }
    }
    // Remember unmatched entries too, so a future dispatch cannot adopt them.
    this.usageReceipts.set(key, at)
    if (target) return this.update(target.id, run => { run.usage = addTokenUsage(run.usage, usage) })
    this.scheduleWrite()
    return null
  }

  async markInterrupted(id: string, message?: string): Promise<RunOperation | null> {
    const now = Date.now()
    const run = this.update(id, (current) => {
      if (!ACTIVE_STATES.has(current.state)) return
      current.state = 'interrupted'
      current.interruptedAt = now
      current.liveUsage = undefined
      current.error = message ?? '运行在完成前中断。'
      current.tools = current.tools.map((tool) => tool.state === 'running'
        ? { ...tool, state: 'interrupted', endedAt: now, durationMs: Math.max(0, now - tool.startedAt) }
        : tool)
    })
    await this.flush()
    return run
  }

  private changed(run: RunOperation): void {
    this.scheduleWrite()
    for (const invalidate of this.invalidations) invalidate()
    if (this.listeners.size) {
      const snapshot = cloneRun(run)
      for (const listener of this.listeners) listener(snapshot)
    }
  }

  private scheduleWrite(): void {
    this.dirty = true
    if (this.closing || this.writeTimer) return
    this.writeTimer = setTimeout(() => {
      this.writeTimer = null
      void this.flush().catch((error) => console.error('[oneiron] failed to persist run ledger:', error))
    }, WRITE_DEBOUNCE_MS)
  }

  flush(): Promise<void> {
    // A status-only bridge may stop before initialization ever touched this store.
    if (!this.loaded && !this.loadPromise && !this.dirty && !this.closing) return Promise.resolve()
    if (!this.loaded && this.loadPromise && !this.closing) return this.loadPromise.then(() => this.flush())
    try {
      this.assertWritable()
    } catch (error) {
      return Promise.reject(error)
    }
    if (this.writeTimer) {
      clearTimeout(this.writeTimer)
      this.writeTimer = null
    }
    return this.enqueueWrite()
  }

  private enqueueWrite(): Promise<void> {
    if (!this.dirty) return this.writeQueue
    const target = this.filePath
    const temp = `${target}.${randomUUID()}.tmp`
    const payload: RunStoreFile = {
      version: 1,
      usageReceipts: [...this.usageReceipts].map(([key, at]) => ({ key, at })),
      usageReplayFloor: this.usageReplayFloor,
      runs: [...this.runs.values()].sort((left, right) => left.createdAt - right.createdAt)
    }
    let serialized: string
    try {
      serialized = `${JSON.stringify(payload, null, 2)}\n`
    } catch (error) {
      return Promise.reject(error)
    }
    this.dirty = false
    const write = this.writeQueue.then(async () => {
      await mkdir(dirname(target), { recursive: true })
      await writeFile(temp, serialized, 'utf8')
      await rename(temp, target)
    }).catch((error: unknown) => {
      this.dirty = true
      throw error
    })
    this.writeQueue = write.catch(() => {})
    return write
  }
}
