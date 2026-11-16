import { describe, expect, it, vi } from 'vitest'
const fixture = vi.hoisted(() => ({ close: vi.fn(), reads: vi.fn(async () => null), stat: {
  isDirectory: () => true, isSymbolicLink: () => false,
  dev: 1n, ino: 2n, mtimeNs: 3n, ctimeNs: 4n
} }))
vi.mock('node:fs/promises', () => ({ lstat: vi.fn(async () => fixture.stat),
  opendir: vi.fn(async () => ({ read: fixture.reads, close: fixture.close })) }))
vi.mock('../../../src/main/usage-ledger-store', () => ({
  UsageLedgerError: class extends Error {},
  UsageLedgerStore: class {
    async transaction(change: (value: unknown) => Promise<unknown>) {
      return change({ version: 1, revision: 1, collectedAt: 1, sessions: [] })
    }
  },
  directoryProof: vi.fn(async () => []), checkDirectories: vi.fn(async () => {}),
  usageHash: (value: unknown) => JSON.stringify(value), addUsage: vi.fn(),
  zeroUsage: () => ({ input: 0, output: 0, cacheRead: 0, cacheWrite: 0, reasoning: 0, total: 0, costUsd: 0 })
}))
import { UsageLedger } from '../../../src/main/usage-ledger'
describe('migration directory close provenance', () => {
  it('keeps the original explicitly unknown close and refuses another attempt', async () => {
    const error = Object.assign(new Error('unknown directory close'), { closeUnknown: true })
    fixture.close.mockRejectedValue(error)
    const ledger = new UsageLedger({ ledgerPath: '/isolated/profile/ledger.json', sessionRoot: '/isolated/unknown-sessions' })
    await expect(ledger.captureAllForMigration(async () => {})).rejects.toBe(error)
    await expect(ledger.captureAllForMigration(async () => {})).rejects.toBe(error)
    expect(fixture.close).toHaveBeenCalledTimes(1)
  })
  it('keeps an earlier explicit unknown when closing then reports an ordinary failure', async () => {
    const original = Object.assign(new Error('read unknown'), { closeUnknown: true })
    fixture.close.mockClear().mockRejectedValueOnce(new Error('ordinary close failure'))
    fixture.reads.mockRejectedValueOnce(original)
    const ledger = new UsageLedger({ ledgerPath: '/isolated/profile/ledger.json', sessionRoot: '/isolated/unknown-discovery-read' })
    await expect(ledger.captureAllForMigration(async () => {})).rejects.toBe(original)
    await expect(ledger.captureAllForMigration(async () => {})).rejects.toBe(original)
    expect(fixture.close).toHaveBeenCalledTimes(1)
  })
})
