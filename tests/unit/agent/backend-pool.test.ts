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
    await expect(pool.start('new', async () => {
      pool.add(created)
      return created
    })).resolves.toBe(created)
    expect(pool.size).toBe(11)
    expect(pool.pendingStarts()).toEqual([])
  })

  it('starts independent keys concurrently while deduplicating the same pending key', async () => {
    const pool = new BackendPool()
    let release!: (value: BackendRecord) => void
    let markEntered!: () => void
    const entered = new Promise<void>(resolve => { markEntered = resolve })
    const pending = new Promise<BackendRecord>(resolve => { release = resolve })
    const first = pool.start('first', () => { markEntered(); return pending })
    const duplicate = pool.start('first', async () => { throw new Error('Duplicate factory invoked') })
    expect(duplicate).toBe(first)
    await entered
    const second = backend('second')
    await expect(pool.start('second', async () => second)).resolves.toBe(second)
    expect(pool.getStart('first')).toBe(first)
    expect(pool.pendingStarts()).toEqual([first])
    const created = backend('first')
    release(created)
    await expect(first).resolves.toBe(created)
    expect(pool.pendingStarts()).toEqual([])
  })

  it('does not evict a backend while completion listeners are still running', async () => {
    const pool = new BackendPool()
    const completion = new Promise<void>(() => undefined)
    for (let index = 0; index < 10; index += 1) {
      pool.add(backend(`backend-${index}`, index === 0
        ? { runCompletionPromise: completion }
        : undefined))
    }

    await pool.start('backend-new', async () => backend('backend-new'))
    expect(pool.get('backend-0')?.runCompletionPromise).toBe(completion)
    expect(pool.size).toBe(10)
  })
})
