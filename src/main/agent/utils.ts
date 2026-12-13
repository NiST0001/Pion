import { access } from 'node:fs/promises'
import type { TokenUsage } from '../../shared/operations'

export async function pathExists(path: string): Promise<boolean> {
  try {
    await access(path)
    return true
  } catch {
    return false
  }
}

export function safeExternalUrl(value: unknown): string | null {
  if (typeof value !== 'string') return null
  try {
    const url = new URL(value)
    return url.protocol === 'https:' || url.protocol === 'http:' ? url.toString() : null
  } catch {
    return null
  }
}

export function finiteMetric(value: unknown): number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : 0
}

/** Pi usage objects are cumulative snapshots for one assistant model call. */
export function normalizeTokenUsage(value: unknown): TokenUsage | null {
  if (!value || typeof value !== 'object') return null
  const usage = value as Record<string, unknown>
  const cost = usage.cost && typeof usage.cost === 'object'
    ? usage.cost as Record<string, unknown>
    : {}
  const input = finiteMetric(usage.input)
  const output = finiteMetric(usage.output)
  const cacheRead = finiteMetric(usage.cacheRead)
  const cacheWrite = finiteMetric(usage.cacheWrite)
  const reasoning = finiteMetric(usage.reasoning)
  const total = finiteMetric(usage.totalTokens) || input + output + cacheRead + cacheWrite
  return {
    input,
    output,
    cacheRead,
    cacheWrite,
    reasoning,
    total,
    costUsd: finiteMetric(cost.total)
  }
}

export function addTokenUsage(left: TokenUsage, right: TokenUsage): TokenUsage {
  return {
    input: left.input + right.input,
    output: left.output + right.output,
    cacheRead: left.cacheRead + right.cacheRead,
    cacheWrite: left.cacheWrite + right.cacheWrite,
    reasoning: left.reasoning + right.reasoning,
    total: left.total + right.total,
    costUsd: left.costUsd + right.costUsd
  }
}

/** One-line labels only. Stop at the preview boundary without splitting a scalar
 * or normalizing the rest of a large message. */
export function promptPreview(message: string, limit = 160, ellipsis = true): string {
  let label = '', space = false
  for (const point of message) {
    if (/\s/u.test(point)) { space = label.length > 0; continue }
    if (label.length + Number(space) + point.length > limit) {
      if (!ellipsis) return label
      return label.slice(0, limit - 1).replace(/[\uD800-\uDBFF]$/, '').trimEnd() + '…'
    }
    if (space) label += ' '
    label += point
    space = false
  }
  return label
}
