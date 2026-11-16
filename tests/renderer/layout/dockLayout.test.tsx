// @vitest-environment jsdom
import '@testing-library/jest-dom/vitest'
import { useEffect } from 'react'
import { act, cleanup, fireEvent, render, renderHook, screen } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { DOCK_PANELS, DOCK_LABELS, DOCK_EDGES, DOCK_STORAGE_KEY, defaultDockLayout, dockEdgeAt,
  measureDockLayout, moveDockPanel, normalizeDockLayout, readDockLayout, resizeDockSplit } from '../../../src/renderer/src/utils/dockLayout'
import { useDockLayout } from '../../../src/renderer/src/hooks/useDockLayout'
import { DockHeader } from '../../../src/renderer/src/features/chrome/DockHeader'
import type { DockNode, DockPanel } from '../../../src/renderer/src/utils/dockLayout'

const visible: Record<DockPanel, boolean> = { projects: true, chat: true, review: true, terminal: true, gitCommitTree: false }
const allVisible = { ...visible, gitCommitTree: true }
const panel = (name: string) => ({ type: 'panel', panel: name })
const split = (axis: string, ratio: number, first: unknown, second: unknown) => ({ type: 'split', axis, ratio, first, second })
const oldRoot = split('x', 0.2, panel('projects'), split('x', 0.68,
  split('y', 0.7, panel('chat'), panel('terminal')), panel('review')))
const leaves = (node: DockNode): DockPanel[] => node.type === 'panel' ? [node.panel] : [...leaves(node.first), ...leaves(node.second)]
const legacySlots = { projects: 'right', chat: 'center', review: 'left', terminal: 'bottom' }
beforeEach(() => localStorage.clear())
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers() })

it('keeps five unique native panels across edge moves and swaps', () => {
  let layout = defaultDockLayout()
  expect(DOCK_STORAGE_KEY).toBe('pion:dock-layout-v3')
  expect(DOCK_PANELS).not.toContain('browser')
  expect(DOCK_LABELS.gitCommitTree).toBe('提交图')
  for (const source of DOCK_PANELS) for (const target of DOCK_PANELS) for (const edge of DOCK_EDGES) {
    layout = moveDockPanel(layout, source, target, edge)
    expect(leaves(layout.root).sort()).toEqual([...DOCK_PANELS].sort())
    expect(normalizeDockLayout(layout)).toEqual(layout)
    const rects = Object.values(measureDockLayout(layout, allVisible).panels)
    expect(rects).toHaveLength(5)
    expect(rects.reduce((area, rect) => area + rect.width * rect.height, 0)).toBeCloseTo(1)
  }
})

it('migrates versioned and unversioned four-slot records and remains idempotent', () => {
  for (const version of [undefined, 1]) {
    const migrated = normalizeDockLayout({ version, slots: legacySlots, left: 240, right: 420, bottom: 260 })
    expect(migrated.version).toBe(3)
    expect(leaves(migrated.root).sort()).toEqual([...DOCK_PANELS].sort())
    const rects = measureDockLayout(migrated, visible).panels
    expect(rects.review!.x).toBe(0)
    expect(rects.projects!.x).toBeGreaterThan(rects.chat!.x)
    expect(rects.terminal!.width).toBe(1)
    expect(normalizeDockLayout(migrated)).toEqual(migrated)
  }
})

it('validates v2 then prunes browser at any branch, preserving surviving order and ratios', () => {
  const expected = normalizeDockLayout({ version: 2, root: oldRoot })
  for (const root of [split('y', 0.31, panel('browser'), oldRoot), split('x', 0.73, oldRoot, panel('browser')),
    split('x', 0.2, panel('projects'), split('x', 0.68,
      split('y', 0.7, split('x', 0.41, panel('chat'), panel('browser')), panel('terminal')), panel('review')))]) {
    const migrated = normalizeDockLayout({ version: 2, root })
    expect(migrated).toEqual(expected)
    expect(normalizeDockLayout(migrated)).toEqual(migrated)
  }
  expect(expected).toEqual(defaultDockLayout())
  // Existing commit-tree position survives; only the browser split collapses.
  const current = moveDockPanel(expected, 'gitCommitTree', 'projects', 'top')
  expect(normalizeDockLayout({ version: 2, root: split('x', 0.41, panel('browser'), current.root) })).toEqual(current)
})

it('rejects invalid old trees before pruning, and rejects browser in current v3', () => {
  const bad = [
    { version: 2, root: split('x', 0, panel('browser'), oldRoot) },
    { version: 2, root: split('x', 1.1, panel('browser'), oldRoot) },
    { version: 2, root: split('x', NaN, panel('browser'), oldRoot) },
    { version: 2, root: split('x', 0.5, panel('browser'), split('x', 0.4, panel('browser'), oldRoot)) },
    { version: 2, root: split('x', 0.5, panel('unknown'), oldRoot) },
    { version: 2, root: split('x', 0.5, panel('chat'), panel('projects')) },
    { version: 3, root: split('x', 0.5, panel('browser'), defaultDockLayout().root) },
    { version: 3, root: oldRoot }, { version: 9, root: oldRoot },
    { version: 1, slots: { ...legacySlots, review: 'right' } },
    { version: 1, slots: legacySlots, left: -1 }
  ]
  for (const value of bad) expect(() => normalizeDockLayout(value)).toThrow()
})

it.each(['pion:dock-layout-v1', 'pion:dock-layout-v2', DOCK_STORAGE_KEY])('preserves unreadable %s and never rewrites during read', (key) => {
  const raw = '{broken'
  localStorage.setItem(key, raw)
  const write = vi.spyOn(Storage.prototype, 'setItem')
  expect(readDockLayout()).toEqual(defaultDockLayout())
  expect(localStorage.getItem(key)).toBe(raw)
  expect(write).not.toHaveBeenCalled()
})

it('reads legacy keys repeatedly without creating v3 and writes v3 only after a user move', () => {
  const raw = JSON.stringify({ version: 2, root: split('y', 0.31, panel('browser'), oldRoot) })
  localStorage.setItem('pion:dock-layout-v2', raw)
  const write = vi.spyOn(Storage.prototype, 'setItem')
  const first = readDockLayout()
  expect(readDockLayout()).toEqual(first)
  const hook = renderHook(() => useDockLayout(visible))
  expect(write).not.toHaveBeenCalled()
  act(() => hook.result.current.movePanel('terminal', 'review', 'right'))
  hook.unmount()
  expect(JSON.parse(localStorage.getItem(DOCK_STORAGE_KEY)!)).toEqual(moveDockPanel(first, 'terminal', 'review', 'right'))
  expect(localStorage.getItem('pion:dock-layout-v2')).toBe(raw)
})

it('offers only native panel menu targets and keeps content mounted across moves and restoration', () => {
  const mounted = vi.fn()
  function Content() { useEffect(() => { mounted() }, []); return <input aria-label="draft" defaultValue="retained draft" /> }
  function Workspace() {
    const dock = useDockLayout(allVisible)
    return <div ref={dock.rootRef}>{DOCK_PANELS.map((name) => <div key={name} {...dock.panelProps(name)}>
      <DockHeader panel={name} targets={[...DOCK_PANELS]} onMove={(target, edge) => dock.movePanel(name, target, edge)} dragProps={dock.dragProps(name)} />
      {name === 'chat' && <Content />}
    </div>)}</div>
  }
  const view = render(<Workspace />)
  const nodes = DOCK_PANELS.map((name) => view.container.querySelector(`[data-dock-panel="${name}"]`))
  expect(nodes).toHaveLength(5)
  fireEvent.click(screen.getByRole('button', { name: '终端布局' }))
  expect(screen.getByRole('dialog')).not.toHaveTextContent('浏览器')
  fireEvent.click(screen.getByRole('button', { name: '放到审查右侧' }))
  fireEvent.click(screen.getByRole('button', { name: '提交图布局' }))
  fireEvent.click(screen.getByRole('button', { name: '放到会话下方' }))
  DOCK_PANELS.forEach((name, index) => expect(view.container.querySelector(`[data-dock-panel="${name}"]`)).toBe(nodes[index]))
  expect(mounted).toHaveBeenCalledTimes(1)
  expect(screen.getByLabelText('draft')).toHaveValue('retained draft')
  const expected = view.container.querySelector('[data-dock-panel="gitCommitTree"]')!.getAttribute('style')
  view.unmount()
  const reopened = render(<Workspace />)
  expect(reopened.container.querySelector('[data-dock-panel="gitCommitTree"]')!.getAttribute('style')).toBe(expected)
})

it('resizes splits and collapses hidden projections without changing the tree', () => {
  const layout = resizeDockSplit(defaultDockLayout(), '10', 0.3)
  expect(measureDockLayout(layout, visible).panels.chat!.height).toBeCloseTo(0.3)
  const hidden = measureDockLayout(layout, { ...visible, terminal: false })
  expect(hidden.panels.chat!.height).toBe(1)
  expect(measureDockLayout(layout, visible).panels.chat!.height).toBeCloseTo(0.3)
  expect(measureDockLayout(layout, { projects: false, chat: true, review: false, terminal: false, gitCommitTree: false }).dividers).toEqual([])
})

it('maps four edges and center and persists keyboard resize only after explicit input', () => {
  expect([[0.05, 0.5], [0.95, 0.5], [0.5, 0.05], [0.5, 0.95], [0.5, 0.5]].map(([x, y]) => dockEdgeAt(x, y)))
    .toEqual(['left', 'right', 'top', 'bottom', 'center'])
  vi.useFakeTimers()
  const hook = renderHook(() => useDockLayout(visible))
  expect(localStorage.getItem(DOCK_STORAGE_KEY)).toBeNull()
  act(() => hook.result.current.dividerProps(hook.result.current.dividers[0]).onKeyDown({ key: 'ArrowRight', preventDefault: vi.fn() } as never))
  act(() => vi.advanceTimersByTime(250))
  expect(readDockLayout()).toEqual(resizeDockSplit(defaultDockLayout(), '', 0.23))
})
