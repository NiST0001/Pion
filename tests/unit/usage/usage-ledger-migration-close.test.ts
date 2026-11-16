import { beforeEach, describe, expect, it, vi } from 'vitest'
import { UsageLedgerError, UsageLedgerStore } from '../../../src/main/usage-ledger-store'

const io = vi.hoisted(() => ({ open: vi.fn(), lstat: vi.fn(), mkdir: vi.fn(), unlink: vi.fn(), rename: vi.fn() }))
vi.mock('node:fs/promises', () => io)

const dir = { isDirectory: () => true, isSymbolicLink: () => false, dev: 1n, ino: 2n }
const stat = { isFile: () => true, dev: 1n, ino: 3n }
const missing = Object.assign(new Error('missing'), { code: 'ENOENT' })
const clean = async () => ({ value: 'ok', dirty: false })

beforeEach(() => {
  vi.resetAllMocks()
  io.mkdir.mockResolvedValue(undefined)
  io.lstat.mockImplementation(async (path: string) => path.endsWith('.lock') ? stat : dir)
  io.unlink.mockResolvedValue(undefined)
})

function setup(close: () => Promise<void>) {
  const handle = { stat: vi.fn().mockResolvedValue(stat), close: vi.fn(close) }
  io.open.mockImplementation(async (path: string) => {
    if (path.endsWith('.lock')) return handle
    throw missing
  })
  return handle
}

describe('usage ledger explicit unknown close', () => {
  it('retains the actual lock close and propagates the exact cause to the profile caller', async () => {
    const cause = Object.assign(new Error('unknown'), { closeUnknown: true })
    const handle = setup(async () => { throw cause })
    const store = new UsageLedgerStore('/profile/ledger')
    const error = await store.transaction(clean).catch(error => error)
    expect(error).toBeInstanceOf(UsageLedgerError)
    expect(error.closeUnknown).toBe(true)
    expect(error.cause).toBe(cause)
    await expect(store.transaction(clean)).rejects.toMatchObject({ closeUnknown: true, cause })
    expect(handle.close).toHaveBeenCalledTimes(1)
    expect(io.open).toHaveBeenCalledTimes(1)
    expect(io.unlink).not.toHaveBeenCalled()
  })

  it('preserves an already normalized tagged error', async () => {
    const cause = Object.assign(new Error('unknown'), { closeUnknown: true })
    const tagged = new UsageLedgerError('collection-failed', cause)
    setup(async () => {})
    const store = new UsageLedgerStore('/profile/ledger')
    await expect(store.transaction(clean, async () => { throw tagged })).rejects.toBe(tagged)
    expect(io.unlink).not.toHaveBeenCalled()
  })

  it('retains a lock when the migration verification reports unknown', async () => {
    const cause = Object.assign(new Error('source unknown'), { closeUnknown: true })
    const handle = setup(async () => {})
    const store = new UsageLedgerStore('/profile/ledger')
    await expect(store.transaction(clean, async () => { throw cause })).rejects.toMatchObject({ closeUnknown: true, cause })
    await expect(store.transaction(clean)).rejects.toMatchObject({ closeUnknown: true, cause })
    expect(handle.close).toHaveBeenCalledTimes(1)
    expect(io.unlink).not.toHaveBeenCalled()
  })

  it.each([false, 1, 'true'])('treats closeUnknown=%s as an ordinary closed error', async tag => {
    const cause = Object.assign(new Error('closed'), { closeUnknown: tag })
    const handle = setup(async () => { throw cause })
    const store = new UsageLedgerStore('/profile/ledger')
    const error = await store.transaction(clean).catch(error => error)
    expect(error.cause).toBe(cause)
    expect(Object.hasOwn(error, 'closeUnknown')).toBe(false)
    expect(io.unlink).toHaveBeenCalledTimes(1)
    expect(handle.close).toHaveBeenCalledTimes(1)
  })

  it.each(['temporary', 'directory'])('retains an unknown %s close with the lock', async kind => {
    const cause = Object.assign(new Error('unknown close'), { closeUnknown: true })
    const lock = { stat: vi.fn().mockResolvedValue(stat), close: vi.fn().mockResolvedValue(undefined) }
    const file = { writeFile: vi.fn().mockResolvedValue(undefined), sync: vi.fn().mockResolvedValue(undefined),
      close: vi.fn().mockRejectedValue(cause) }
    io.open.mockImplementation(async (path: string) => {
      if (path.endsWith('.lock')) return lock
      if (kind === 'temporary' && path.includes('.tmp-')) return file
      if (kind === 'directory' && path === '/profile') return file
      throw missing
    })
    const store = new UsageLedgerStore('/profile/ledger')
    await expect(store.transaction(async () => ({ value: 'ok', dirty: kind === 'temporary' }), undefined, true))
      .rejects.toMatchObject({ closeUnknown: true, cause })
    await expect(store.transaction(clean)).rejects.toMatchObject({ closeUnknown: true, cause })
    expect(file.close).toHaveBeenCalledTimes(1)
    expect(lock.close).toHaveBeenCalledTimes(1)
    expect(io.unlink).not.toHaveBeenCalled()
  })

  it('retries a settled release failure on the next explicit transaction', async () => {
    const handle = setup(async () => {})
    io.unlink.mockRejectedValueOnce(new Error('ordinary release failure')).mockResolvedValue(undefined)
    const store = new UsageLedgerStore('/profile/ledger')
    await expect(store.transaction(clean)).rejects.toBeInstanceOf(UsageLedgerError)
    await expect(store.transaction(clean)).resolves.toMatchObject({ value: 'ok' })
    expect(io.unlink).toHaveBeenCalledTimes(3)
    expect(handle.close).toHaveBeenCalledTimes(2)
  })
})
