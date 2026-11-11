import { readFile } from 'node:fs/promises'
import { describe, expect, it, vi } from 'vitest'
import { createNativeP4UsageDomain, type NativeP4UsagePorts } from '../../src/host/native-p4-usage'
import type { NativeBusinessContext } from '../../src/host/native-business-types'
import type { UsageOverview } from '../../src/shared/usage-overview'
import { usageDayPeriod, usagePeriod, usageYearPeriod } from '../../src/shared/usage-period'

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
function overview(): UsageOverview {
  return { revision: 9, collectedAt: 123, firstRecordAt: 1,
    totals: { input: 12, output: 8, cacheRead: 0, cacheWrite: 0, reasoning: 2, total: 20, costUsd: 7 },
    sessions: 4, projects: 2, records: 8, byProject: [], byModel: [],
    // Deliberately not the all-time amount. Adapter must delegate the full-history projection.
    daily: [{ date: '2024-02-29', usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, reasoning: 0, total: 2, costUsd: 1 } }],
    availableYears: ['2024', '2023'], availableMonths: ['2024-02'], availableDates: ['2024-02-29'],
    coverage: { discoveredSessions: 10, collectedSessions: 7, unavailableSessions: 3, unresolvedSessions: 1, limitReached: false },
    warnings: ['incomplete-history', 'unresolved-lineage'] }
}
function harness() {
  const context: NativeBusinessContext = { target: null, ownerId: 1, intentRevision: 1, assertCurrent: vi.fn() }
  let enabled = true
  const ledger = { getOverview: vi.fn<NativeP4UsagePorts['ledger']['getOverview']>().mockResolvedValue(overview()), setBackgroundCollectionEnabled: vi.fn() }
  const settings = { load: vi.fn().mockResolvedValue(undefined),
    get usageBackgroundCollectionEnabled() { return enabled },
    setUsageBackgroundCollectionEnabled: vi.fn(async (value: boolean, assertCurrent: () => void = () => {}) => {
      assertCurrent(); enabled = value
    }) }
  return { ledger, settings, context, domain: createNativeP4UsageDomain({ ledger, settings }) }
}

describe('native P4 global usage adapter (mock collection only)', () => {
  it('has no construction/parse collection and rejects paths, combined filters and invalid dates before I/O', async () => {
    const h = harness()
    expect(h.domain.domain).toBe('usage')
    expect(h.domain.parse('overview', { year: '2024', startDay: 31 })).toEqual({ year: '2024', startDay: 31 })
    for (const args of [{ cwd: '/private' }, { path: '/private' }, { year: '2024', month: '2024-02' },
      { date: '2023-02-29' }, { month: '2024-13' }, { startDay: 0 }, { startDay: 32 }, { startDay: 1.5 }, null]) {
      await expect(h.domain.execute('overview', args, h.context)).rejects.toThrow()
    }
    expect(h.ledger.getOverview).not.toHaveBeenCalled()
    expect(h.settings.load).not.toHaveBeenCalled()
  })

  it('passes mutually exclusive filters to existing full-history API; global coverage and all-time totals survive', async () => {
    const h = harness()
    for (const query of [{}, { year: '2024', startDay: 31 }, { month: '2024-02', startDay: 31 }, { date: '2024-02-29', startDay: 31 }]) {
      const result = await h.domain.execute('overview', query, h.context)
      expect(h.ledger.getOverview).toHaveBeenLastCalledWith(query)
      expect(result).toMatchObject({ scope: 'global', costBasis: 'sdk-estimate-usd', overview: {
        totals: { costUsd: 7, total: 20 }, records: 8, coverage: overview().coverage, warnings: overview().warnings } })
    }
    expect(h.settings.load).not.toHaveBeenCalled()
    expect(usagePeriod('2024-02', 31)).toMatchObject({ startAt: Date.parse('2024-02-29T00:00:00Z'), endAt: Date.parse('2024-03-31T00:00:00Z') })
    expect(usageYearPeriod('2024', 31)).toMatchObject({ startAt: Date.parse('2024-01-01T00:00:00Z'), endAt: Date.parse('2025-01-01T00:00:00Z') })
    expect(usageDayPeriod('2024-02-29', 31)).toMatchObject({ startAt: Date.parse('2024-02-29T00:00:00Z'), endAt: Date.parse('2024-03-01T00:00:00Z') })
  })

  it('allowlists aggregates and preserves every aggregate date without exporting ledger evidence', async () => {
    const h = harness()
    const data = Object.assign(overview(), { receipts: ['PRIVATE'], sessionsEvidence: 'PRIVATE' })
    data.daily = Array.from({ length: 366 }, (_, n) => ({ date: String(n), usage: { ...data.totals } }))
    h.ledger.getOverview.mockResolvedValue(data)
    const result = await h.domain.execute('overview', {}, h.context) as { overview: UsageOverview }
    expect(result.overview.daily).toHaveLength(366)
    expect(JSON.stringify(result)).not.toContain('PRIVATE')
  })

  it('settings read does not collect; persists background setting before applying it and propagates failed saves', async () => {
    const h = harness()
    expect(await h.domain.execute('settings', {}, h.context)).toEqual({ backgroundCollectionEnabled: true })
    const gate = deferred<void>()
    const save = h.settings.setUsageBackgroundCollectionEnabled.getMockImplementation()!
    h.settings.setUsageBackgroundCollectionEnabled.mockImplementation(async (value, guard) => { await gate.promise; await save(value, guard) })
    const pending = h.domain.execute('setBackgroundCollection', { enabled: false }, h.context)
    await Promise.resolve(); await Promise.resolve()
    expect(h.ledger.setBackgroundCollectionEnabled).not.toHaveBeenCalled()
    gate.resolve()
    expect(await pending).toEqual({ backgroundCollectionEnabled: false })
    expect(h.ledger.setBackgroundCollectionEnabled).toHaveBeenCalledWith(false)
    h.settings.setUsageBackgroundCollectionEnabled.mockRejectedValueOnce(new Error('bad settings'))
    await expect(h.domain.execute('setBackgroundCollection', { enabled: true }, h.context)).rejects.toThrow('bad settings')
    expect(h.ledger.setBackgroundCollectionEnabled).toHaveBeenCalledTimes(1)
    expect(h.ledger.getOverview).not.toHaveBeenCalled()
  })

  it.each(['context', 'domain'] as const)('rechecks %s retirement inside the queued background-setting precommit', async retirement => {
    const h = harness(), entered = deferred<void>(), gate = deferred<void>()
    const save = h.settings.setUsageBackgroundCollectionEnabled.getMockImplementation()!
    h.settings.setUsageBackgroundCollectionEnabled.mockImplementationOnce(async (value, guard) => {
      entered.resolve()
      expect(guard).toBeTypeOf('function')
      await gate.promise
      await save(value, guard)
    })
    const work = h.domain.execute('setBackgroundCollection', { enabled: false }, h.context)
    const rejected = expect(work).rejects.toThrow('retired')
    await entered.promise
    if (retirement === 'context') vi.mocked(h.context.assertCurrent).mockImplementation(() => { throw new Error('owner retired') })
    else h.domain.retire!()
    gate.resolve(); await rejected
    expect(h.settings.usageBackgroundCollectionEnabled).toBe(true)
    expect(h.ledger.setBackgroundCollectionEnabled).not.toHaveBeenCalled()
    expect(h.ledger.getOverview).not.toHaveBeenCalled()
  })

  it('preserves an accepted setting after UI intent retires and updates its still-live collector', async () => {
    const h = harness(), published = deferred<void>(), writeClosed = deferred<void>()
    await h.settings.setUsageBackgroundCollectionEnabled(false)
    const save = h.settings.setUsageBackgroundCollectionEnabled.getMockImplementation()!
    h.settings.setUsageBackgroundCollectionEnabled.mockImplementationOnce(async (value, guard) => {
      await save(value, guard)
      published.resolve(); await writeClosed.promise
    })
    const work = h.domain.execute('setBackgroundCollection', { enabled: true }, h.context)
    const rejected = expect(work).rejects.toThrow('UI retired')
    await published.promise
    vi.mocked(h.context.assertCurrent).mockImplementation(() => { throw new Error('UI retired') })
    expect(h.settings.usageBackgroundCollectionEnabled).toBe(true)
    expect(h.ledger.setBackgroundCollectionEnabled).not.toHaveBeenCalled()
    writeClosed.resolve(); await rejected
    expect(h.settings.usageBackgroundCollectionEnabled).toBe(true)
    expect(h.ledger.setBackgroundCollectionEnabled).toHaveBeenCalledTimes(1)
    expect(h.ledger.setBackgroundCollectionEnabled).toHaveBeenCalledWith(true)
    expect(h.ledger.getOverview).not.toHaveBeenCalled()
  })

  it('drains the actual accepted write on shutdown without starting a retired collector', async () => {
    const h = harness(), published = deferred<void>(), writeClosed = deferred<void>()
    await h.settings.setUsageBackgroundCollectionEnabled(false)
    const save = h.settings.setUsageBackgroundCollectionEnabled.getMockImplementation()!
    h.settings.setUsageBackgroundCollectionEnabled.mockImplementationOnce(async (value, guard) => {
      await save(value, guard)
      published.resolve(); await writeClosed.promise
    })
    const work = h.domain.execute('setBackgroundCollection', { enabled: true }, h.context)
    const rejected = expect(work).rejects.toThrow('retired')
    await published.promise
    let drained = false
    const shutdown = h.domain.shutdown!().then(() => { drained = true })
    await Promise.resolve(); await Promise.resolve()
    expect(drained).toBe(false)
    expect(h.settings.usageBackgroundCollectionEnabled).toBe(true)
    expect(h.ledger.setBackgroundCollectionEnabled).not.toHaveBeenCalled()
    writeClosed.resolve(); await rejected; await shutdown
    expect(drained).toBe(true)
    expect(h.settings.usageBackgroundCollectionEnabled).toBe(true)
    expect(h.ledger.setBackgroundCollectionEnabled).not.toHaveBeenCalled()
    expect(h.ledger.getOverview).not.toHaveBeenCalled()
  })

  it('bad ledger propagates without reset, while retired UI keeps real scan pending until actual completion', async () => {
    const h = harness()
    h.ledger.getOverview.mockRejectedValueOnce(new Error('bad ledger checksum'))
    await expect(h.domain.execute('overview', {}, h.context)).rejects.toThrow('bad ledger checksum')
    const gate = deferred<UsageOverview>()
    h.ledger.getOverview.mockReturnValueOnce(gate.promise)
    const work = Promise.resolve(h.domain.execute('overview', {}, h.context))
    const rejected = expect(work).rejects.toThrow('retired')
    h.domain.retire!()
    let drained = false
    const shutdown = h.domain.shutdown!().then(() => { drained = true })
    await Promise.resolve(); await Promise.resolve()
    expect(drained).toBe(false)
    await expect(h.domain.execute('overview', {}, h.context)).rejects.toThrow('retired')
    gate.resolve(overview())
    await rejected; await shutdown
    expect(drained).toBe(true)
    expect(h.ledger.getOverview).toHaveBeenCalledTimes(2)
  })

  it('initializes the original collector from loaded settings only at explicit interactive startup, once', async () => {
    const h = harness()
    await h.settings.setUsageBackgroundCollectionEnabled(false)
    const domain = createNativeP4UsageDomain(h)
    expect(h.settings.load).not.toHaveBeenCalled()
    expect(h.ledger.setBackgroundCollectionEnabled).not.toHaveBeenCalled()
    const first = domain.initialize()
    expect(domain.initialize()).toBe(first)
    await first
    expect(h.ledger.setBackgroundCollectionEnabled).toHaveBeenCalledTimes(1)
    expect(h.ledger.setBackgroundCollectionEnabled).toHaveBeenCalledWith(false)
    expect(h.ledger.getOverview).not.toHaveBeenCalled()
    const defaults = harness()
    await defaults.domain.initialize()
    expect(defaults.ledger.setBackgroundCollectionEnabled).toHaveBeenCalledWith(true)
    expect(defaults.ledger.getOverview).not.toHaveBeenCalled()
    const failed = harness()
    failed.settings.load.mockRejectedValueOnce(new Error('settings read failed'))
    await expect(failed.domain.initialize()).rejects.toThrow('settings read failed')
    expect(failed.ledger.setBackgroundCollectionEnabled).not.toHaveBeenCalled()
  })

  it('startup load retains real pending through shutdown and retirement prevents enabling a late collector', async () => {
    const h = harness()
    const gate = deferred<void>()
    h.settings.load.mockReturnValueOnce(gate.promise)
    const init = h.domain.initialize()
    const rejected = expect(init).rejects.toThrow('retired')
    let drained = false
    const close = h.domain.shutdown!().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    gate.resolve()
    await rejected; await close
    expect(h.ledger.setBackgroundCollectionEnabled).not.toHaveBeenCalled()
    expect(h.ledger.getOverview).not.toHaveBeenCalled()
  })

  it('loads and atomically saves start day through the injected settings owner, preserves failures and rechecks original intent', async () => {
    const h = harness()
    let saved = 31
    const preference = { readStartDay: () => saved,
      saveStartDay: vi.fn(async (value: number, assertCurrent: () => void) => { assertCurrent(); saved = value }) }
    const domain = createNativeP4UsageDomain({ ...h, preference })
    expect(await domain.execute('settings', {}, h.context)).toEqual({ backgroundCollectionEnabled: true, startDay: 31 })
    for (const startDay of [0, 32, 1.5, '2', null]) {
      await expect(domain.execute('setStartDay', { startDay }, h.context)).rejects.toThrow()
    }
    expect(preference.saveStartDay).not.toHaveBeenCalled()
    expect(await domain.execute('setStartDay', { startDay: 28 }, h.context)).toMatchObject({ startDay: 28 })
    const nextInstance = createNativeP4UsageDomain({ ...h, preference })
    expect(await nextInstance.execute('settings', {}, h.context)).toMatchObject({ startDay: 28 })
    preference.saveStartDay.mockRejectedValueOnce(new Error('atomic write failed'))
    await expect(domain.execute('setStartDay', { startDay: 1 }, h.context)).rejects.toThrow('atomic write failed')
    expect(saved).toBe(28)
    const gate = deferred<void>()
    preference.saveStartDay.mockImplementationOnce(async (value, assertCurrent) => { await gate.promise; assertCurrent(); saved = value })
    const work = domain.execute('setStartDay', { startDay: 2 }, h.context)
    await Promise.resolve(); await Promise.resolve()
    vi.mocked(h.context.assertCurrent).mockImplementation(() => { throw new Error('old root') })
    gate.resolve()
    await expect(work).rejects.toThrow('old root')
    expect(saved).toBe(28)
    expect(h.ledger.getOverview).not.toHaveBeenCalled()
  })

  it('retains every loaded project/model row and exact source identity without pagination budgets in the host', async () => {
    const h = harness(); const data = overview()
    data.byProject = Array.from({ length: 1001 }, (_, n) => ({ cwd: `/project/${n}`, sessions: 1, usage: data.totals }))
    data.byModel = [{ source: 'tool-summary', usage: data.totals },
      ...Array.from({ length: 1001 }, (_, n) => ({ source: 'model' as const, provider: `provider/${n}`, modelId: 'same', usage: data.totals }))]
    h.ledger.getOverview.mockResolvedValue(data)
    const result = await h.domain.execute('overview', {}, h.context) as { overview: UsageOverview }
    expect(result.overview.byProject).toEqual(data.byProject)
    expect(result.overview.byModel).toEqual(data.byModel)
  })

  it('native UI pages complete aggregate groups with real keys, persisted-before-query start day and shared accessible select', async () => {
    const source = await readFile(new URL('../../native/gpui/src/p4_usage.rs', import.meta.url), 'utf8')
    for (const group of ['byProject', 'byModel', 'daily']) expect(source).toContain(`self.distribution(${group === 'byProject' ? 0 : group === 'byModel' ? 1 : 2}, "${group}"`)
    expect(source).toContain('rows.iter().skip(page * PAGE_SIZE).take(PAGE_SIZE)')
    expect(source).toContain('row_identity(key, row)')
    expect(source).toContain('Select::new(id)')
    expect(source).toContain('.role(Role::ListBoxOption).aria_selected')
    expect(source).toContain('.track_scroll(&self.scrolls[index])')
    expect(source).toContain('self.request("setStartDay", json!({"startDay":value}), cx)')
    expect(source).toContain('if self.state.scope().epoch != scope.epoch')
    expect(source).not.toContain('↻')
  })

  it('checks the original owner after awaits and does not publish late scan results', async () => {
    const h = harness()
    const gate = deferred<UsageOverview>()
    h.ledger.getOverview.mockReturnValueOnce(gate.promise)
    const work = h.domain.execute('overview', {}, h.context)
    vi.mocked(h.context.assertCurrent).mockImplementation(() => { throw new Error('stale owner') })
    gate.resolve(overview())
    await expect(work).rejects.toThrow('stale owner')
    expect(h.ledger.getOverview).toHaveBeenCalledTimes(1)
  })
})
