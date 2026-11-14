/** Pure legacy layout schema/conversion. No storage, DOM, or Node dependency. */
export const DOCK_PANELS = ['projects', 'chat', 'review', 'terminal', 'gitCommitTree'] as const
const LEGACY_PANELS = ['projects', 'chat', 'review', 'terminal'] as const
export type DockPanel = typeof DOCK_PANELS[number]
export type DockNode = { type: 'panel'; panel: DockPanel } | {
  type: 'split'; axis: 'x' | 'y'; ratio: number; first: DockNode; second: DockNode
}
export interface DockLayout { version: 3; root: DockNode }
export const leaf = (panel: DockPanel): DockNode => ({ type: 'panel', panel })
export const split = (axis: 'x' | 'y', ratio: number, first: DockNode, second: DockNode): DockNode => ({ type: 'split', axis, ratio, first, second })
export const clampRatio = (value: number) => Math.max(0.08, Math.min(0.92, value))
/** Add optional panels inside the chat leaf so hiding them preserves every old split. */
function insertChatPanel(node: DockNode, panel: 'gitCommitTree'): DockNode {
  if (node.type === 'panel') return node.panel === 'chat' ? split('y', 0.6, node, leaf(panel)) : node
  return { ...node, first: insertChatPanel(node.first, panel), second: insertChatPanel(node.second, panel) }
}

export function defaultDockLayout(): DockLayout {
  return { version: 3, root: split('x', 0.2, leaf('projects'),
    split('x', 0.68, split('y', 0.7, split('y', 0.6, leaf('chat'), leaf('gitCommitTree')), leaf('terminal')), leaf('review'))) }
}

export function normalizeDockLayout(value: unknown): DockLayout {
  const invalid = (): never => { throw new Error('布局数据无效，原缓存已保留') }
  if (!value || typeof value !== 'object' || Array.isArray(value)) return invalid()
  const input = value as Record<string, unknown>
  if (input.version === 2 || input.version === 3) {
    type LegacyNode = { type: 'panel'; panel: DockPanel | 'browser' } | {
      type: 'split'; axis: 'x' | 'y'; ratio: number; first: LegacyNode; second: LegacyNode
    }
    const allowed: readonly string[] = input.version === 2 ? [...DOCK_PANELS, 'browser'] : DOCK_PANELS
    const seen = new Set<string>()
    const parse = (raw: unknown, depth: number): LegacyNode => {
      if (!raw || typeof raw !== 'object' || Array.isArray(raw) || depth > allowed.length - 1) return invalid()
      const node = raw as Record<string, unknown>
      if (node.type === 'panel') {
        if (typeof node.panel !== 'string' || !allowed.includes(node.panel) || seen.has(node.panel)) return invalid()
        seen.add(node.panel)
        return { type: 'panel', panel: node.panel as DockPanel | 'browser' }
      }
      if (node.type !== 'split' || !['x', 'y'].includes(node.axis as string)
        || typeof node.ratio !== 'number' || !Number.isFinite(node.ratio) || node.ratio < 0.08 || node.ratio > 0.92) return invalid()
      return { type: 'split', axis: node.axis as 'x' | 'y', ratio: node.ratio,
        first: parse(node.first, depth + 1), second: parse(node.second, depth + 1) }
    }
    // Validate the entire old tree before pruning: even a removed branch must be valid.
    const parsed = parse(input.root, 0)
    if (!LEGACY_PANELS.every((panel) => seen.has(panel)) || (input.version === 3 && !seen.has('gitCommitTree'))) return invalid()
    const prune = (node: LegacyNode): DockNode | null => {
      if (node.type === 'panel') return node.panel === 'browser' ? null : leaf(node.panel)
      const first = prune(node.first), second = prune(node.second)
      return first && second ? split(node.axis, node.ratio, first, second) : first ?? second
    }
    let root = prune(parsed)!
    if (!seen.has('gitCommitTree')) root = insertChatPanel(root, 'gitCommitTree')
    const migrated: DockLayout = { version: 3, root }
    return input.version === 2 ? normalizeDockLayout(migrated) : migrated
  }
  // Preserve the established v1 pixel-to-ratio conversion; raw input is backed up separately.
  if (input.version !== undefined && input.version !== 1) return invalid()
  const slots = input.slots as Record<string, unknown> | undefined
  const names = ['left', 'center', 'right', 'bottom']
  if (!slots || typeof slots !== 'object' || Array.isArray(slots) || Object.keys(slots).length !== LEGACY_PANELS.length
    || !LEGACY_PANELS.every((panel) => names.includes(slots[panel] as string))
    || new Set(LEGACY_PANELS.map((panel) => slots[panel])).size !== LEGACY_PANELS.length) return invalid()
  const at = (slot: string) => leaf(LEGACY_PANELS.find((panel) => slots[panel] === slot)!)
  const size = (key: string, otherwise: number) => {
    const value = input[key]
    if (value === undefined) return otherwise
    if (typeof value !== 'number' || !Number.isFinite(value) || value <= 0) return invalid()
    return Math.max(160, Math.min(900, value))
  }
  const left = Math.min(0.4, size('left', 240) / 1280)
  const right = Math.min(0.4, size('right', 420) / 1280)
  return normalizeDockLayout({ version: 3, root: insertChatPanel(split('y', clampRatio(1 - Math.min(0.7, size('bottom', 260) / 800)),
    split('x', left, at('left'), split('x', clampRatio(1 - right / (1 - left)), at('center'), at('right'))), at('bottom')), 'gitCommitTree') })
}
