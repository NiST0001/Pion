import { describe, expect, it, vi } from 'vitest'
import { createNativePlanModeFactory, nativePlanModeExtensionSource } from '../../../src/main/agent/plan-mode'
import { IMAGE_GENERATION_TOOL_NAME } from '../../../src/shared/image-generation'

type PlanState = { version?: number; enabled: boolean; toolsBeforePlanMode?: string[] }
type PlanEntry = { id: string; type: 'custom'; customType: string; data: PlanState }
type PlanContext = { sessionManager: { getBranch(): PlanEntry[] }; ui: { notify: ReturnType<typeof vi.fn> } }
type LifecycleHandler = (event: unknown, ctx: PlanContext) => unknown | Promise<unknown>

function runtime(saved?: PlanState, options: { activeTools?: string[]; imageAvailable?: boolean } = {}) {
  const initialTools = ['read', 'bash', 'edit', 'write', 'oneiron_ask_user',
    ...(options.imageAvailable === false ? [] : [IMAGE_GENERATION_TOOL_NAME]), 'custom-tool']
  let tools = [...(options.activeTools ?? initialTools)]
  const branch: PlanEntry[] = saved
    ? [{ id: 'saved', type: 'custom', customType: 'plan-mode-state', data: saved }]
    : []
  const handlers = new Map<string, LifecycleHandler>()
  let command!: { handler(args: string, ctx: PlanContext): Promise<void> }
  const appendEntry = vi.fn((customType: string, data: PlanState) => {
    branch.push({ id: `entry-${branch.length}`, type: 'custom', customType, data: structuredClone(data) })
  })
  const registered = initialTools.map((name) => ({ name,
    sourceInfo: { source: name === 'oneiron_ask_user' || name === IMAGE_GENERATION_TOOL_NAME
      ? 'sdk' : name === 'custom-tool' ? 'extension' : 'builtin' }, exposure: 'direct',
    annotations: { readOnlyHint: false } }))
  const pi = {
    getAllTools: () => registered,
    getActiveTools: () => [...tools],
    setActiveTools: (names: string[]) => { tools = [...names] },
    appendEntry,
    on: (name: string, handler: LifecycleHandler) => { handlers.set(name, handler) },
    registerCommand: (_name: string, registered: typeof command) => { command = registered }
  }
  // Exercise the materialized first-party JS without launching an SDK runtime.
  const install = new Function(nativePlanModeExtensionSource().replace(
    'export default function (pi)', 'return function (pi)'
  ))() as (api: typeof pi) => void
  install(pi)
  const ctx: PlanContext = { sessionManager: { getBranch: () => branch }, ui: { notify: vi.fn() } }
  return { initialTools, registered, branch, appendEntry, tools: () => tools, setTools: pi.setActiveTools,
    event: (name: string, event: unknown = {}) => handlers.get(name)!(event, ctx),
    command: (args: string) => command.handler(args, ctx) }
}

function ownedRuntime(activeTools: string[] = ['read', 'write']) {
  const handlers = new Map<string, Function>()
  let active = activeTools.slice()
  let branch: unknown[] = []
  const manager = { getBranch: () => branch }
  const publish = vi.fn(async (_mode: 'build' | 'plan' | null, _manager: unknown) => {})
  const pi = { on: (name: string, handler: Function) => handlers.set(name, handler),
    registerCommand: vi.fn(), getAllTools: () => ['read', 'write'].map(name => ({ name, sourceInfo: { source: 'builtin' } })),
    getActiveTools: () => active.slice(), setActiveTools: vi.fn((names: string[]) => { active = names.slice() }),
    appendEntry: vi.fn() }
  createNativePlanModeFactory(publish)(pi as never)
  const ctx = { sessionManager: manager, ui: { notify: vi.fn() } }
  const command = pi.registerCommand.mock.calls[0]![1] as { handler(args: string, ctx: unknown): Promise<void> }
  return { pi, publish, manager, active: () => active, branch: (entries: unknown[]) => { branch = entries },
    command: (args: string) => command.handler(args, ctx),
    event: (name: string) => handlers.get(name)!({}, ctx) }
}

describe('Oneiron native plan mode', () => {
  it.each([{ subset: [] }, { subset: ['read', 'write'] }])('reapplies failed entry/exit on explicit retry, preserving subset $subset', async ({ subset }) => {
    const h = ownedRuntime(subset)
    await h.event('session_start')
    h.pi.setActiveTools.mockImplementationOnce(() => { throw new Error('enter failed') })
    await expect(h.command('start')).rejects.toThrow('enter failed')
    expect(h.publish).toHaveBeenLastCalledWith(null, h.manager)
    await h.command('start')
    expect(h.active()).toEqual(['read'])
    expect(h.publish).toHaveBeenLastCalledWith('plan', h.manager)
    h.pi.setActiveTools.mockImplementationOnce(() => { throw new Error('exit failed') })
    h.publish.mockRejectedValueOnce(new Error('clear failed'))
    await expect(h.command('exit')).rejects.toThrow('exit failed')
    await h.command('exit')
    expect(h.active()).toEqual(subset)
    expect(h.publish).toHaveBeenLastCalledWith('build', h.manager)
    expect(h.pi.appendEntry).toHaveBeenLastCalledWith('plan-mode-state', { version: 1, enabled: false, toolsBeforePlanMode: undefined })
  })

  it.each([{ subset: [] }, { subset: ['read'] }])('leaves untouched SDK build subset $subset on same-mode clicks', async ({ subset }) => {
    const h = ownedRuntime(subset)
    await h.event('session_start')
    await h.command('exit')
    expect(h.active()).toEqual(subset)
    expect(h.pi.setActiveTools).not.toHaveBeenCalled()
  })

  it.each(['start', 'exit'])('retries failed persist only on the next explicit %s click', async action => {
    const h = ownedRuntime()
    await h.event('session_start')
    if (action === 'exit') await h.command('start')
    h.pi.appendEntry.mockImplementationOnce(() => { throw new Error('append failed') })
    await expect(h.command(action)).rejects.toThrow('append failed')
    const count = h.pi.appendEntry.mock.calls.length
    expect(h.publish).toHaveBeenLastCalledWith(null, h.manager)
    await h.command(action)
    expect(h.pi.appendEntry).toHaveBeenCalledTimes(count + 1)
    expect(h.publish).toHaveBeenLastCalledWith(action === 'start' ? 'plan' : 'build', h.manager)
  })

  it.each([true, false])('retires restore failures and retries the same restored mode (enabled=%s)', async enabled => {
    const h = ownedRuntime()
    await h.event('session_start')
    h.branch([{ type: 'custom', customType: 'plan-mode-state', data: { enabled, toolsBeforePlanMode: [] } }])
    h.pi.setActiveTools.mockImplementationOnce(() => { throw new Error('restore failed') })
    h.publish.mockRejectedValueOnce(new Error('clear failed'))
    await expect(h.event('session_tree')).rejects.toThrow('restore failed')
    expect(h.publish).toHaveBeenLastCalledWith(null, h.manager)
    await h.command(enabled ? 'start' : 'exit')
    await h.command('exit')
    expect(h.active()).toEqual([])
  })

  it('keeps actual restores running when the ordinary publisher fails', async () => {
    const h = ownedRuntime()
    await h.event('session_start')
    h.publish.mockRejectedValueOnce(new Error('publish failed'))
    await expect(h.command('start')).rejects.toThrow('publish failed')
    expect(h.active()).toEqual(['read'])
    h.branch([])
    h.publish.mockRejectedValueOnce(new Error('publish failed'))
    await expect(h.event('session_tree')).rejects.toThrow('publish failed')
    expect(h.active()).toEqual(['read', 'write'])
    await h.event('session_shutdown')
    expect(h.publish).toHaveBeenLastCalledWith(null, h.manager)
    const count = h.publish.mock.calls.length
    await h.event('session_tree')
    expect(h.publish).toHaveBeenCalledTimes(count)
  })
  it('publishes restored mode only after tools apply through a private compiled callback', async () => {
    const handlers = new Map<string, Function>()
    const publish = vi.fn()
    const pi = { on: (name: string, handler: Function) => handlers.set(name, handler),
      registerCommand: vi.fn(), getAllTools: () => [{ name: 'read', sourceInfo: { source: 'builtin' } }],
      getActiveTools: () => ['read', 'write'], setActiveTools: vi.fn(), appendEntry: vi.fn() }
    createNativePlanModeFactory(publish)(pi as never)
    const manager = { getBranch: () => [{ type: 'custom', customType: 'plan-mode-state', data: { enabled: true } }] }
    await handlers.get('session_start')!({}, { sessionManager: manager })
    expect(publish).toHaveBeenLastCalledWith('plan', manager)
    manager.getBranch = () => []
    await handlers.get('session_tree')!({}, { sessionManager: manager })
    expect(publish).toHaveBeenLastCalledWith('build', manager)
    const command = pi.registerCommand.mock.calls[0]![1] as { handler(args: string, ctx: unknown): Promise<void> }
    const ctx = { sessionManager: manager, ui: { notify: vi.fn() } }
    await command.handler('start', ctx)
    expect(publish).toHaveBeenLastCalledWith('plan', manager)
    await command.handler('exit', ctx)
    expect(publish).toHaveBeenLastCalledWith('build', manager)
    pi.setActiveTools.mockImplementation(() => { throw new Error('tool apply failed') })
    manager.getBranch = () => [{ type: 'custom', customType: 'plan-mode-state', data: { enabled: true } }]
    await expect(handlers.get('session_start')!({}, { sessionManager: manager })).rejects.toThrow('tool apply failed')
    expect(publish).toHaveBeenLastCalledWith(null, manager)
    expect(publish).toHaveBeenCalledTimes(5)
    pi.setActiveTools.mockImplementation(() => {})
    await handlers.get('session_shutdown')!({}, { sessionManager: manager })
    manager.getBranch = () => []
    await handlers.get('session_start')!({}, { sessionManager: manager })
    expect(publish).toHaveBeenCalledTimes(6)
    expect(publish).toHaveBeenLastCalledWith(null, manager)
    expect(pi).not.toHaveProperty('publish')
  })
  it('allows all four read-only builtins and only the SDK question source', async () => {
    const h = runtime(undefined, { activeTools: ['read'] })
    for (const name of ['grep', 'find', 'ls']) h.registered.push({ name,
      sourceInfo: { source: 'builtin' }, exposure: 'direct', annotations: { readOnlyHint: false } })
    await h.command('start')
    expect(h.tools()).toEqual(['read', 'grep', 'find', 'ls', 'oneiron_ask_user'])
    for (const toolName of h.tools()) expect(await h.event('tool_call', { toolName })).toBeUndefined()
    h.registered.find((tool) => tool.name === 'oneiron_ask_user')!.sourceInfo.source = 'extension'
    expect(await h.event('tool_call', { toolName: 'oneiron_ask_user' })).toMatchObject({ block: true })
    expect(h.tools()).toEqual(['read', 'grep', 'find', 'ls'])
    await h.command('exit')
    expect(h.tools()).toEqual(['read'])
  })

  it.each(['command', 'restored session'] as const)('hides image generation and blocks it at execution time in a %s plan', async (entry) => {
    const h = runtime(entry === 'restored session'
      ? { version: 1, enabled: true, toolsBeforePlanMode: ['read', IMAGE_GENERATION_TOOL_NAME] }
      : undefined)
    await h.event('session_start')
    if (entry === 'command') await h.command('start')
    expect(h.tools()).toEqual(['read', 'oneiron_ask_user'])
    const call = { toolName: IMAGE_GENERATION_TOOL_NAME, input: { prompt: 'A mock image', path: 'art/test.png' } }
    expect(await h.event('tool_call', call)).toMatchObject({ block: true })
    // A different extension cannot bypass the guard by reactivating the tool.
    h.setTools(['read', IMAGE_GENERATION_TOOL_NAME])
    expect(await h.event('tool_call', call)).toMatchObject({ block: true })
    await h.command('exit')
    expect(h.tools()).toContain(IMAGE_GENERATION_TOOL_NAME)
    expect(await h.event('tool_call', call)).toBeUndefined()
  })

  it.each(['codemode', 'tool_search', 'mcp__server__read', 'mcp__server__delete',
    'list_mcp_resources', 'list_mcp_resource_templates', 'read_mcp_resource', 'mcp', 'mcpScript'])('blocks dynamically exposed %s including nested calls despite readOnlyHint', async (name) => {
    const h = runtime(undefined, { activeTools: ['read'] })
    await h.event('session_start')
    await h.command('start')
    // Server connects / schema search activates a newly registered tool after entry.
    h.registered.push({ name, sourceInfo: { source: 'builtin' }, exposure: 'deferred', annotations: { readOnlyHint: true } })
    h.setTools(['read', name])
    const prompt = await h.event('before_agent_start', { systemPrompt: 'base' })
    expect(prompt).toMatchObject({ systemPrompt: expect.stringContaining('[ONEIRON PLAN MODE]') })
    expect(h.tools()).toEqual(['read', 'oneiron_ask_user'])
    h.setTools(['read', name]) // race with automatic server activation after prompt
    expect(await h.event('tool_call', { toolName: name, toolCallId: 'parent/1', parentToolCallId: 'parent', input: {} })).toMatchObject({ block: true })
    expect(h.tools()).toEqual(['read', 'oneiron_ask_user'])
    await h.command('exit')
    expect(h.tools()).toEqual(['read', 'oneiron_ask_user'])
    expect(h.tools()).not.toContain(name)
  })

  it('does not restore newly loaded deferred write tools after an explicitly empty plan loadout', async () => {
    const h = runtime(undefined, { activeTools: [] })
    await h.command('start')
    h.registered.push({ name: 'mcp__server__write', sourceInfo: { source: 'builtin' }, exposure: 'deferred', annotations: { readOnlyHint: true } })
    h.setTools(['codemode', 'tool_search', 'mcp__server__write'])
    await h.event('before_agent_start', { systemPrompt: 'base' })
    await h.command('exit')
    expect(h.tools()).toEqual(['oneiron_ask_user'])
  })

  it('does not allow a same-named plugin read tool or schema search to create an indirect plan escape', async () => {
    const h = runtime()
    await h.command('start')
    h.registered.find((tool) => tool.name === 'read')!.sourceInfo.source = 'extension'
    expect(await h.event('tool_call', { toolName: 'read', toolCallId: 'parent/2', parentToolCallId: 'parent' })).toMatchObject({ block: true })
    expect(h.tools()).toEqual(['oneiron_ask_user'])
    expect(await h.event('tool_call', { toolName: 'tool_search' })).toMatchObject({ block: true })
    expect(await h.event('tool_call', { toolName: 'codemode' })).toMatchObject({ block: true })
  })

  it('preserves an explicit active subset on exit instead of enabling the image fallback', async () => {
    const h = runtime(undefined, { activeTools: ['read', 'bash'] })
    await h.event('session_start')
    await h.command('start')
    await h.command('exit')
    expect(h.tools()).toEqual(['read', 'bash', 'oneiron_ask_user'])
    expect(h.tools()).not.toContain(IMAGE_GENERATION_TOOL_NAME)
  })

  it('preserves an explicitly empty active set instead of enabling all normal tools on exit', async () => {
    const h = runtime(undefined, { activeTools: [] })
    await h.event('session_start')
    await h.command('start')
    await h.command('exit')
    // Retain the existing native-question exception, but never add hidden mutating tools.
    expect(h.tools()).toEqual(['oneiron_ask_user'])
    expect(h.tools()).not.toContain(IMAGE_GENERATION_TOOL_NAME)
  })

  it('restores only renamed built-ins from a saved plan and leaves third-party names alone', async () => {
    const previous = ['read', 'pion_ask_user', 'pion_generate_image', 'pion_other']
    const h = runtime({ version: 1, enabled: true, toolsBeforePlanMode: previous })
    await h.event('session_start')
    expect(h.tools()).toEqual(['read', 'oneiron_ask_user'])
    await h.command('exit')
    expect(h.tools()).toEqual(['read', 'oneiron_ask_user', 'oneiron_generate_image', 'pion_other'])
    expect(h.branch[0].data.toolsBeforePlanMode).toEqual(previous)
  })

  it.each([{ previous: [] }, { previous: ['read', 'custom-tool'] }])('preserves a persisted explicit subset $previous when leaving a restored plan', async ({ previous }) => {
    const h = runtime({ version: 1, enabled: true, toolsBeforePlanMode: previous })
    await h.event('session_start')
    await h.command('exit')
    expect(h.tools()).toEqual([...previous, 'oneiron_ask_user'])
    expect(h.tools()).not.toContain(IMAGE_GENERATION_TOOL_NAME)
  })

  it('does not enable a hidden image tool on normal build session startup or navigation', async () => {
    const h = runtime(undefined, { activeTools: ['read', 'bash'] })
    await h.event('session_start')
    await h.event('session_tree')
    expect(h.tools()).toEqual(['read', 'bash'])
    expect(h.appendEntry).not.toHaveBeenCalled()
  })

  it.each([true, false])('preserves a captured subset when navigating to a pre-plan branch (image available=%s)', async (imageAvailable) => {
    const h = runtime(undefined, { activeTools: ['read'], imageAvailable })
    await h.event('session_start')
    expect(h.tools()).not.toContain(IMAGE_GENERATION_TOOL_NAME)
    await h.command('start')
    h.branch.length = 0
    await h.event('session_tree')
    expect(h.tools()).toEqual(['read', 'oneiron_ask_user'])
    expect(h.tools()).not.toContain(IMAGE_GENERATION_TOOL_NAME)
    await h.event('session_shutdown')
    expect(h.branch).toEqual([])
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
  })

  it('does not create a plan entry when an untouched build session shuts down', async () => {
    const h = runtime()
    await h.event('session_start')
    await h.event('session_shutdown')
    expect(h.appendEntry).not.toHaveBeenCalled()
    expect(h.branch).toEqual([])
  })

  it.each(['plan', 'build'] as const)('does not advance the leaf on shutdown after persisted %s mode commands', async (mode) => {
    const h = runtime()
    await h.event('session_start')
    await h.command('start')
    expect(h.appendEntry).toHaveBeenLastCalledWith('plan-mode-state', {
      version: 1, enabled: true, toolsBeforePlanMode: h.initialTools
    })
    expect(h.tools()).toEqual(['read', 'oneiron_ask_user'])
    if (mode === 'build') {
      await h.command('exit')
      expect(h.tools()).toEqual(h.initialTools)
    }
    const savedBranch = structuredClone(h.branch)
    await h.command(mode === 'plan' ? 'start' : 'off') // a no-op is not a state mutation
    await h.event('session_shutdown')
    await h.event('session_shutdown')
    expect(h.branch).toEqual(savedBranch)
    expect(h.appendEntry).toHaveBeenCalledTimes(mode === 'plan' ? 1 : 2)
  })

  it.each([true, false])('does not rewrite an unchanged restored state (enabled=%s)', async (enabled) => {
    const saved = { version: 1, enabled, ...(enabled ? { toolsBeforePlanMode: ['read', 'bash'] } : {}) }
    const h = runtime(saved)
    await h.event('session_start')
    await h.event('session_tree')
    await h.event('session_shutdown')
    expect(h.appendEntry).not.toHaveBeenCalled()
    expect(h.branch).toEqual([{ id: 'saved', type: 'custom', customType: 'plan-mode-state', data: saved }])
  })

  it('persists tools first captured while restoring a legacy enabled plan, once', async () => {
    const h = runtime({ version: 1, enabled: true })
    await h.event('session_start')
    expect(h.appendEntry).not.toHaveBeenCalled()
    await h.event('session_shutdown')
    expect(h.appendEntry).toHaveBeenCalledExactlyOnceWith('plan-mode-state', {
      version: 1, enabled: true, toolsBeforePlanMode: h.initialTools
    })
    await h.event('session_shutdown')
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
    await h.command('exit')
    expect(h.tools()).toEqual(h.initialTools)
  })

  it('persists clearing paused saved tools while restoring build mode, once', async () => {
    const h = runtime({ version: 1, enabled: false, toolsBeforePlanMode: ['read', 'custom-tool'] })
    await h.event('session_start')
    expect(h.tools()).toEqual(['read', 'custom-tool', 'oneiron_ask_user'])
    expect(h.appendEntry).not.toHaveBeenCalled()
    await h.event('session_shutdown')
    expect(h.appendEntry).toHaveBeenCalledExactlyOnceWith('plan-mode-state', {
      version: 1, enabled: false, toolsBeforePlanMode: undefined
    })
    await h.event('session_shutdown')
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
  })

  it('retries genuinely changed state at shutdown when a command append failed', async () => {
    const h = runtime()
    await h.event('session_start')
    h.appendEntry.mockImplementationOnce(() => { throw new Error('paused append') })
    await expect(h.command('start')).rejects.toThrow('paused append')
    expect(h.branch).toHaveLength(0)
    await h.event('session_shutdown')
    expect(h.branch).toHaveLength(1)
    expect(h.branch[0].data).toEqual({ version: 1, enabled: true, toolsBeforePlanMode: h.initialTools })
    await h.event('session_shutdown')
    expect(h.appendEntry).toHaveBeenCalledTimes(2)
  })

  it('uses the selected branch baseline instead of carrying plan state across tree navigation', async () => {
    const h = runtime()
    await h.event('session_start')
    await h.command('start')
    h.branch.length = 0 // selected branch predates plan mode
    await h.event('session_tree')
    await h.event('session_shutdown')
    expect(h.branch).toEqual([])
    expect(h.appendEntry).toHaveBeenCalledTimes(1)
    expect(h.tools()).toContain('bash')
    await h.command('start')
    expect(h.appendEntry).toHaveBeenCalledTimes(2)
  })
})
