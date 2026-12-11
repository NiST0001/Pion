import { resolve } from 'node:path'
import type { SessionMeta } from '../../shared/types'

interface Entry {
  revision: number
  dirtyRevision: number
  expires: number
  value?: SessionMeta[]
  pending?: Promise<SessionMeta[]>
}

/** Cache only the sidebar projection, never SDK allMessagesText or mutable managers. */
export class SessionListCache {
  private readonly entries = new Map<string, Entry>()

  constructor(
    private readonly load: (cwd: string) => Promise<SessionMeta[]>,
    private readonly now: () => number = Date.now,
    private readonly ttl = 1500,
    private readonly maxEntries = 64
  ) {}

  invalidate(cwd: string, options?: { soft?: true }): void {
    const entry = this.entries.get(resolve(cwd))
    if (entry) {
      if (options?.soft) entry.dirtyRevision += 1
      else entry.revision += 1
      entry.expires = 0
    }
  }

  async list(cwd: string): Promise<SessionMeta[]> {
    const key = resolve(cwd)
    let entry = this.entries.get(key)
    if (!entry) {
      // Capacity evicts idle hints only; actual scans retain their owner.
      for (const [oldKey, oldEntry] of this.entries) {
        if (this.entries.size < this.maxEntries) break
        if (!oldEntry.pending) this.entries.delete(oldKey)
      }
      entry = { revision: 0, dirtyRevision: 0, expires: 0 }
      this.entries.set(key, entry)
    }
    this.entries.delete(key)
    this.entries.set(key, entry)
    if (entry.value && entry.expires > this.now()) return entry.value.map((item) => ({ ...item }))
    if (!entry.pending) {
      const captured = entry
      captured.pending = (async () => {
        const revision = captured.revision
        const dirtyRevision = captured.dirtyRevision
        const value = await this.load(key)
        // Explicit rename/delete invalidation retires this result. A later
        // caller can read again; discovery never automatically repeats the IO.
        if (revision !== captured.revision) throw new Error('Session list changed during discovery; read again')
        captured.value = value.map((item) => ({ ...item }))
        captured.expires = dirtyRevision === captured.dirtyRevision ? this.now() + this.ttl : 0
        return captured.value
      })().finally(() => {
        captured.pending = undefined
      })
    }
    // Failures reject rather than disguising a stale/unknown list as empty.
    return (await entry.pending!).map((item) => ({ ...item }))
  }

  async drain(): Promise<void> {
    for (;;) {
      const pending = [...this.entries.values()].flatMap(entry => entry.pending ? [entry.pending] : [])
      if (!pending.length) return
      await Promise.allSettled(pending)
    }
  }
}
