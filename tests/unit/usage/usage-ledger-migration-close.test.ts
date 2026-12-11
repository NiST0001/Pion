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
  it('propagates a returned close failure and permits the next explicit transaction', async () => {
    const cause = Object.assign(new Error('unknown'), { closeUnknown: true })
    const handle = setup(async () => { throw cause })
    const store = new UsageLedgerStore('/profile/ledger')
    const error = await store.transaction(clean).catch(error => error)
    expect(error).toBeInstanceOf(UsageLedgerError)
    expect(error.closeUnknown).toBeUndefined()
    expect(error.cause).toBe(cause)
    handle.close.mockResolvedValueOnce(undefined)
    await expect(store.transaction(clean)).resolves.toMatchObject({ value: 'ok' })
    expect(handle.close).toHaveBeenCalledTimes(2)
    expect(io.open).toHaveBeenCalledTimes(3)
    expect(io.unlink).toHaveBeenCalledTimes(2)
  })

  it('waits for the original lock close Promise before releasing its lock', async () => {
    let finish!: () => void
    const closing = new Promise<void>(resolve => { finish = resolve })
    const handle = setup(() => closing)
    const store = new UsageLedgerStore('/profile/ledger')
    let settled = false
    const transaction = store.transaction(clean).then(result => { settled = true; return result })
    while (!handle.close.mock.calls.length) await Promise.resolve()
    expect(settled).toBe(false)
    expect(io.unlink).not.toHaveBeenCalled()
    finish()
    await expect(transaction).resolves.toMatchObject({ value: 'ok' })
    expect(io.unlink).toHaveBeenCalledOnce()
  })

  it('preserves an already normalized tagged error', async () => {
    const cause = Object.assign(new Error('unknown'), { closeUnknown: true })
    const tagged = new UsageLedgerError('collection-failed', cause)
    setup(async () => {})
    const store = new UsageLedgerStore('/profile/ledger')
    await expect(store.transaction(clean, async () => { throw tagged })).rejects.toBe(tagged)
    expect(io.unlink).toHaveBeenCalledOnce()
  })

  it('ends a returned migration verification failure without latching the store', async () => {
    const cause = Object.assign(new Error('source unknown'), { closeUnknown: true })
    const handle = setup(async () => {})
    const store = new UsageLedgerStore('/profile/ledger')
    await expect(store.transaction(clean, async () => { throw cause })).rejects.toMatchObject({ cause })
    await expect(store.transaction(clean)).resolves.toMatchObject({ value: 'ok' })
    expect(handle.close).toHaveBeenCalledTimes(2)
    expect(io.unlink).toHaveBeenCalledTimes(2)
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

  it.each(['temporary', 'directory'])('ends returned %s close failure and retains post-publication facts', async kind => {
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
    const warning = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    const transaction = store.transaction(async () => ({ value: 'ok', dirty: kind === 'temporary' }), undefined, true)
    if (kind === 'temporary') await expect(transaction).rejects.toMatchObject({ cause })
    else {
      await expect(transaction).resolves.toMatchObject({ value: 'ok' })
      expect(warning).toHaveBeenCalledOnce()
    }
    await expect(store.transaction(clean)).resolves.toMatchObject({ value: 'ok' })
    expect(file.close).toHaveBeenCalledTimes(1)
    expect(lock.close).toHaveBeenCalledTimes(2)
    expect(io.unlink).toHaveBeenCalledTimes(2)
    warning.mockRestore()
  })

  it('retries a settled release failure on the next explicit transaction', async () => {
    const handle = setup(async () => {})
    io.unlink.mockRejectedValueOnce(new Error('ordinary release failure')).mockResolvedValue(undefined)
    const store = new UsageLedgerStore('/profile/ledger')
    const warning = vi.spyOn(console, 'warn').mockImplementation(() => undefined)
    await expect(store.transaction(clean)).resolves.toMatchObject({ value: 'ok' })
    expect(warning).toHaveBeenCalledOnce()
    await expect(store.transaction(clean)).resolves.toMatchObject({ value: 'ok' })
    warning.mockRestore()
    expect(io.unlink).toHaveBeenCalledTimes(3)
    expect(handle.close).toHaveBeenCalledTimes(2)
  })
})
