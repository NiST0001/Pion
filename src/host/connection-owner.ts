/** Connection-local publication and real-operation admission. No RPC payload creates an owner. */
export class ConnectionOwner {
  private active = true
  private readonly pending = new Set<Promise<unknown>>()
  private draining?: Promise<void>

  get isCurrent(): boolean { return this.active }
  get pendingCount(): number { return this.pending.size }
  assertCurrent(): void { if (!this.active) throw new Error('Desktop connection retired') }
  retire(): void { this.active = false }

  run<T>(operation: () => T | PromiseLike<T>): Promise<T> {
    if (!this.active) return Promise.reject(new Error('Desktop connection retired'))
    // Register before invoking arbitrary service code, including synchronous re-entry.
    let accept!: (value: T | PromiseLike<T>) => void
    let reject!: (error: unknown) => void
    const actual = new Promise<T>((ok, fail) => { accept = ok; reject = fail })
    this.pending.add(actual)
    void actual.then(() => this.pending.delete(actual), () => this.pending.delete(actual))
    try { accept(operation()) } catch (error) { reject(error) }
    return actual.then(value => { this.assertCurrent(); return value })
  }

  /** Retirement fences publication; only actual settlement drains admitted operations. */
  drain(): Promise<void> {
    this.retire()
    return this.draining ??= Promise.resolve().then(async () => {
      while (this.pending.size) await Promise.allSettled([...this.pending])
    })
  }
}
