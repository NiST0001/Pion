import type { UsageOverview, UsageOverviewQuery } from '../usage-overview'
import { validateUsageOverviewQuery } from '../usage-period'

/** Global aggregates only. Receipt evidence and raw ledger documents stay in the host. */
export const NATIVE_P4_USAGE_OPERATIONS = ['overview', 'settings', 'setBackgroundCollection', 'setStartDay'] as const
export type NativeP4UsageOperation = typeof NATIVE_P4_USAGE_OPERATIONS[number]
export interface NativeP4UsageSettings {
  backgroundCollectionEnabled: boolean
  /** Absent when the composition has no persistent preference owner. */
  startDay?: number
}
export interface NativeP4UsageOverview {
  scope: 'global'
  costBasis: 'sdk-estimate-usd'
  overview: UsageOverview
}
export type NativeP4UsageArgs = UsageOverviewQuery | { enabled: boolean } | { startDay: number } | Record<string, never>

export function parseNativeP4UsageArgs(operation: string, args: unknown): NativeP4UsageArgs {
  if (!args || typeof args !== 'object' || Array.isArray(args)) throw new Error('Invalid usage arguments')
  const record = args as Record<string, unknown>
  if (operation === 'overview') return validateUsageOverviewQuery(record) ?? {}
  if (operation === 'settings' && Object.keys(record).length === 0) return {}
  if (operation === 'setBackgroundCollection' && Object.keys(record).length === 1 && typeof record.enabled === 'boolean') {
    return { enabled: record.enabled }
  }
  if (operation === 'setStartDay' && Object.keys(record).length === 1
    && Number.isInteger(record.startDay) && (record.startDay as number) >= 1 && (record.startDay as number) <= 31) {
    return { startDay: record.startDay as number }
  }
  throw new Error('Invalid usage operation or arguments')
}
