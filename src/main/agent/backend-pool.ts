import type { BackendRecord } from './types'
import { MAX_RETAINED_BACKENDS } from './constants'

/**
 * Owns the global retained-backend pool. AgentBridge supplies lifecycle
 * callbacks so eviction remains responsible for cancelling runs and clearing
 * UI requests, while pool ordering/concurrency stays independent of IPC.
 */
export class BackendPool {
  private readonly records = new Map<string, BackendRecord>()
  private readonly order: string[] = []
  private readonly starts = new Map<string, Promise<BackendRecord>>()
  private readonly startCwds = new Map<string, string>()

  hasPendingStartForCwd(cwd: string): boolean {
    return [...this.startCwds.values()].includes(cwd)
  }

  get size(): number {
    return this.records.size
  }

  get pendingStartCount(): number {
    return this.starts.size
  }

  get(key: string): BackendRecord | undefined {
    return this.records.get(key)
  }

  values(): IterableIterator<BackendRecord> {
    return this.records.values()
  }

  keys(): IterableIterator<string> {
    return this.records.keys()
  }

  getStart(key: string): Promise<BackendRecord> | undefined {
    return this.starts.get(key)
  }

  add(backend: BackendRecord): void {
    if (!this.records.has(backend.key)) this.order.push(backend.key)
    this.records.set(backend.key, backend)
  }

  delete(key: string): boolean {
    const deleted = this.records.delete(key)
    const index = this.order.indexOf(key)
    if (index >= 0) this.order.splice(index, 1)
    return deleted
  }

  clear(): void {
    this.records.clear()
    this.order.length = 0
    this.starts.clear()
    this.startCwds.clear()
  }

  pendingStarts(): Promise<BackendRecord>[] {
    return [...this.starts.values()]
  }

  /** Stop the oldest idle backend until there is room for one more. */
  async evictOldest(
    excludeKey: string | undefined,
    stopBackend: (key: string) => Promise<void>
  ): Promise<void> {
    while (this.records.size >= MAX_RETAINED_BACKENDS) {
      const victim = this.order.find((key) => {
        if (key === excludeKey) return false
        const backend = this.records.get(key)
        return Boolean(
          backend
          && !backend.busy
          && !backend.historyMutation
          && !backend.sessionExportPending
          && !backend.capability?.applyPromise
          && (!backend.capability || backend.capability.state === 'applied')
          && !backend.promptDispatch
          && !backend.steeringDispatchPromises?.size
          && !backend.controlDispatchPromises?.size
          && !backend.checkpointCreatePromise
          && !backend.checkpointRefreshPromise
          && !backend.subagentsModePending
          && !backend.historyStopFailed
          && backend.phase !== 'starting'
          && backend.pendingRunIds.length === 0
          && !backend.localQueueDispatching
          && !backend.runCompletionPromise
        )
      })
      if (!victim) return
      console.log('[pion] evicting oldest session backend:', victim)
      await stopBackend(victim)
    }
  }

  /** Deduplicate the same backend; independent targets may start concurrently. */
  startWithLimit(
    key: string,
    createBackend: () => Promise<BackendRecord>,
    isStopping: () => boolean,
    _stopBackend: (key: string) => Promise<void>,
    cwd?: string
  ): Promise<BackendRecord> {
    const existing = this.starts.get(key)
    if (existing) return existing

    const start = Promise.resolve().then(async () => {
      if (isStopping()) throw new Error('agent 正在停止')
      return createBackend()
    })
    this.starts.set(key, start)
    if (cwd) this.startCwds.set(key, cwd)
    const clear = (): void => {
      if (this.starts.get(key) === start) {
        this.starts.delete(key)
        this.startCwds.delete(key)
      }
    }
    void start.then(clear, clear)
    return start
  }
}
