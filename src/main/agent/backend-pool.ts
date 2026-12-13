import type { BackendRecord } from './types'

/** Retain each backend until its owner retires it, independently of other starts. */
export class BackendPool {
  private readonly records = new Map<string, BackendRecord>()
  private readonly starts = new Map<string, Promise<BackendRecord>>()
  private readonly startCwds = new Map<string, string>()

  hasPendingStartForCwd(cwd: string): boolean {
    return [...this.startCwds.values()].includes(cwd)
  }

  get size(): number {
    return this.records.size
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
    this.records.set(backend.key, backend)
  }

  delete(key: string): boolean {
    return this.records.delete(key)
  }

  clear(): void {
    this.records.clear()
    this.starts.clear()
    this.startCwds.clear()
  }

  pendingStarts(): Promise<BackendRecord>[] {
    return [...this.starts.values()]
  }

  /** Deduplicate the same backend; independent targets may start concurrently. */
  start(
    key: string,
    createBackend: () => Promise<BackendRecord>,
    cwd?: string
  ): Promise<BackendRecord> {
    const existing = this.starts.get(key)
    if (existing) return existing

    const start = Promise.resolve().then(createBackend)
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
