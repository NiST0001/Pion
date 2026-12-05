import { expect, it } from 'vitest'
import { ConnectionOwner } from '../../../../src/host/connection-owner'

it.each(['promise', 'thenable'] as const)('registers before re-entry and drains an actual %s while rejecting stale publication', async kind => {
  const owner = new ConnectionOwner()
  let finish!: (value: string) => void
  const result = owner.run(() => {
    expect(owner.pendingCount).toBe(1)
    const actual = new Promise<string>(resolve => { finish = resolve })
    return kind === 'thenable' ? { then: actual.then.bind(actual) } : actual
  })
  const rejected = result.catch(error => error)
  const drain = owner.drain()
  expect(owner.drain()).toBe(drain)
  let drained = false
  void drain.then(() => { drained = true })
  await Promise.resolve()
  expect(drained).toBe(false)
  await expect(owner.run(() => 'late')).rejects.toThrow('retired')
  expect(owner.pendingCount).toBe(1)
  finish('late result')
  expect(await rejected).toBeInstanceOf(Error)
  await drain
  expect(owner.pendingCount).toBe(0)
})

it('does not retire another connection and accounts for synchronous failures', async () => {
  const old = new ConnectionOwner(), current = new ConnectionOwner()
  old.retire()
  await expect(current.run(() => { throw new Error('fixture') })).rejects.toThrow('fixture')
  expect(await current.run(() => 'current')).toBe('current')
  expect(current.pendingCount).toBe(0)
  await current.drain()
})
