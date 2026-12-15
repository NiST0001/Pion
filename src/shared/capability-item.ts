import { SUBAGENT_CAPABILITY_ID } from './capabilities'
import type { CapabilityItem } from './capability-settings'

function text(value: unknown): value is string {
  return typeof value === 'string'
}

/** Pure public-metadata whitelist. Callers still authenticate runtime/source
 * receipts and choose whether an invalid entry is skipped or rejects the batch.
 */
export function parseCapabilityItem(value: unknown): CapabilityItem | undefined {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return undefined
  const item = value as Record<string, unknown>
  if (!text(item.id) || !text(item.name) || !text(item.label)
    || !text(item.description) || typeof item.enabled !== 'boolean' || typeof item.available !== 'boolean'
    || typeof item.origin !== 'string' || !['pi', 'pion', 'user', 'project', 'extension', 'mcp'].includes(item.origin)
    || typeof item.kind !== 'string' || !['tool', 'subagent', 'mcp', 'skill', 'extension'].includes(item.kind)
    || (item.unavailableReason !== undefined && !text(item.unavailableReason))) return undefined
  const kind = item.kind as CapabilityItem['kind']
  if ((kind === 'tool' || kind === 'subagent')
    ? item.id !== `tool:${item.name}`
      || (kind === 'subagent') !== (item.id === SUBAGENT_CAPABILITY_ID)
    : !new RegExp(`^${kind}:[a-f0-9]{64}$`).test(item.id)) return undefined
  return {
    id: item.id, kind, name: item.name, label: item.label, description: item.description,
    origin: item.origin as CapabilityItem['origin'], enabled: item.enabled, available: item.available,
    ...(item.unavailableReason !== undefined ? { unavailableReason: item.unavailableReason as string } : {})
  }
}
