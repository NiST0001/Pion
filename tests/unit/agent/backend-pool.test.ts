import { describe, expect, it } from 'vitest'
import { BackendPool } from '../../../src/main/agent/backend-pool'
import type { BackendRecord } from '../../../src/main/agent/types'

function backend(key: string, overrides: Partial<BackendRecord> = {}): BackendRecord {
  return {
    key,
    cwd: `/tmp/${key}`,
    client: {} as BackendRecord['client'],
    phase: 'running',
    busy: false,
    compacting: false,
    pendingRunIds: [],
    startPromise: Promise.resolve(),
    ...overrides
  }
}

describe('BackendPool', () => {
  it('starts a new backend when every retained backend still owns work', async () => {
    const pool = new BackendPool()
    for (let index = 0; index < 10; index++) pool.add(backend(`busy-${index}`, { busy: true }))
    const created = backend('new')
    const stop = async () => { throw new Error('A busy backend was selected for eviction') }
    await expect(pool.startWithLimit('new', async () => {
      pool.add(created)
      return created
    }, () => false, stop)).resolves.toBe(created)
    expect(pool.size).toBe(11)
    expect(pool.pendingStartCount).toBe(0)
  })

  it('starts independent keys concurrently while deduplicating the same pending key', async () => {
    const pool = new BackendPool()
    let release!: (value: BackendRecord) => void
    let markEntered!: () => void
    const entered = new Promise<void>(resolve => { markEntered = resolve })
    const pending = new Promise<BackendRecord>(resolve => { release = resolve })
    const first = pool.startWithLimit('first', () => { markEntered(); return pending }, () => false, async () => {})
    const duplicate = pool.startWithLimit('first', async () => { throw new Error('Duplicate factory invoked') }, () => false, async () => {})
    expect(duplicate).toBe(first)
    await entered
    const second = backend('second')
    await expect(pool.startWithLimit('second', async () => second, () => false, async () => {})).resolves.toBe(second)
    expect(pool.getStart('first')).toBe(first)
    expect(pool.pendingStartCount).toBe(1)
    const created = backend('first')
    release(created)
    await expect(first).resolves.toBe(created)
    expect(pool.pendingStartCount).toBe(0)
  })

  it('does not evict a backend while completion listeners are still running', async () => {
    const pool = new BackendPool()
    const completion = new Promise<void>(() => undefined)
    for (let index = 0; index < 10; index += 1) {
      pool.add(backend(`backend-${index}`, index === 0
        ? { runCompletionPromise: completion }
        : undefined))
    }

    const evicted: string[] = []
    await pool.startWithLimit(
      'backend-new',
      async () => backend('backend-new'),
      () => false,
      async (key) => {
        evicted.push(key)
        pool.delete(key)
      }
    )

    expect(evicted).toEqual([])
    expect(pool.get('backend-0')).toBeDefined()
    await pool.evictOldest('backend-new', async key => { evicted.push(key); pool.delete(key) })
    expect(evicted).toEqual(['backend-1'])
  })
})
