import { resolve } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { SessionListCache } from '../../../src/main/agent/session-list-cache'
import type { SessionMeta } from '../../../src/shared/types'

const fixturePath = (...parts: string[]) => resolve('/tmp', ...parts)
const row = (id: string): SessionMeta => ({ path: fixturePath(`${encodeURIComponent(id)}.jsonl`), id, timestamp: '', mtime: 0, preview: id, messageCount: 1 })
function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: Error) => void
  const promise = new Promise<T>((accept, decline) => { resolve = accept; reject = decline })
  return { promise, resolve, reject }
}

describe('session sidebar discovery cache', () => {
  it('preserves same-load known, zero and unknown totals without a second read', async () => {
    const rows = [{ ...row('known'), totalTokens: 12 }, { ...row('zero'), totalTokens: 0 }, row('unknown')]
    const load = vi.fn(async () => rows)
    const cache = new SessionListCache(load)
    expect(await cache.list('/tmp/project')).toEqual(rows)
    await cache.drain()
    expect(await cache.list('/tmp/project')).toEqual(rows)
    expect(load).toHaveBeenCalledExactlyOnceWith(resolve('/tmp/project'))
    expect(rows[2]).not.toHaveProperty('totalTokens')
  })

  it('deduplicates in-flight scans and copies slim rows for every caller', async () => {
    const pending = deferred<SessionMeta[]>()
    const load = vi.fn(() => pending.promise)
    const cache = new SessionListCache(load)
    const first = cache.list('/tmp/project')
    const second = cache.list('/tmp/project/.')
    expect(load).toHaveBeenCalledTimes(1)
    pending.resolve([row('own')])
    const [a, b] = await Promise.all([first, second])
    a[0].name = 'caller mutation'
    expect(b[0].name).toBeUndefined()
    expect((await cache.list('/tmp/project'))[0].name).toBeUndefined()
    expect(load).toHaveBeenCalledTimes(1)
  })

  it('does not resurrect deleted files when an old scan resolves after invalidation', async () => {
    const pending = deferred<SessionMeta[]>()
    const load = vi.fn().mockImplementationOnce(() => pending.promise).mockResolvedValue([])
    const cache = new SessionListCache(load)
    const first = cache.list('/tmp/project')
    cache.invalidate('/tmp/project')
    const second = cache.list('/tmp/project')
    pending.resolve([row('deleted')])
    await expect(first).rejects.toThrow('changed during discovery')
    await expect(second).rejects.toThrow('changed during discovery')
    expect(load).toHaveBeenCalledTimes(1)
    expect(await cache.list('/tmp/project')).toEqual([])
    expect(load).toHaveBeenCalledTimes(2)
  })

  it('returns one scan under continuous soft invalidation and leaves TTL expired', async () => {
    const pending = deferred<SessionMeta[]>()
    const load = vi.fn().mockImplementationOnce(() => pending.promise).mockResolvedValue([row('fresh')])
    const cache = new SessionListCache(load)
    const first = cache.list('/tmp/project')
    for (let i = 0; i < 20; i++) cache.invalidate('/tmp/project', { soft: true })
    pending.resolve([row('usable')])
    expect(await first).toEqual([row('usable')])
    expect(load).toHaveBeenCalledTimes(1)
    expect(await cache.list('/tmp/project')).toEqual([row('fresh')])
    expect(load).toHaveBeenCalledTimes(2)
  })

  it('leaves a pre-persistence empty scan expired for the next explicit read', async () => {
    const pending = deferred<SessionMeta[]>()
    const load = vi.fn().mockImplementationOnce(() => pending.promise).mockResolvedValue([row('persisted')])
    const cache = new SessionListCache(load)
    const first = cache.list('/tmp/project')
    cache.invalidate('/tmp/project', { soft: true })
    const publication = cache.list('/tmp/project')
    pending.resolve([])
    expect(await first).toEqual([])
    expect(await publication).toEqual([])
    expect(load).toHaveBeenCalledTimes(1)
    expect(await cache.list('/tmp/project')).toEqual([row('persisted')])
    expect(load).toHaveBeenCalledTimes(2)
  })

  it('soft-invalidates an existing result without reusing its TTL', async () => {
    const load = vi.fn().mockResolvedValueOnce([row('old')]).mockResolvedValueOnce([row('new')])
    const cache = new SessionListCache(load)
    await cache.list('/tmp/project')
    cache.invalidate('/tmp/project', { soft: true })
    expect(await cache.list('/tmp/project')).toEqual([row('new')])
    expect(load).toHaveBeenCalledTimes(2)
  })

  it('retires a hard-invalidated scan without repeating IO or publishing old rows', async () => {
    let cache!: SessionListCache
    const load = vi.fn(async () => {
      cache.invalidate('/tmp/project')
      return [row('deleted')]
    })
    cache = new SessionListCache(load)
    await expect(cache.list('/tmp/project')).rejects.toThrow('changed during discovery')
    expect(load).toHaveBeenCalledTimes(1)
    load.mockImplementation(async () => [])
    expect(await cache.list('/tmp/project')).toEqual([])
  })

  it('admits a new cwd while all cache hints own actual pending scans', async () => {
    const pending = deferred<SessionMeta[]>()
    const load = vi.fn(() => pending.promise)
    const cache = new SessionListCache(load, Date.now, 1500, 2)
    const a = cache.list('/tmp/a')
    const b = cache.list('/tmp/b')
    const c = cache.list('/tmp/c')
    expect(load).toHaveBeenCalledTimes(3)
    pending.resolve([])
    await Promise.all([a, b, c])
    expect(await cache.list('/tmp/c')).toEqual([])
  })

  it('evicts idle entries while retaining a pending cwd and waits for its actual scan', async () => {
    const pending = deferred<SessionMeta[]>()
    const load = vi.fn((cwd: string) => cwd === fixturePath('pending') ? pending.promise : Promise.resolve([]))
    const cache = new SessionListCache(load, Date.now, 1500, 2)
    const first = cache.list('/tmp/pending')
    await cache.list('/tmp/idle')
    await cache.list('/tmp/replacement')
    const same = cache.list('/tmp/pending')
    expect(load).toHaveBeenCalledTimes(3)
    let drained = false
    const draining = cache.drain().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    pending.resolve([row('done')])
    expect(await first).toEqual([row('done')])
    expect(await same).toEqual([row('done')])
    await draining
    expect(drained).toBe(true)
    await cache.list('/tmp/idle')
    expect(load).toHaveBeenCalledTimes(4)
  })

  it('expires and bounds settled cwd entries while keeping exact cwd isolated', async () => {
    let now = 0
    const load = vi.fn(async (cwd: string) => [row(cwd)])
    const cache = new SessionListCache(load, () => now, 10, 2)
    await cache.list('/tmp/a-b')
    await cache.list('/tmp/a/b')
    cache.invalidate('/tmp/a-b')
    await cache.list('/tmp/a/b')
    expect(load).toHaveBeenCalledTimes(2)
    await cache.list('/tmp/a-b')
    expect(load).toHaveBeenCalledTimes(3)
    now = 11
    await cache.list('/tmp/a/b')
    await cache.list('/tmp/third')
    await cache.list('/tmp/a-b')
    expect(load).toHaveBeenCalledTimes(6)
  })

  it('rejects failed discovery without claiming an empty or stale list was freshly loaded', async () => {
    const load = vi.fn().mockResolvedValueOnce([row('old')]).mockRejectedValueOnce(new Error('read failed')).mockResolvedValueOnce([])
    const cache = new SessionListCache(load)
    await cache.list('/tmp/project')
    cache.invalidate('/tmp/project')
    await expect(cache.list('/tmp/project')).rejects.toThrow('read failed')
    expect(await cache.list('/tmp/project')).toEqual([])
  })

  it('starts independent cwd discovery without waiting for unrelated scans', async () => {
    const pending = Array.from({ length: 6 }, () => deferred<SessionMeta[]>())
    let started = 0
    const load = vi.fn(() => pending[started++].promise)
    const cache = new SessionListCache(load)
    const lists = pending.map((_, index) => cache.list(`/tmp/project-${index}`))
    expect(started).toBe(6)
    pending[0].resolve([])
    await lists[0]
    expect(started).toBe(6)
    pending[1].resolve([])
    await lists[1]
    expect(started).toBe(6)
    for (const item of pending) item.resolve([])
    await Promise.all(lists)
  })
})
