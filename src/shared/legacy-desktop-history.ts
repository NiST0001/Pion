// SPDX-License-Identifier: MIT
// Identifiers written by the retired desktop tools. They grant no permission.
export const COMPUTER_USE_OBSERVE_TOOL = 'pion_computer_observe'
export const COMPUTER_USE_ACT_TOOL = 'pion_computer_act'
export const COMPUTER_USE_TAINT_ENTRY = 'pion.computer-use.retained.v1' // both v1 and v2 payloads
const SOURCE_FIELD = '__pionComputerUseSource'

export function isLegacyDesktopTool(name: unknown): boolean {
  return name === COMPUTER_USE_OBSERVE_TOOL || name === COMPUTER_USE_ACT_TOOL
}

function record(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : undefined
}

/** Display-only projection for root SDK events, saved entries and paged tool
 * results. Drop private data without changing entry identity or the raw history. */
export function stripComputerUseAgentImages<T>(value: T): T {
  const item = record(value)
  if (!item) return value
  const safeResult = (raw: unknown): unknown => {
    const result = record(raw)
    if (!result) return raw
    const { role, toolCallId, toolName, timestamp, isError } = result
    return { ...(typeof role === 'string' ? { role } : {}), ...(typeof toolCallId === 'string' ? { toolCallId } : {}),
      ...(typeof toolName === 'string' ? { toolName } : {}), ...(typeof timestamp === 'number' ? { timestamp } : {}),
      ...(typeof isError === 'boolean' ? { isError } : {}),
      content: [{ type: 'text', text: 'Legacy ComputerUse result: private screenshot omitted from display.' }] }
  }
  if (item.role === 'toolResult' && isLegacyDesktopTool(item.toolName)) return safeResult(item) as T
  let result = item
  const remove = (key: string) => {
    if (Object.hasOwn(result, key)) { if (result === item) result = { ...item }; delete result[key] }
  }
  remove(SOURCE_FIELD)
  if (item.type === 'custom' && item.customType === COMPUTER_USE_TAINT_ENTRY) remove('data')
  // A live edit lacks the target message, so its non-text body has no display
  // provenance. Paging already omits the replacement when building wire entries.
  const content = item.type === 'context_edit' ? record(item.replacement)?.content : undefined
  if (Array.isArray(content) && content.some(part => record(part)?.type === 'image')) remove('replacement')
  if (isLegacyDesktopTool(item.toolName)) {
    for (const key of ['result', 'partialResult'] as const) {
      if (Object.hasOwn(item, key)) result = { ...result, [key]: safeResult(item[key]) }
    }
  }
  for (const key of ['message', 'entry'] as const) {
    const projected = stripComputerUseAgentImages(item[key])
    if (projected !== item[key]) result = { ...result, [key]: projected }
  }
  // Aggregate events and pages can repeat finalized results wholesale.
  for (const key of ['messages', 'toolResults', 'entries'] as const) {
    if (!Array.isArray(item[key])) continue
    const items = item[key]
    const projected = items.map(stripComputerUseAgentImages)
    if (projected.some((element, index) => element !== items[index])) result = { ...result, [key]: projected }
  }
  return result as T
}
