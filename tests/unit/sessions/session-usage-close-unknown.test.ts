import { beforeEach, describe, expect, it, vi } from 'vitest'
import { readSessionTokenSnapshot, SessionUsageReadError, type SessionTokenFileSystem } from '../../../src/main/agent/session-token-total'
import { UsageLedger } from '../../../src/main/usage-ledger'
import { UsageLedgerError } from '../../../src/main/usage-ledger-store'

const io = vi.hoisted(() => ({ open: vi.fn(), lstat: vi.fn(), stat: vi.fn(), mkdir: vi.fn(), unlink: vi.fn(), rename: vi.fn() }))
vi.mock('node:fs/promises', () => io)

const owner = { id: 'session-id', cwd: '/project' }
const bytes = Buffer.from(JSON.stringify({ type: 'session', version: 3, ...owner, timestamp: '2026-01-01T00:00:00Z' }) + '\n')
const stat = { isFile: () => true, isSymbolicLink: () => false, dev: 1n, ino: 3n,
  size: BigInt(bytes.length), mtimeNs: 1n, ctimeNs: 1n }
const directory = { isDirectory: () => true, isSymbolicLink: () => false, dev: 1n, ino: 2n }
const missing = Object.assign(new Error('missing'), { code: 'ENOENT' })

function source(close: () => Promise<void>, readFailure?: unknown) {
  let offset = 0
  return {
    stat: vi.fn().mockResolvedValue(stat), close: vi.fn(close),
    read: vi.fn(async (buffer: Buffer) => {
      if (readFailure) throw readFailure
      const n = bytes.copy(buffer, 0, offset)
      offset += n
      return { bytesRead: n }
    })
  }
}

beforeEach(() => vi.resetAllMocks())

describe('session source explicit close uncertainty', () => {
  it.each([undefined, 1, 'true'])('allows explicit retry after ordinary close rejection %s', async tag => {
    const failure = Object.assign(new Error('EIO'), { closeUnknown: tag })
    const first = source(async () => { throw failure })
    const second = source(async () => {})
    const filesystem: SessionTokenFileSystem = { open: vi.fn().mockResolvedValueOnce(first).mockResolvedValueOnce(second), lstat: vi.fn().mockResolvedValue(stat) }
    const error = await readSessionTokenSnapshot('/source', owner, { filesystem }).catch(error => error)
    expect(error).toBeInstanceOf(SessionUsageReadError)
    expect(error.cause).toBe(failure)
    expect(error.closeUnknown).toBeUndefined()
    await expect(readSessionTokenSnapshot('/source', owner, { filesystem })).resolves.toMatchObject({ total: 0 })
    expect(first.close).toHaveBeenCalledTimes(1)
  })

  it('retains the original unknown close and blocks the same filesystem and path', async () => {
    const failure = Object.assign(new Error('uncertain'), { closeUnknown: true })
    const handle = source(async () => { throw failure })
    const filesystem: SessionTokenFileSystem = { open: vi.fn().mockResolvedValue(handle), lstat: vi.fn().mockResolvedValue(stat) }
    const error = await readSessionTokenSnapshot('/source', owner, { filesystem }).catch(error => error)
    expect(error).toMatchObject({ closeUnknown: true, cause: failure })
    await expect(readSessionTokenSnapshot('/source', owner, { filesystem })).rejects.toMatchObject({ closeUnknown: true, cause: failure })
    expect(filesystem.open).toHaveBeenCalledTimes(1)
    expect(handle.close).toHaveBeenCalledTimes(1)
  })

  it('preserves a tagged read error across an ordinary close failure', async () => {
    const failure = Object.assign(new Error('read uncertain'), { closeUnknown: true })
    const handle = source(async () => { throw new Error('close EIO') }, failure)
    const filesystem: SessionTokenFileSystem = { open: vi.fn().mockResolvedValue(handle), lstat: vi.fn().mockResolvedValue(stat) }
    await expect(readSessionTokenSnapshot('/read', owner, { filesystem })).rejects.toMatchObject({ closeUnknown: true, cause: failure })
    await expect(readSessionTokenSnapshot('/read', owner, { filesystem })).rejects.toMatchObject({ closeUnknown: true, cause: failure })
    expect(handle.close).toHaveBeenCalledTimes(1)
  })

  it('still checks the actual SDK header owner', async () => {
    const handle = source(async () => {})
    const filesystem: SessionTokenFileSystem = { open: vi.fn().mockResolvedValue(handle), lstat: vi.fn().mockResolvedValue(stat) }
    await expect(readSessionTokenSnapshot('/owner', { ...owner, id: 'other' }, { filesystem })).rejects.toBeInstanceOf(SessionUsageReadError)
    expect(handle.close).toHaveBeenCalledTimes(1)
  })

  it('propagates a required capture source unknown through the actual store cause', async () => {
    const failure = Object.assign(new Error('source close'), { closeUnknown: true })
    const handle = source(async () => { throw failure })
    const lock = { stat: vi.fn().mockResolvedValue(stat), close: vi.fn().mockResolvedValue(undefined) }
    io.mkdir.mockResolvedValue(undefined)
    io.lstat.mockImplementation(async (path: string) => path === '/sessions/source.jsonl' || path.endsWith('.lock') ? stat : directory)
    io.open.mockImplementation(async (path: string) => {
      if (path.endsWith('.lock')) return lock
      if (path === '/sessions/source.jsonl') return handle
      throw missing
    })
    const ledger = new UsageLedger({ ledgerPath: '/profile/ledger', sessionRoot: '/sessions' })
    const error = await ledger.captureSession('/sessions/source.jsonl').catch(error => error)
    expect(error).toBeInstanceOf(UsageLedgerError)
    // The Store keeps ordinary failures retryable; the actual file reader
    // retains explicit resource uncertainty on its original source cause.
    expect(error.closeUnknown).toBeUndefined()
    expect(error.cause).toBeInstanceOf(SessionUsageReadError)
    expect(error.cause).toMatchObject({ closeUnknown: true, cause: failure })
    await expect(ledger.captureSession('/sessions/source.jsonl')).rejects.toMatchObject({ cause: error.cause })
    expect(handle.close).toHaveBeenCalledTimes(1)
    expect(io.unlink.mock.calls).toEqual([['/profile/ledger.lock'], ['/profile/ledger.lock']])
  })
})
