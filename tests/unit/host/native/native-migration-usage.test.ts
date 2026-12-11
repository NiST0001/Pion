import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createMigrationUsageCapture } from '../../../../src/host/native/migration/migration-usage'

const mocks = vi.hoisted(() => ({ constructor: vi.fn(), capture: vi.fn(), realpath: vi.fn(), lstat: vi.fn(), opendir: vi.fn() }))
vi.mock('node:fs/promises', async original => ({
  ...await original<typeof import('node:fs/promises')>(), realpath: mocks.realpath, lstat: mocks.lstat, opendir: mocks.opendir
}))
vi.mock('../../../../src/main/usage-ledger', () => ({
  UsageLedger: class {
    constructor(options: unknown) { mocks.constructor(options) }
    captureAllForMigration(check: () => Promise<void>) { return mocks.capture(check) }
  }
}))
const options = { captureSourceProfile: '/migration/source', captureSessionsRoot: '/history/sessions' }
const directory = { isDirectory: () => true, isSymbolicLink: () => false, dev: 1n, ino: 2n }

beforeEach(() => {
  vi.clearAllMocks()
  mocks.realpath.mockReset().mockImplementation(async path => path)
  mocks.lstat.mockReset().mockResolvedValue(directory)
  mocks.opendir.mockReset().mockImplementation(async () => ({ read: async () => null, close: async () => undefined }))
  mocks.capture.mockReset().mockImplementation(async check => { await check(); return { captured: true } })
})

describe('trusted offline usage capture owner', () => {
  it('constructs without IO and binds only the explicit ledger and sessions roots', async () => {
    const port = createMigrationUsageCapture(options)
    expect(mocks.constructor).toHaveBeenCalledWith({ ledgerPath: '/migration/source/pion-usage-ledger.json', sessionRoot: '/history/sessions' })
    expect(mocks.realpath).not.toHaveBeenCalled()
    expect(mocks.capture).not.toHaveBeenCalled()
    const assertCurrent = vi.fn(async () => undefined)
    await expect(port.captureUsage(options.captureSourceProfile, assertCurrent)).resolves.toEqual({ sourceProfile: options.captureSourceProfile, captured: true })
    expect(assertCurrent.mock.calls.length).toBeGreaterThan(2)
    await port.drain()
    expect(mocks.capture).toHaveBeenCalledTimes(1)
  })

  it('rejects mismatched roots and missing marker proof before IO', async () => {
    const port = createMigrationUsageCapture(options)
    await expect(port.captureUsage('/different', async () => undefined)).rejects.toThrow('mismatch')
    await expect(port.captureUsage(options.captureSourceProfile)).rejects.toThrow('cooperative migration lease check')
    expect(mocks.realpath).not.toHaveBeenCalled()
  })

  it.each(['ENOENT', 'EACCES'])('rejects %s sessions root rather than claiming empty history', async code => {
    mocks.realpath.mockRejectedValue(Object.assign(new Error(code), { code }))
    const port = createMigrationUsageCapture(options)
    await expect(port.captureUsage(options.captureSourceProfile, async () => undefined)).rejects.toMatchObject({ code })
    expect(mocks.capture).not.toHaveBeenCalled()
    await port.drain()
  })

  it('refuses alias directories and overlapping explicit roots', async () => {
    expect(() => createMigrationUsageCapture({ ...options, captureSessionsRoot: '/migration/source/sessions' })).toThrow('overlap')
    const port = createMigrationUsageCapture(options)
    mocks.realpath.mockResolvedValue('/another/canonical')
    await expect(port.captureUsage(options.captureSourceProfile, async () => undefined)).rejects.toThrow('Canonical')
    expect(mocks.capture).not.toHaveBeenCalled()
  })

  it('propagates required capture failure and permits a later explicit closed retry', async () => {
    const error = new Error('required collection failed')
    mocks.capture.mockRejectedValueOnce(error)
    const port = createMigrationUsageCapture(options)
    await expect(port.captureUsage(options.captureSourceProfile, async () => undefined)).rejects.toBe(error)
    await port.drain()
    await expect(port.captureUsage(options.captureSourceProfile, async () => undefined)).resolves.toMatchObject({ captured: true })
  })

  it('keeps the actual pending capture through drain and refuses overlapping calls', async () => {
    let finish!: () => void
    let entered!: () => void
    const started = new Promise<void>(resolve => { entered = resolve })
    mocks.capture.mockImplementation(() => new Promise<void>(resolve => { finish = resolve; entered() }))
    const port = createMigrationUsageCapture(options)
    const capture = port.captureUsage(options.captureSourceProfile, async () => undefined)
    await started
    let drained = false
    const drain = port.drain().then(() => { drained = true })
    await expect(port.captureUsage(options.captureSourceProfile, async () => undefined)).rejects.toThrow('pending')
    expect(drained).toBe(false)
    finish()
    await capture
    await drain
  })

  it('leaves settled close errors with the original ledger without an extra wrapper latch', async () => {
    const error = Object.assign(new Error('unknown close'), { closeUnknown: true })
    mocks.capture.mockRejectedValueOnce(error)
    const port = createMigrationUsageCapture(options)
    await expect(port.captureUsage(options.captureSourceProfile, async () => undefined)).rejects.toBe(error)
    await port.drain()
    expect(mocks.capture).toHaveBeenCalledTimes(1) // No automatic retry.
    await expect(port.captureUsage(options.captureSourceProfile, async () => undefined)).resolves.toMatchObject({ captured: true })
    expect(mocks.constructor).toHaveBeenCalledTimes(1)
    expect(mocks.capture).toHaveBeenCalledTimes(2)
  })

  it('rechecks the original marker at the actual transaction boundary', async () => {
    const assertCurrent = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValue(new Error('marker changed'))
    const port = createMigrationUsageCapture(options)
    await expect(port.captureUsage(options.captureSourceProfile, assertCurrent)).rejects.toThrow('marker changed')
    await port.drain()
  })
})

// Exercise the public ledger API with pure mocked collection/flush; no profile or SDK IO.
describe('UsageLedger durable migration API', () => {
  it('revalidates empty existing history without dirtying unchanged ledger data', async () => {
    const { UsageLedger } = await vi.importActual<typeof import('../../../../src/main/usage-ledger')>('../../../../src/main/usage-ledger')
    const { UsageLedgerStore } = await import('../../../../src/main/usage-ledger-store')
    const data = { version: 1 as const, revision: 7, collectedAt: 123, sessions: [], future: { preserved: true } }
    let dirty: boolean | undefined
    const transaction = vi.spyOn(UsageLedgerStore.prototype, 'transaction').mockImplementation(async (change, verify, durable) => {
      const result = await change(data)
      dirty = result.dirty
      await verify?.(result.value)
      expect(durable).toBe(true)
      return { data, value: result.value }
    })
    try {
      const ledger = new UsageLedger({ ledgerPath: '/migration/source/pion-usage-ledger.json', sessionRoot: '/history/sessions' })
      await expect(ledger.captureAllForMigration(async () => undefined)).resolves.toEqual({ captured: true })
      expect(dirty).toBe(false)
      expect(data).toEqual({ version: 1, revision: 7, collectedAt: 123, sessions: [], future: { preserved: true } })
    } finally { transaction.mockRestore() }
  })

  it('rejects an absent required root inside the actual collection transaction', async () => {
    const { UsageLedger } = await vi.importActual<typeof import('../../../../src/main/usage-ledger')>('../../../../src/main/usage-ledger')
    const { UsageLedgerStore } = await import('../../../../src/main/usage-ledger-store')
    const transaction = vi.spyOn(UsageLedgerStore.prototype, 'transaction').mockImplementation(async change => {
      const data = { version: 1 as const, revision: 7, collectedAt: 123, sessions: [] }
      const result = await change(data)
      return { data, value: result.value }
    })
    mocks.lstat.mockRejectedValue(Object.assign(new Error('missing'), { code: 'ENOENT' }))
    try {
      const ledger = new UsageLedger({ ledgerPath: '/migration/source/pion-usage-ledger.json', sessionRoot: '/history/sessions' })
      await expect(ledger.captureAllForMigration(async () => undefined)).rejects.toMatchObject({ code: 'ENOENT' })
      expect(mocks.opendir).not.toHaveBeenCalled()
    } finally { transaction.mockRestore() }
  })

  it('requires full foreground required collection and waits for actual flush', async () => {
    const { UsageLedger } = await vi.importActual<typeof import('../../../../src/main/usage-ledger')>('../../../../src/main/usage-ledger')
    const ledger = new UsageLedger({ ledgerPath: '/migration/source/pion-usage-ledger.json', sessionRoot: '/history/sessions' })
    const calls: string[] = []
    const internal = ledger as unknown as { collect: (...args: unknown[]) => Promise<unknown> }
    const collect = vi.spyOn(internal, 'collect').mockImplementation(async () => { calls.push('collect') })
    const flush = vi.spyOn(ledger, 'flush').mockImplementation(async () => { calls.push('flush') })
    const check = vi.fn(async () => { calls.push('marker') })
    await expect(ledger.captureAllForMigration(check)).resolves.toEqual({ captured: true })
    expect(collect).toHaveBeenCalledWith(undefined, false, true, check)
    expect(calls).toEqual(['marker', 'collect', 'marker', 'flush', 'marker'])
    collect.mockRestore(); flush.mockRestore()
  })

  it('propagates required collection errors without producing a capture receipt', async () => {
    const { UsageLedger } = await vi.importActual<typeof import('../../../../src/main/usage-ledger')>('../../../../src/main/usage-ledger')
    const ledger = new UsageLedger({ ledgerPath: '/migration/source/pion-usage-ledger.json', sessionRoot: '/history/sessions' })
    const error = Object.assign(new Error('unknown close'), { closeUnknown: true })
    const internal = ledger as unknown as { collect: (...args: unknown[]) => Promise<unknown> }
    const collect = vi.spyOn(internal, 'collect').mockRejectedValue(error)
    const flush = vi.spyOn(ledger, 'flush')
    await expect(ledger.captureAllForMigration(async () => undefined)).rejects.toBe(error)
    expect(flush).not.toHaveBeenCalled()
    collect.mockRestore(); flush.mockRestore()
  })
})
