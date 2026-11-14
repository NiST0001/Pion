import { DOCK_PANELS, defaultDockLayout, normalizeDockLayout, leaf, split, clampRatio } from '../../../shared/native-layout-migration'
import type { DockLayout, DockNode, DockPanel } from '../../../shared/native-layout-migration'
export { DOCK_PANELS, defaultDockLayout, normalizeDockLayout }
export type { DockLayout, DockNode, DockPanel }
export const DOCK_LABELS: Record<DockPanel, string> = { projects: '项目', chat: '会话', review: '审查', terminal: '终端', gitCommitTree: '提交图' }
export const DOCK_EDGES = ['left', 'right', 'top', 'bottom', 'center'] as const
export type DockEdge = typeof DOCK_EDGES[number]
export const DOCK_EDGE_LABELS: Record<DockEdge, string> = { left: '左侧', right: '右侧', top: '上方', bottom: '下方', center: '交换位置' }
export interface DockRect { x: number; y: number; width: number; height: number }
export interface DockDivider { path: string; axis: 'x' | 'y'; ratio: number; rect: DockRect }
export const DOCK_STORAGE_KEY = 'pion:dock-layout-v3'
export const DOCK_VISIBILITY_STORAGE_KEY = 'pion:dock-visibility-v1'

export function defaultDockVisibility(): Record<DockPanel, boolean> {
  return { projects: true, chat: true, review: true, terminal: false, gitCommitTree: false }
}

export function readDockVisibility(): Record<DockPanel, boolean> {
  const visibility = defaultDockVisibility()
  try {
    const value: unknown = JSON.parse(localStorage.getItem(DOCK_VISIBILITY_STORAGE_KEY) ?? 'null')
    if (value && typeof value === 'object' && !Array.isArray(value)) {
      for (const panel of DOCK_PANELS) {
        const flag = (value as Record<string, unknown>)[panel]
        if (panel !== 'chat' && typeof flag === 'boolean') visibility[panel] = flag
      }
    }
  } catch { /* keep defaults without replacing unreadable storage */ }
  return visibility
}

const LEGACY_KEY = 'pion:dock-layout-v1'

export function readDockLayout(): DockLayout {
  try {
    const value = localStorage.getItem(DOCK_STORAGE_KEY) ?? localStorage.getItem('pion:dock-layout-v2') ?? localStorage.getItem(LEGACY_KEY)
    return normalizeDockLayout(JSON.parse(value ?? 'null'))
  } catch { return defaultDockLayout() }
}

export function moveDockPanel(layout: DockLayout, panel: DockPanel, target: DockPanel, edge: DockEdge): DockLayout {
  if (panel === target) return layout
  if (edge === 'center') {
    const swap = (node: DockNode): DockNode => node.type === 'panel'
      ? leaf(node.panel === panel ? target : node.panel === target ? panel : node.panel)
      : { ...node, first: swap(node.first), second: swap(node.second) }
    return { version: 3, root: swap(layout.root) }
  }
  const remove = (node: DockNode): DockNode | null => {
    if (node.type === 'panel') return node.panel === panel ? null : node
    const first = remove(node.first), second = remove(node.second)
    return first && second ? { ...node, first, second } : first ?? second
  }
  const insert = (node: DockNode): DockNode => {
    if (node.type === 'panel') {
      if (node.panel !== target) return node
      const before = edge === 'left' || edge === 'top'
      return split(edge === 'left' || edge === 'right' ? 'x' : 'y', 0.5, before ? leaf(panel) : node, before ? node : leaf(panel))
    }
    return { ...node, first: insert(node.first), second: insert(node.second) }
  }
  return { version: 3, root: insert(remove(layout.root)!) }
}

export function resizeDockSplit(layout: DockLayout, path: string, ratio: number): DockLayout {
  if (!Number.isFinite(ratio) || /[^01]/.test(path)) return layout
  const nextRatio = clampRatio(ratio)
  const visit = (node: DockNode, depth: number): DockNode => {
    if (node.type === 'panel') return node
    if (depth === path.length) return node.ratio === nextRatio ? node : { ...node, ratio: nextRatio }
    const child = path[depth] === '0' ? 'first' : 'second'
    const next = visit(node[child], depth + 1)
    return next === node[child] ? node : { ...node, [child]: next }
  }
  const root = visit(layout.root, 0)
  return root === layout.root ? layout : { version: 3, root }
}

/** Project a split tree to rectangles. React renders panels in a fixed sibling
 * order; nesting changes geometry only, never component identity or PTY state. */
export function measureDockLayout(layout: DockLayout, visible: Record<DockPanel, boolean>) {
  const panels: Partial<Record<DockPanel, DockRect>> = {}
  const dividers: DockDivider[] = []
  const hasVisible = (node: DockNode): boolean => node.type === 'panel' ? visible[node.panel] : hasVisible(node.first) || hasVisible(node.second)
  const visit = (node: DockNode, rect: DockRect, path: string) => {
    if (node.type === 'panel') { if (visible[node.panel]) panels[node.panel] = rect; return }
    const first = hasVisible(node.first), second = hasVisible(node.second)
    if (!first && !second) return
    if (!first || !second) { visit(first ? node.first : node.second, rect, path + (first ? '0' : '1')); return }
    dividers.push({ path, axis: node.axis, ratio: node.ratio, rect })
    if (node.axis === 'x') {
      visit(node.first, { ...rect, width: rect.width * node.ratio }, path + '0')
      visit(node.second, { ...rect, x: rect.x + rect.width * node.ratio, width: rect.width * (1 - node.ratio) }, path + '1')
    } else {
      visit(node.first, { ...rect, height: rect.height * node.ratio }, path + '0')
      visit(node.second, { ...rect, y: rect.y + rect.height * node.ratio, height: rect.height * (1 - node.ratio) }, path + '1')
    }
  }
  visit(layout.root, { x: 0, y: 0, width: 1, height: 1 }, '')
  return { panels, dividers }
}

/** Prefer the nearest edge in normalized coordinates; the center swaps. */
export function dockEdgeAt(x: number, y: number): DockEdge {
  const distances: Array<[DockEdge, number]> = [['left', x], ['right', 1 - x], ['top', y], ['bottom', 1 - y]]
  const nearest = distances.reduce((best, item) => item[1] < best[1] ? item : best)
  return nearest[1] <= 0.26 ? nearest[0] : 'center'
}
