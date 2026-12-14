import type { AppSettings } from '../../../main/app-settings'
import type { UsageLedger } from '../../../main/usage-ledger'
import type { UsageOverview, UsageOverviewQuery } from '../../../shared/usage-overview'
import type { TokenUsage } from '../../../shared/operations'
import { NATIVE_P4_USAGE_OPERATIONS, parseNativeP4UsageArgs,
  type NativeP4UsageOverview, type NativeP4UsageSettings } from '../../../shared/desktop-protocol/native-p4-usage'
import { publishNativeBusinessWrite, type NativeBusinessContext, type NativeBusinessDomain } from './types'

export interface NativeP4UsagePorts {
  /** The composition's existing global ledger; getOverview owns full collection and dedup/projection. */
  ledger: Pick<UsageLedger, 'getOverview' | 'setBackgroundCollectionEnabled'>
  settings: Pick<AppSettings, 'load' | 'usageBackgroundCollectionEnabled' | 'setUsageBackgroundCollectionEnabled'>
  /** Same loaded AppSettings/atomic owner as settings; never a second file or UI memory fallback.
   * save must recheck assertCurrent inside the owner's serialized patch, before atomic publication. */
  preference?: { readStartDay(): number; saveStartDay(startDay: number, assertCurrent: () => void): Promise<void> }
}
export interface NativeP4UsageDomain extends NativeBusinessDomain {
  /** Explicit interactive composition only; startup load failure leaves collector disabled. */
  initialize(): Promise<void>
}

function usage(v: TokenUsage): TokenUsage {
  return { input: v.input, output: v.output, cacheRead: v.cacheRead, cacheWrite: v.cacheWrite,
    reasoning: v.reasoning, total: v.total, costUsd: v.costUsd }
}
/** Allowlist aggregates; future host-only evidence fields never reach G1 implicitly. */
function aggregates(v: UsageOverview): UsageOverview {
  return { revision: v.revision, collectedAt: v.collectedAt, firstRecordAt: v.firstRecordAt,
    totals: usage(v.totals), sessions: v.sessions, projects: v.projects, records: v.records,
    ...(v.period ? { period: { year: v.period.year, month: v.period.month, date: v.period.date,
      startDay: v.period.startDay, startAt: v.period.startAt, endAt: v.period.endAt } } : {}),
    availableYears: v.availableYears?.slice(), availableMonths: v.availableMonths?.slice(), availableDates: v.availableDates?.slice(),
    byProject: v.byProject.map(p => ({ cwd: p.cwd, sessions: p.sessions, usage: usage(p.usage) })),
    byModel: v.byModel.map(m => ({ source: m.source, provider: m.provider, modelId: m.modelId, usage: usage(m.usage) })),
    daily: v.daily.map(d => ({ date: d.date, usage: usage(d.usage) })),
    coverage: { discoveredSessions: v.coverage.discoveredSessions, collectedSessions: v.coverage.collectedSessions,
      unavailableSessions: v.coverage.unavailableSessions, unresolvedSessions: v.coverage.unresolvedSessions,
      unverifiedSources: v.coverage.unverifiedSources, discoveryIncomplete: v.coverage.discoveryIncomplete,
      hasConflicts: v.coverage.hasConflicts, limitReached: v.coverage.limitReached }, warnings: v.warnings.slice() }
}

/** No constructor I/O, new Store, SDK, timers or scans. Every overview call is an explicit UI intent. */
export function createNativeP4UsageDomain(ports: NativeP4UsagePorts): NativeP4UsageDomain {
  let retired = false
  const pending = new Set<Promise<unknown>>()
  const settings = (): NativeP4UsageSettings => ({ backgroundCollectionEnabled: ports.settings.usageBackgroundCollectionEnabled,
    ...(ports.preference ? { startDay: ports.preference.readStartDay() } : {}) })
  const assertLive = (context: NativeBusinessContext): void => {
    context.assertCurrent()
    if (retired) throw new Error('Usage domain retired')
  }
  function track<T>(work: Promise<T>): Promise<T> {
    pending.add(work)
    void work.then(() => pending.delete(work), () => pending.delete(work))
    return work
  }
  let initialization: Promise<void> | undefined
  async function execute(operation: string, input: unknown, context: NativeBusinessContext): Promise<unknown> {
    if (retired) throw new Error('Usage domain retired')
    context.assertCurrent()
    const args = parseNativeP4UsageArgs(operation, input)
    if (operation === 'overview') {
      // The original API collects the whole fixed history, resolves lineage, then filters.
      // Never reconstruct period totals from daily (all-time daily contains only 30 days).
      const overview = await ports.ledger.getOverview(args as UsageOverviewQuery)
      context.assertCurrent()
      if (retired) throw new Error('Usage domain retired')
      return { scope: 'global', costBasis: 'sdk-estimate-usd', overview: aggregates(overview) } satisfies NativeP4UsageOverview
    }
    await ports.settings.load()
    context.assertCurrent()
    if (retired) throw new Error('Usage domain retired')
    if (operation === 'setStartDay') {
      if (!ports.preference) throw new Error('Persistent usage preference unavailable')
      await ports.preference.saveStartDay((args as { startDay: number }).startDay, () => assertLive(context))
      return publishNativeBusinessWrite(settings)
    }
    if (operation === 'setBackgroundCollection') {
      await ports.settings.setUsageBackgroundCollectionEnabled((args as { enabled: boolean }).enabled, () => assertLive(context))
      // Apply only after real persistence. Even if publication retires meanwhile, the
      // already-accepted saved setting and the owning collector remain consistent.
      return publishNativeBusinessWrite(() => {
        if (!retired) ports.ledger.setBackgroundCollectionEnabled(ports.settings.usageBackgroundCollectionEnabled)
        return settings()
      })
    }
    return settings()
  }
  return {
    domain: 'usage', operations: NATIVE_P4_USAGE_OPERATIONS,
    initialize() {
      if (retired) return Promise.reject(new Error('Usage domain retired'))
      if (initialization) return initialization
      const work = track((async () => {
        await ports.settings.load()
        if (retired) throw new Error('Usage domain retired')
        ports.ledger.setBackgroundCollectionEnabled(ports.settings.usageBackgroundCollectionEnabled)
      })())
      initialization = work
      void work.catch(() => { if (initialization === work) initialization = undefined })
      return work
    },
    execute(operation, args, context) { return track(execute(operation, args, context)) },
    retire() { retired = true },
    async shutdown() {
      retired = true
      // Retirement removes publication only; accepted scan/write/FD promises retain
      // their slots until the owning service's real finally/close has completed.
      await Promise.allSettled([...pending])
    }
  }
}
