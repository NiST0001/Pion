import { describe, expect, it, vi } from 'vitest'
import type { Usage } from '@earendil-works/pi-ai'
import type { RunToolTiming, TokenUsage } from '../../../src/shared/operations'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import type { BridgeRuntime } from '../../../src/main/agent/agent-bridge/runtime'
import { SUBAGENT_SESSION_WIDGET_KEY } from '../../../src/shared/subagent-sessions'
import type { BackendRecord } from '../../../src/main/agent/types'
import { applyBackendEvent } from '../../../src/main/agent/backend-events'
import type { ToolReceiptArchive } from '../../../src/main/agent/tool-receipt-archive'

function setup() {
  const backend = { key: 'a', startPromise: Promise.resolve(), client: {
    getState: vi.fn(async () => ({ sessionId: 'a' })),
    getCommands: vi.fn(async () => [{ name: 'pion-subagents' }]),
    prompt: vi.fn(async () => 'handled' as const)
  } } as unknown as BackendRecord
  const push = vi.fn(async () => {})
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    activeKey: 'a', win: { webContents: { id: 1 } }, desiredModes: new Map(),
    backendPool: { get: (key: string) => key === backend.key ? backend : undefined },
    getActiveBackend: () => backend, pushSessionInfo: push, clearSubagentPermissions: vi.fn()
  }) as BridgeRuntime
  return { backend, bridge, push }
}

it('rejects foreign windows, stale sessions and unsupported runtimes without sending a prompt', async () => {
  const h = setup()
  await expect(h.bridge.setSubagentsMode(true, 'a', 2)).rejects.toThrow('主窗口')
  await expect(h.bridge.setSubagentsMode(true, 'old', 1)).rejects.toThrow('会话已切换')
  vi.mocked(h.backend.client.getCommands).mockResolvedValue([])
  await expect(h.bridge.setSubagentsMode(true, 'a', 1)).rejects.toThrow('不支持')
  expect(h.backend.client.prompt).not.toHaveBeenCalled()
})

it('rejects an owner switch during state loading and serializes toggle requests', async () => {
  const h = setup()
  let release!: () => void
  h.backend.startPromise = new Promise<void>((resolve) => { release = resolve })
  const first = h.bridge.setSubagentsMode(true, 'a', 1)
  await expect(h.bridge.setSubagentsMode(false, 'a', 1)).rejects.toThrow('正在切换')
  Object.assign(h.bridge, { activeKey: 'b' })
  release()
  await expect(first).rejects.toThrow('会话已切换')
  expect(h.backend.client.prompt).not.toHaveBeenCalled()
  expect(h.backend.subagentsModePending).toBe(false)
})

it('toggles subagents on the running build session through turn changes and keeps Plan restricted', async () => {
  const h = setup()
  h.backend.busy = true
  const state = await h.backend.client.getState()
  vi.mocked(h.backend.client.getState).mockImplementation(async () => {
    h.bridge.dispatchLifecycle(h.backend).generation++
    return { ...state, isStreaming: true }
  })
  await h.bridge.setSubagentsMode(true, 'a', 1)
  expect(h.backend.subagentsEnabled).toBe(true)
  await h.bridge.setSubagentsMode(false, 'a', 1)
  expect(h.backend.subagentsEnabled).toBe(false)
  h.bridge.desiredModes.set('a', 'plan')
  await expect(h.bridge.setSubagentsMode(true, 'a', 1)).rejects.toThrow('计划模式')
  expect(vi.mocked(h.backend.client.prompt).mock.calls).toEqual([['/pion-subagents on'], ['/pion-subagents off']])
  expect(h.backend.busy).toBe(true)
})

it('sets only the captured backend and does not refresh a different active session', async () => {
  const h = setup()
  vi.mocked(h.backend.client.prompt).mockImplementation(async () => { Object.assign(h.bridge, { activeKey: 'b' }); return 'handled' })
  await h.bridge.setSubagentsMode(true, 'a', 1)
  expect(h.backend.subagentsEnabled).toBe(true)
  expect(h.push).not.toHaveBeenCalled()
})

function taskHistoryFixture(branch: readonly { id?: string }[]) {
  const getBranch = vi.fn(() => [...branch])
  const appendEntry = vi.fn()
  const manager = { getBranch, appendEntry, getLeafId: () => branch.at(-1)?.id ?? null, getEntryCount: () => branch.length }
  const resolveListedSessionSource = vi.fn(async (path: string) => ({ path, manager }))
  const bridge = Object.assign(Object.create(AgentBridge.prototype), { resolveListedSessionSource }) as AgentBridge
  return { bridge, getBranch, appendEntry, resolveListedSessionSource }
}

it('archives nested task commits in their user turn without inventing duplicate tool rows', async () => {
  const task = { id: 1, subject: 'Nested plan', status: 'completed' }
  const branch = [
    { type: 'message', id: 'user', timestamp: '2026-01-01', message: { role: 'user', content: 'Make a plan' } },
    { type: 'custom', id: 'commit', customType: 'pion-task-state', data: { native: 'pion', tasks: [task], nextId: 2 } },
    { type: 'message', id: 'legacy-result', message: { role: 'toolResult', toolName: 'oneiron_task', details: { tasks: [task] } } }
  ]
  const { bridge } = taskHistoryFixture(branch)
  const history = await bridge.getSessionTaskHistory('/project/session.jsonl')
  expect(history).toHaveLength(1)
  expect(history[0]).toMatchObject({ entryId: 'user', prompt: 'Make a plan', tasks: [{ id: 1, title: 'Nested plan', status: 'completed' }] })
})

it('archives explicit goal identities across turns alongside legacy plans, using only the selected branch', async () => {
  const planA = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa'
  const planB = 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb'
  const task = (subject: string, status: string, id = 1) => ({ id, subject, status })
  const user = (id: string, content: string) => ({ type: 'message', id, timestamp: '2026-01-01', message: { role: 'user', content } })
  const commit = (id: string, details: Record<string, unknown>) => ({ type: 'custom', id, customType: 'pion-task-state', data: { native: 'pion', ...details } })
  const tool = (id: string, details: Record<string, unknown>, toolName = 'oneiron_task') => ({
    type: 'message', id, message: { role: 'toolResult', toolName, details }
  })
  const first = { planId: planA, planStart: true, completed: false, tasks: [task('First goal', 'pending')], nextId: 2 }
  const complete = { planId: planA, completed: true, tasks: [task('First goal', 'completed')], nextId: 2 }
  const second = { planId: planB, planStart: true, completed: false,
    tasks: [task('Second goal', 'completed'), task('Await permission', 'pending', 2)], nextId: 3 }
  const branch = Object.freeze([
    user('legacy-user', 'Legacy goal'),
    tool('legacy-result', { tasks: [task('Legacy goal', 'completed')] }, 'todo'),
    user('first-user', 'First native goal'), commit('first-commit', first), tool('first-result', first),
    user('question', 'An unrelated question'),
    user('finish-user', 'Finish first goal'), commit('complete-commit', complete), tool('complete-result', complete),
    user('reopen-user', 'Correction to first goal'),
    commit('reopen-commit', { ...complete, completed: false, tasks: [task('First goal', 'in_progress')] }),
    commit('recomplete', complete),
    // A second goal can begin in this same user turn, with task #1 again.
    commit('new-goal', second), tool('new-goal-result', second),
    commit('clear', { tasks: [], nextId: 1, completed: false }),
    tool('failed-clear', { tasks: [] }, 'other'),
    user('final-question', 'Question without new tasks')
  ])
  const original = JSON.stringify(branch)
  const { bridge, getBranch, appendEntry, resolveListedSessionSource } = taskHistoryFixture(branch)
  const history = await bridge.getSessionTaskHistory('/project/selected.jsonl')
  expect(resolveListedSessionSource).toHaveBeenCalledWith('/project/selected.jsonl')
  expect(history).toHaveLength(3)
  expect(history[0]).toMatchObject({ entryId: 'legacy-user', ordinal: 1, tasks: [{ id: 1, title: 'Legacy goal', status: 'completed' }] })
  expect(history[1]).toMatchObject({ entryId: 'first-user', ordinal: 2, prompt: 'First native goal', tasks: [{ id: 1, title: 'First goal', status: 'completed' }] })
  expect(history[2]).toMatchObject({ entryId: 'reopen-user', ordinal: 5, tasks: [
    { id: 1, title: 'Second goal', status: 'completed' }, { id: 2, title: 'Await permission', status: 'pending' }
  ] })
  expect(new Set(history.map((run) => run.key)).size).toBe(3)
  expect(getBranch).toHaveBeenCalledTimes(1)
  expect(appendEntry).not.toHaveBeenCalled()
  expect(JSON.stringify(branch)).toBe(original)
})

it('uses the same task snapshot validation for custom and final tool messages', async () => {
  const branch = [
    { type: 'message', id: 'user', message: { role: 'user', content: 'Legacy fallback' } },
    { type: 'custom', customType: 'pion-task-state', data: {
      native: 'pion', planId: 'invalid', completed: 'false', tasks: [{ id: 1, subject: 'Keep', status: 'pending' }]
    } },
    { type: 'message', message: { role: 'toolResult', toolName: 'oneiron_task', isError: true, details: { tasks: [] } } },
    { type: 'message', message: { role: 'toolResult', toolName: 'oneiron_task', details: {
      tasks: [{ id: 1, subject: 'Keep', status: 'completed' }], nextId: 1
    } } },
    { type: 'message', message: { role: 'toolResult', toolName: 'todo', details: {
      tasks: [{ id: 1, subject: 'Keep', status: 'completed' }], nextId: 2
    } } }
  ]
  const { bridge } = taskHistoryFixture(branch)
  const history = await bridge.getSessionTaskHistory('/project/session.jsonl')
  expect(history).toHaveLength(1)
  expect(history[0]).toMatchObject({ key: 'user', tasks: [{ id: 1, title: 'Keep', status: 'completed' }] })
})

it('classifies a long final by its actual tail and requires real settlement', () => {
  const { backend } = setup()
  const content = Array.from({ length: 4097 }, () => ({ type: 'text' }))
  const end = { type: 'agent_end', messages: [{ role: 'assistant', stopReason: 'stop', content }] }
  const apply = (event: unknown) => applyBackendEvent(backend, event, new Map()).sessionCompleted
  expect(apply(end)).toBe(false)
  expect(apply({ type: 'agent_settled' })).toBe(true)
  for (const type of ['toolCall', 'unknown']) {
    content.push({ type })
    apply({ type: 'agent_start' })
    apply(end)
    expect(apply({ type: 'agent_settled' })).toBe(false)
    content.pop()
  }
})

it('mirrors direct command state events into their own backend', () => {
  const h = setup()
  applyBackendEvent(h.backend, { type: 'entry_appended', entry: { type: 'custom', customType: 'pion-subagents-state', data: { enabled: true } } }, new Map())
  expect(h.backend.subagentsEnabled).toBe(true)
})

it('adds child billing only once without changing parent context usage', () => {
  const h = billingHarness()
  const { run, bridge, backend } = h
  const event = { toolCallId: 'batch', toolName: 'oneiron_subagents', isError: false,
    result: { usage: { input: 4, output: 8, cacheRead: 0, cacheWrite: 0, totalTokens: 12, cost: { total: .2 } } } }
  bridge.trackBackendEvent(backend, event, 'tool_execution_start')
  bridge.trackBackendEvent(backend, event, 'tool_execution_end')
  bridge.trackBackendEvent(backend, event, 'tool_execution_end')
  expect(run.usage.total).toBe(12)
  expect(run.usage.costUsd).toBe(.2)
  expect(run.contextTokens).toBe(123)
  expect(run.contextPressure).toBe(.5)
})

// Standard SDK AgentToolResult.usage (also AssistantImages.usage), not a
// models-progress cost, image count, or a locally estimated price.
const nativeUsage: Usage = {
  input: 4, output: 8, cacheRead: 2, cacheWrite: 1, totalTokens: 15,
  cost: { input: .01, output: .02, cacheRead: .01, cacheWrite: .01, total: .05 }
}

function billingHarness() {
  const run = {
    tools: [] as RunToolTiming[],
    usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, reasoning: 0, total: 0, costUsd: 0 } as TokenUsage,
    usageBackendId: 'billing-backend',
    contextTokens: 123, contextPressure: .5, contextUsagePending: true,
    liveUsage: { input: 123, output: 1, cacheRead: 0, cacheWrite: 0, reasoning: 0, total: 124, costUsd: .01 }
  }
  let listener: (event: unknown) => void = () => undefined
  const backend = {
    key: 'billing', cwd: '/project', activeRunId: 'run', usageBackendId: 'billing-backend',
    sessionPath: '/project/session.jsonl', sidebarPublishedSessionPath: '/project/session.jsonl',
    client: { onEvent: (callback: typeof listener) => { listener = callback } }
  } as unknown as BackendRecord
  const pool = new Map([[backend.key, backend]])
  const runs = new Map([['run', run]])
  const update = vi.fn((id: string, mutate: (value: typeof run) => void) => {
    const source = runs.get(id)
    if (source) mutate(source)
  })
  const send = vi.fn()
  const clearSubagentPermissions = vi.fn()
  const recordUsageEntry = vi.fn()
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    activeKey: backend.key, backendPool: pool, desiredModes: new Map(),
    runStore: { update, get: (id: string) => runs.get(id), recordUsageEntry }, win: { webContents: { send } },
    clearSubagentPermissions, pushSessionInfo: vi.fn(), refreshSidebarSessions: vi.fn()
  }) as BridgeRuntime
  bridge.attachBackendEvents(backend)
  const emit = (type: string, fields: Record<string, unknown> = {}) => listener({ type, ...fields })
  return { bridge, backend, pool, run, runs, update, send, clearSubagentPermissions, recordUsageEntry, emit }
}

function recyclingHarness() {
  const h = billingHarness()
  const archived = new Set<string>()
  const key = (scope: string, id: string) => JSON.stringify([scope, id])
  const archive: ToolReceiptArchive = {
    has: (scope, id) => archived.has(key(scope, id)),
    remember: vi.fn((scope, ids) => { for (const id of ids) archived.add(key(scope, id)) }),
    forget: vi.fn(), close: vi.fn()
  }
  h.bridge.configureToolReceiptArchive(archive)
  return { ...h, archive, archived }
}

describe('completed native receipt recycling', () => {
  it('keeps new subagent sources usable after 1200 completed roots and rejects archived cross-run replays', () => {
    const h = recyclingHarness()
    for (let i = 0; i < 1200; i++) {
      const root = { toolCallId: `paid-${i}`, toolName: 'codemode' }
      h.emit('tool_execution_start', root)
      h.emit('tool_execution_end', { ...root, result: { usage: nativeUsage } })
    }
    expect(h.run.usage.total).toBe(1200 * 15)
    expect(h.backend.nativeToolReceipts!.size).toBeLessThan(512)
    expect(h.backend.nativeToolReceipts!.has('paid-0')).toBe(false)
    const next = { ...h.run, tools: [], usage: { ...h.run.usage, total: 0, costUsd: 0 },
      state: 'running', cwd: h.backend.cwd, sessionPath: h.backend.sessionPath }
    h.runs.set('next', next)
    h.backend.activeRunId = 'next'
    h.emit('tool_execution_start', { toolCallId: 'paid-0', toolName: 'codemode' })
    h.emit('tool_execution_end', { toolCallId: 'paid-0', toolName: 'codemode', result: { usage: nativeUsage } })
    expect(next.usage.total).toBe(0)
    expect(next.tools).toEqual([])
    h.emit('tool_execution_start', { toolCallId: 'fresh-batch', toolName: 'oneiron_subagents' })
    h.backend.subagentViewNonce = 'nonce'
    const consume = vi.spyOn(h.bridge.subagentSessions(), 'consume')
    h.emit('extension_ui_request', { method: 'setWidget', widgetKey: SUBAGENT_SESSION_WIDGET_KEY })
    const getSource = consume.mock.calls[0][2]
    const receipt = h.backend.nativeToolReceipts!.get('fresh-batch')
    expect(receipt).toMatchObject({ state: 'running', runId: 'next' })
    expect(getSource('fresh-batch')).toBe(receipt)
    expect(getSource('paid-0')).toBeUndefined()
  })

  it('recycles 800 completed nested leaves while retaining their running root and once-only usage', () => {
    const h = recyclingHarness()
    const root = { toolCallId: 'root', toolName: 'codemode' }
    h.emit('tool_execution_start', root)
    for (let i = 0; i < 800; i++) {
      const child = { toolCallId: `child-${i}`, toolName: 'oneiron_subagents', parentToolCallId: 'root' }
      h.emit('tool_execution_start', child)
      h.emit('tool_execution_end', { ...child, result: { usage: nativeUsage } })
    }
    expect(h.run.usage.total).toBe(800 * 15)
    expect(h.backend.nativeToolReceipts!.get('root')?.state).toBe('running')
    expect(h.backend.nativeToolReceipts!.size).toBeLessThan(512)
    const replay = { toolCallId: 'child-0', toolName: 'oneiron_subagents', parentToolCallId: 'root' }
    h.emit('tool_execution_start', replay)
    h.emit('tool_execution_end', { ...replay, result: { usage: nativeUsage } })
    h.emit('tool_execution_end', { ...root, result: { usage: nativeUsage } })
    expect(h.run.usage.total).toBe(801 * 15)
  })

  it('preserves receipts and deduplicates fresh usage in memory when archive publication fails', () => {
    const h = recyclingHarness()
    for (let i = 0; i < 384; i++) {
      const root = { toolCallId: `done-${i}`, toolName: 'read' }
      h.emit('tool_execution_start', root)
      h.emit('tool_execution_end', root)
    }
    const original = [...h.backend.nativeToolReceipts!]
    vi.mocked(h.archive.remember).mockImplementation(() => { throw new Error('index unavailable') })
    const log = vi.spyOn(console, 'error').mockImplementation(() => {})
    try {
      const root = { toolCallId: 'new', toolName: 'oneiron_subagents' }
      h.emit('tool_execution_start', root)
      expect([...h.backend.nativeToolReceipts!]).toEqual([...original, ['new', expect.objectContaining({ state: 'running' })]])
      for (let i = 0; i < 2; i++) {
        h.emit('tool_execution_end', { ...root, result: { usage: nativeUsage } })
        h.emit('tool_execution_start', root)
      }
      expect(h.run.usage.total).toBe(15)
      expect(h.archive.remember).toHaveBeenCalledTimes(1)
      expect(log).toHaveBeenCalledTimes(1)
    } finally { log.mockRestore() }
  })

  it('retains active sources beyond the former cap and reclaims only completed siblings', () => {
    const h = recyclingHarness()
    for (let i = 0; i < 512; i++) h.emit('tool_execution_start', { toolCallId: `busy-${i}`, toolName: 'read' })
    const root = { toolCallId: 'still-active', toolName: 'codemode' }
    h.emit('tool_execution_start', root)
    expect(h.backend.nativeToolReceipts!.size).toBe(513)
    for (let i = 0; i < 512; i++) h.emit('tool_execution_end', { toolCallId: `busy-${i}`, toolName: 'read' })
    h.emit('tool_execution_start', { toolCallId: 'fresh', toolName: 'read' })
    expect([...h.backend.nativeToolReceipts!.keys()]).toEqual(['still-active', 'fresh'])
    expect(h.archived.size).toBe(512)
    h.emit('tool_execution_start', { toolCallId: 'busy-0', toolName: 'read' })
    expect(h.backend.nativeToolReceipts!.has('busy-0')).toBe(false)
    h.emit('tool_execution_end', { ...root, result: { usage: nativeUsage } })
    expect(h.run.usage.total).toBe(15)
  })
})

describe('native root tool billing', () => {
  it.each(['codemode', 'oneiron_subagents'])('keeps charged %s failure usage, context and duplicate final timing', (toolName) => {
    const h = billingHarness()
    const context = { tokens: h.run.contextTokens, pressure: h.run.contextPressure,
      pending: h.run.contextUsagePending, live: h.run.liveUsage }
    h.emit('tool_execution_start', { toolCallId: 'root', toolName })
    h.emit('tool_execution_update', { toolCallId: 'root', toolName,
      partialResult: { usage: nativeUsage, details: { calls: [{ name: 'models.generateImages', cost: .05 }] } } })
    expect(h.run.usage.total).toBe(0)
    const result = { toolCallId: 'root', toolName, isError: true, result: { usage: nativeUsage } }
    h.emit('tool_execution_end', result)
    const timing = { ...h.run.tools[0] }
    // A later contradictory replay cannot overwrite the authoritative final.
    h.emit('tool_execution_end', { ...result, isError: false })
    expect(h.run.usage).toMatchObject({ input: 4, output: 8, cacheRead: 2, cacheWrite: 1, total: 15, costUsd: .05 })
    expect(h.run.tools).toEqual([timing])
    expect(timing).toMatchObject({ name: toolName, state: 'failed', isError: true })
    expect({ tokens: h.run.contextTokens, pressure: h.run.contextPressure,
      pending: h.run.contextUsagePending, live: h.run.liveUsage }).toEqual(context)
    // Tool billing never invents standalone SDK usage ledger entries.
    expect(h.recordUsageEntry).not.toHaveBeenCalled()
  })

  it('adds independent nested child and root model usage once without forwarding nested rows', () => {
    const h = billingHarness()
    h.emit('tool_execution_start', { toolCallId: 'root', toolName: 'codemode', parentToolCallId: '' })
    for (const toolName of ['models.classify', 'models.generateImages', 'oneiron_subagents', 'read']) {
      const nested = { toolCallId: `root/${toolName}`, parentToolCallId: 'root', toolName }
      h.emit('tool_execution_start', nested)
      h.emit('tool_execution_end', { ...nested, isError: false, result: { usage: nativeUsage } })
      // The tracking method also fails closed if called without the RPC path.
      h.bridge.trackBackendEvent(h.backend, { ...nested, result: { usage: nativeUsage } }, 'tool_execution_end')
    }
    expect(h.run.tools).toHaveLength(1)
    expect(h.run.usage.total).toBe(15)
    expect(h.clearSubagentPermissions).not.toHaveBeenCalled()
    expect(h.send).toHaveBeenCalledTimes(1)
    h.emit('tool_execution_end', { toolCallId: 'root', toolName: 'codemode', result: { usage: nativeUsage } })
    expect(h.run.usage.total).toBe(30)
    expect(h.run.usage.costUsd).toBe(.1)
    expect(h.run.contextTokens).toBe(123)
    expect(h.run.contextPressure).toBe(.5)
    expect(h.run.contextUsagePending).toBe(true)
    expect(h.run.tools).toHaveLength(1)
    expect(h.send).toHaveBeenCalledTimes(2)
  })

  it('rejects unmatched roots, missing IDs and end-only nested usage', () => {
    const h = billingHarness()
    h.emit('tool_execution_start', { toolCallId: 'root', toolName: 'codemode' })
    for (const fields of [
      { toolCallId: 'orphan', parentToolCallId: 'missing' },
      { parentToolCallId: 'root' },
      { toolCallId: '', parentToolCallId: 'root' }
    ]) {
      h.emit('tool_execution_start', { ...fields, toolName: 'oneiron_subagents' })
      h.emit('tool_execution_end', { ...fields, toolName: 'oneiron_subagents', result: { usage: nativeUsage } })
    }
    h.emit('tool_execution_end', { toolCallId: 'end-only', parentToolCallId: 'root',
      toolName: 'oneiron_subagents', result: { usage: nativeUsage } })
    expect(h.run.usage.total).toBe(0)
    expect(h.backend.nativeToolReceipts?.size).toBe(1)
    expect(h.run.tools).toHaveLength(1)
  })

  it('retains late depth-chain receipts on the original settled run, not the next active run', () => {
    const h = billingHarness()
    h.emit('tool_execution_start', { toolCallId: 'root', toolName: 'codemode' })
    h.emit('tool_execution_start', { toolCallId: 'middle', toolName: 'read', parentToolCallId: 'root' })
    const child = { toolCallId: 'child', toolName: 'oneiron_subagents', parentToolCallId: 'middle' }
    h.emit('tool_execution_start', child)
    h.emit('tool_execution_end', { toolCallId: 'root', toolName: 'codemode', isError: true })
    const next = { ...h.run, tools: [], usage: { ...h.run.usage } }
    h.runs.set('next', next)
    h.backend.activeRunId = 'next'
    Object.assign(h.bridge, { activeKey: 'another-background-session' })
    const end = { ...child, result: { usage: nativeUsage } }
    h.emit('tool_execution_end', end)
    h.emit('tool_execution_end', end)
    h.emit('tool_execution_start', child)
    h.emit('tool_execution_end', end)
    // New starts cannot borrow an already completed root in a later dispatch.
    h.emit('tool_execution_start', { ...child, toolCallId: 'new-late-child' })
    h.emit('tool_execution_end', { ...end, toolCallId: 'new-late-child' })
    expect(h.run.usage.total).toBe(15)
    expect(next.usage.total).toBe(0)
    expect(next.tools).toEqual([])
    expect(h.run.tools).toHaveLength(1)
    expect(h.backend.nativeToolReceipts?.get('child')).toMatchObject({
      runId: 'run', rootId: 'root', parentId: 'middle', state: 'ended', usageConsumed: true
    })
  })

  it.each(['replaced', 'unmatched-source', 'removed-source'])('drops nested receipts for %s backends/runs', (reason) => {
    const h = billingHarness()
    h.emit('tool_execution_start', { toolCallId: 'root', toolName: 'codemode' })
    const child = { toolCallId: 'child', toolName: 'oneiron_subagents', parentToolCallId: 'root' }
    h.emit('tool_execution_start', child)
    if (reason === 'replaced') h.pool.set(h.backend.key, { ...h.backend, usageBackendId: 'replacement' })
    if (reason === 'unmatched-source') h.run.usageBackendId = 'prior-backend'
    if (reason === 'removed-source') h.runs.delete('run')
    const result = { ...child, result: { usage: nativeUsage } }
    h.emit('tool_execution_end', result)
    // Private tracking must also reject callers bypassing the RPC listener.
    h.bridge.trackBackendEvent(h.backend, result, 'tool_execution_end')
    expect(h.run.usage.total).toBe(0)
  })

  it('keeps complete timing and once-only nested billing without a SQLite archive', () => {
    const h = billingHarness()
    h.emit('tool_execution_start', { toolCallId: 'root', toolName: 'codemode' })
    for (let index = 0; index < 520; index++) {
      const child = { toolCallId: `child-${index}`, parentToolCallId: 'root', toolName: 'oneiron_subagents' }
      h.emit('tool_execution_start', child)
      h.emit('tool_execution_end', { ...child, result: { usage: nativeUsage } })
    }
    expect(h.backend.nativeToolReceipts?.size).toBe(521)
    expect(h.run.usage.total).toBe(520 * 15)
    const replay = { toolCallId: 'child-0', parentToolCallId: 'root', toolName: 'oneiron_subagents' }
    h.emit('tool_execution_start', replay)
    h.emit('tool_execution_end', { ...replay, result: { usage: nativeUsage } })
    expect(h.run.usage.total).toBe(520 * 15)
    for (let index = 0; index < 90; index++) {
      h.emit('tool_execution_start', { toolCallId: `timing-${index}`, toolName: 'read' })
      h.emit('tool_execution_end', { toolCallId: `timing-${index}`, toolName: 'read' })
    }
    expect(h.run.tools).toHaveLength(91)
    expect(h.backend.nativeToolReceipts?.size).toBe(611)
    const rootEnd = { toolCallId: 'root', toolName: 'codemode', result: { usage: nativeUsage } }
    h.emit('tool_execution_end', rootEnd)
    h.emit('tool_execution_end', rootEnd)
    expect(h.run.usage.total).toBe(521 * 15)
    expect(h.run.tools).toHaveLength(91)
  })

  it.each(['codemode', 'oneiron_subagents'])('fails closed for %s end-only roots even with a final timing row', (toolName) => {
    const h = billingHarness()
    h.run.tools.push({ toolCallId: 'unproven', name: toolName, state: 'completed', startedAt: 1, endedAt: 2 })
    h.emit('tool_execution_end', { toolCallId: 'unproven', toolName, result: { usage: nativeUsage } })
    h.emit('tool_execution_end', { toolCallId: 'no-start', toolName, result: { usage: nativeUsage } })
    expect(h.run.usage.total).toBe(0)
    expect(h.run.tools).toHaveLength(1)
    expect(h.update).not.toHaveBeenCalled()
  })

  it('uses the unconsumed start receipt rather than final timing as billing proof', () => {
    const h = billingHarness()
    const root = { toolCallId: 'captured', toolName: 'codemode' }
    h.emit('tool_execution_start', root)
    h.run.tools[0].endedAt = 1
    h.run.tools[0].state = 'completed'
    h.emit('tool_execution_end', { ...root, isError: true, result: { usage: nativeUsage } })
    h.emit('tool_execution_end', { ...root, result: { usage: nativeUsage } })
    expect(h.run.usage.total).toBe(15)
    expect(h.run.tools[0].state).toBe('failed')
    expect(h.backend.nativeToolReceipts?.get(root.toolCallId)?.usageConsumed).toBe(true)
  })

  it.each(['codemode', 'oneiron_subagents'])('bills %s past both former limits once and rejects cross-run replay', (toolName) => {
    const h = billingHarness()
    for (let index = 0; index < 512; index++) {
      const root = { toolCallId: `captured-${index}`, toolName: 'read' }
      h.emit('tool_execution_start', root)
      h.emit('tool_execution_end', root)
    }
    const root = { toolCallId: 'later-root', toolName }
    const end = { ...root, result: { usage: nativeUsage } }
    h.emit('tool_execution_start', root)
    h.emit('tool_execution_end', end)
    expect(h.backend.nativeToolReceipts?.get(root.toolCallId)).toMatchObject({ runId: 'run', usageConsumed: true })
    expect(h.run.usage.total).toBe(15)
    for (let index = 0; index < 81; index++) {
      h.emit('tool_execution_start', { toolCallId: `active-${index}`, toolName: 'read' })
    }
    expect(h.run.tools).toHaveLength(594)
    expect(h.run.tools[512]).toMatchObject({ toolCallId: root.toolCallId, state: 'completed' })
    h.emit('tool_execution_start', root)
    h.emit('tool_execution_end', end)
    h.emit('tool_execution_start', { toolCallId: 'captured-0', toolName: 'read' })
    h.emit('tool_execution_end', { toolCallId: 'captured-0', toolName: 'read' })
    const next = { ...h.run, tools: [], usage: { ...h.run.usage, total: 0, costUsd: 0 } }
    h.runs.set('next', next)
    h.backend.activeRunId = 'next'
    h.emit('tool_execution_start', root)
    h.emit('tool_execution_end', end)
    h.emit('tool_execution_start', { toolCallId: 'captured-0', toolName: 'read' })
    h.emit('tool_execution_end', { toolCallId: 'captured-0', toolName: 'read' })
    expect(h.run.usage.total).toBe(15)
    expect(next.usage.total).toBe(0)
    expect(next.tools).toEqual([])
    expect(h.backend.nativeToolReceipts?.size).toBe(594)
    expect(h.backend.nativeToolReceipts?.get('captured-0')).toMatchObject({ runId: 'run', state: 'ended', usageConsumed: true })
  })

  it.each(['inactive', 'next-active', 'pruned', 'wrong-source', 'wrong-name', 'wrong-backend'])('requires a matching captured root source for %s late failures', (scenario) => {
    const h = billingHarness()
    const root = { toolCallId: 'late-root', toolName: 'codemode' }
    h.emit('tool_execution_start', root)
    const next = { ...h.run, tools: [], usage: { ...h.run.usage } }
    h.runs.set('next', next)
    h.backend.activeRunId = scenario === 'inactive' ? undefined : 'next'
    if (scenario === 'pruned') h.runs.delete('run')
    if (scenario === 'wrong-source') h.run.usageBackendId = 'different'
    if (scenario === 'wrong-backend') h.backend.usageBackendId = 'different'
    const end = { ...root, toolName: scenario === 'wrong-name' ? 'oneiron_subagents' : root.toolName,
      isError: true, result: { usage: nativeUsage } }
    h.emit('tool_execution_end', end)
    h.emit('tool_execution_end', end)
    expect(h.run.usage.total).toBe(['inactive', 'next-active'].includes(scenario) ? 15 : 0)
    expect(next.usage.total).toBe(0)
    expect(next.tools).toEqual([])
    expect(h.runs.size).toBe(scenario === 'pruned' ? 1 : 2)
  })

  it('retains once-only proof independently of a missing timing row', () => {
    const h = billingHarness()
    const root = { toolCallId: 'paid-root', toolName: 'codemode' }
    const end = { ...root, result: { usage: nativeUsage } }
    h.emit('tool_execution_start', root)
    h.emit('tool_execution_end', end)
    expect(h.run.tools.pop()?.toolCallId).toBe(root.toolCallId)
    h.emit('tool_execution_start', root)
    h.emit('tool_execution_end', end)
    const next = { ...h.run, tools: [], usage: { ...h.run.usage, total: 0, costUsd: 0 } }
    h.runs.set('next', next)
    h.backend.activeRunId = 'next'
    h.emit('tool_execution_start', root)
    h.emit('tool_execution_end', end)
    expect(h.run.usage.total).toBe(15)
    expect(next.usage.total).toBe(0)
    expect(next.tools).toEqual([])
  })

  it('does not use tool-result message usage as parent context or bill it twice', () => {
    const h = billingHarness()
    h.emit('tool_execution_start', { toolCallId: 'root', toolName: 'codemode' })
    h.emit('tool_execution_end', { toolCallId: 'root', toolName: 'codemode', result: { usage: nativeUsage } })
    h.emit('message_end', { message: { role: 'toolResult', toolCallId: 'root', toolName: 'codemode', usage: nativeUsage } })
    expect(h.run.usage.total).toBe(15)
    expect(h.run.contextTokens).toBe(123)
    expect(h.run.contextPressure).toBe(.5)
    expect(h.run.contextUsagePending).toBe(true)
  })

  it('retains SDK cost-only usage without inventing tokens from image units or progress prices', () => {
    const h = billingHarness()
    h.emit('tool_execution_start', { toolCallId: 'images', toolName: 'codemode' })
    h.emit('tool_execution_end', { toolCallId: 'images', toolName: 'codemode', result: {
      usage: { ...nativeUsage, input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0 },
      details: { calls: [{ name: 'models.generateImages', images: 2, cost: 99 }] }
    } })
    expect(h.run.usage).toMatchObject({ total: 0, input: 0, output: 0, costUsd: .05 })
    expect(h.run.contextTokens).toBe(123)
  })

  it('ignores late results from a replaced backend and does not assign a settled result to queued runs', () => {
    const h = billingHarness()
    const result = { toolCallId: 'late', toolName: 'codemode', result: { usage: nativeUsage } }
    h.pool.set(h.backend.key, { ...h.backend, activeRunId: 'replacement-run' })
    h.emit('tool_execution_end', result)
    expect(h.update).not.toHaveBeenCalled()
    expect(h.send).not.toHaveBeenCalled()
    h.pool.set(h.backend.key, h.backend)
    h.backend.activeRunId = undefined
    h.backend.pendingRunIds = ['queued-run']
    h.emit('tool_execution_end', result)
    expect(h.update).not.toHaveBeenCalled()
    expect(h.run.usage.total).toBe(0)
    expect(h.run.tools).toEqual([])
  })
})
