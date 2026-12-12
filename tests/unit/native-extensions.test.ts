import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Type } from 'typebox'
import { runToolCall } from '@earendil-works/pi-agent-core'
import { DefaultResourceLoader, SessionManager, SettingsManager, type ExtensionAPI, type ExtensionToolContext, type ToolDefinition, type ToolResultEvent, type ToolResultEventResult, type ResourceLoader } from '@earendil-works/pi-coding-agent'
import { createPionNativeExtensions, createPionNativeLoadoutBoundary, NATIVE_SCRIPT_DEADLINE_MS, NATIVE_SCRIPT_MAX_MODEL_CALLS } from '../../src/main/agent/native-extensions'
import { loadAgentCapabilities } from '../../src/main/agent/capabilities'
import { DEFAULT_CAPABILITY_PREFERENCES, type CapabilityItem } from '../../src/shared/capability-settings'

const mocks = vi.hoisted(() => ({
  codemode: vi.fn(), search: vi.fn(), mcp: vi.fn(), start: vi.fn(), shutdown: vi.fn(),
  settings: vi.fn(), loaders: vi.fn(), agentDir: ''
}))
const definition = (name: string) => ({
  name, label: name, description: `${name} description`,
  parameters: Type.Object({}),
  execute: async () => ({ content: [{ type: 'text' as const, text: 'mock' }], details: undefined })
})
vi.mock('@earendil-works/pi-coding-agent', async (original) => {
  const sdk = await original<typeof import('@earendil-works/pi-coding-agent')>()
  return {
    ...sdk,
    createCodemodeExtension: mocks.codemode,
    createToolSearchExtension: mocks.search,
    createMcpExtension: mocks.mcp,
    getAgentDir: () => mocks.agentDir,
    SettingsManager: { ...sdk.SettingsManager, create: mocks.settings,
      inMemory: sdk.SettingsManager.inMemory, fromStorage: sdk.SettingsManager.fromStorage },
    DefaultResourceLoader: class extends sdk.DefaultResourceLoader {
      constructor(options: ConstructorParameters<typeof sdk.DefaultResourceLoader>[0]) {
        // Exercise the real SDK replacement loader without discovering the
        // current account's global skills/prompts/context files.
        super({ ...options, noSkills: true, noPromptTemplates: true, noContextFiles: true, noThemes: true })
        mocks.loaders(options)
      }
    }
  }
})
let root: string
beforeEach(async () => {
  vi.clearAllMocks()
  root = await mkdtemp(join(tmpdir(), 'pion-native-extensions-'))
  mocks.agentDir = join(root, 'agent')
  vi.stubEnv('HOME', join(root, 'home'))
  await mkdir(join(root, '.git')) // bound trusted ancestor discovery to the fixture
  mocks.codemode.mockImplementation(() => (pi: ExtensionAPI) => pi.registerTool({ ...definition('codemode'), defaultActive: false }))
  mocks.search.mockImplementation(() => (pi: ExtensionAPI) => pi.registerTool({ ...definition('tool_search'), defaultActive: false }))
  mocks.mcp.mockImplementation(() => (pi: ExtensionAPI) => {
    pi.registerCommand('mcp', { description: 'Mock MCP', handler: async () => {} })
    pi.on('session_start', mocks.start)
    pi.on('session_shutdown', mocks.shutdown)
  })
  mocks.settings.mockImplementation((_cwd, _agentDir, options) => SettingsManager.inMemory({}, { projectTrusted: options.projectTrusted }))
})
afterEach(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })

it('creates fresh named, replaceable CLI builtins for every backend with models explicitly enabled', () => {
  const first = createPionNativeExtensions()
  const second = createPionNativeExtensions()
  expect(first).toEqual([
    { name: 'codemode', builtin: true, replaceable: true, factory: expect.any(Function) },
    { name: 'tool-search', builtin: true, replaceable: true, factory: expect.any(Function) },
    { name: 'mcp', builtin: true, replaceable: true, factory: expect.any(Function) }
  ])
  first.forEach((entry, index) => {
    expect(second[index]).not.toBe(entry)
    if (typeof entry !== 'function' && typeof second[index] !== 'function') {
      expect((second[index] as typeof entry).factory).not.toBe(entry.factory)
    }
  })
  expect(mocks.codemode).toHaveBeenCalledWith({ models: true })
  expect(mocks.mcp).not.toHaveBeenCalled()
  expect(mocks.start).not.toHaveBeenCalled()
})

async function loader(settings: Parameters<typeof SettingsManager.inMemory>[0] = {}, extra: ConstructorParameters<typeof DefaultResourceLoader>[0]['extensionFactories'] = []) {
  const settingsManager = SettingsManager.inMemory(settings, { projectTrusted: false })
  const overrides = vi.spyOn(settingsManager, 'applyOverrides')
  const resourceLoader = new DefaultResourceLoader({
    cwd: root, agentDir: mocks.agentDir, settingsManager,
    extensionFactories: [...createPionNativeExtensions(), ...extra]
  })
  await resourceLoader.reload()
  return { settingsManager, resourceLoader, overrides }
}

it('leaves legacy /mcp and replacement tools in control without duplicate registration or connections', async () => {
  const { resourceLoader } = await loader({}, [(pi) => {
    pi.registerCommand('mcp', { description: 'Legacy adapter', handler: async () => {} })
    pi.registerTool(definition('codemode'))
    pi.registerTool(definition('tool_search'))
  }])
  const result = resourceLoader.getExtensions()
  expect(result.errors).toEqual([])
  for (const path of ['builtin:mcp', 'builtin:codemode', 'builtin:tool-search']) {
    expect(result.extensions.map((extension) => extension.path)).not.toContain(path)
  }
  expect(result.extensions.flatMap((extension) => [...extension.commands.keys()]).filter((name) => name === 'mcp')).toHaveLength(1)
  expect(mocks.start).not.toHaveBeenCalled()
  expect(mocks.shutdown).not.toHaveBeenCalled()
})

it('honors disabled builtin settings and SDK noExtensions without host bypasses', async () => {
  const disabled = await loader({ extensions: ['-builtin:mcp', '-builtin:codemode', '-builtin:tool-search'] })
  expect(disabled.resourceLoader.getExtensions().extensions).toEqual([])
  expect(disabled.overrides).not.toHaveBeenCalled()
  const noExtensions = new DefaultResourceLoader({
    cwd: root, agentDir: mocks.agentDir, settingsManager: SettingsManager.inMemory({}),
    extensionFactories: createPionNativeExtensions(), noExtensions: true
  })
  await noExtensions.reload()
  expect(noExtensions.getExtensions().extensions).toEqual([])
  expect(mocks.start).not.toHaveBeenCalled()
})

it('loads native builtins only after the SDK trust decision without granting project trust', async () => {
  const settingsManager = SettingsManager.inMemory({}, { projectTrusted: false })
  const resourceLoader = new DefaultResourceLoader({
    cwd: root, agentDir: mocks.agentDir, settingsManager, extensionFactories: createPionNativeExtensions()
  })
  const resolveProjectTrust = vi.fn(async ({ extensionsResult }: { extensionsResult: ReturnType<ResourceLoader['getExtensions']> }) => {
    expect(extensionsResult.extensions.map((extension: { path: string }) => extension.path)).not.toContain('builtin:mcp')
    return false
  })
  await resourceLoader.reload({ resolveProjectTrust })
  expect(resolveProjectTrust).toHaveBeenCalledTimes(1)
  expect(settingsManager.isProjectTrusted()).toBe(false)
  expect(resourceLoader.getExtensions().extensions.map((extension) => extension.path)).toContain('builtin:mcp')
  expect(mocks.start).not.toHaveBeenCalled()
})

it('leaves native helpers inactive and Pi defaults untouched when no loadout is configured', async () => {
  const { settingsManager, resourceLoader, overrides } = await loader()
  expect(settingsManager.getSettings().defaultTools).toBeUndefined()
  expect(settingsManager.getDefaultTools()).toBeUndefined()
  expect(settingsManager.getGlobalSettings()).toEqual({})
  expect(settingsManager.getProjectSettings()).toEqual({})
  expect(overrides).not.toHaveBeenCalled()
  for (const [path, name] of [['builtin:codemode', 'codemode'], ['builtin:tool-search', 'tool_search']]) {
    expect(resourceLoader.getExtensions().extensions.find((entry) => entry.path === path)!.tools.get(name)!.definition.defaultActive).toBe(false)
  }
  expect(mocks.start).not.toHaveBeenCalled()
})

it.each([
  { selection: [] }, { selection: ['read'] },
  { selection: ['-codemode', '-tool_search'] }, { selection: ['+grep'] },
  { selection: ['+codemode', '+tool_search'] }
])('does not override an explicit user loadout $selection', async ({ selection }) => {
  const expected = SettingsManager.inMemory({ defaultTools: selection }).getDefaultTools()
  const { settingsManager, overrides } = await loader({ defaultTools: selection })
  expect(settingsManager.getSettings().defaultTools).toEqual(selection)
  expect(settingsManager.getDefaultTools()).toEqual(expected)
  expect(overrides).not.toHaveBeenCalled()
})

it.each([false, true])('reads capabilities without a loader, native factories or connections (trusted=%s)', async (projectTrusted) => {
  const options = { agentDir: mocks.agentDir, preferences: DEFAULT_CAPABILITY_PREFERENCES }
  expect(await loadAgentCapabilities(root, projectTrusted, options)).toEqual({ skills: [], tools: [] })
  // A catalogue slot alone is never a registered tool. Metadata can only come
  // from the caller's already-verified runtime, with no factory invocation here.
  const runtime: CapabilityItem = { id: 'tool:codemode', kind: 'tool', name: 'codemode', label: 'Codemode',
    description: 'Verified runtime tool', origin: 'extension', enabled: true, available: true }
  const result = await loadAgentCapabilities(root, projectTrusted, { ...options, runtimeItems: [runtime] })
  expect(result).toEqual({ skills: [], tools: [{ name: runtime.name, label: runtime.label,
    description: runtime.description, source: runtime.id }] })
  for (const operation of [mocks.settings, mocks.loaders, mocks.codemode, mocks.search, mocks.mcp, mocks.start, mocks.shutdown]) {
    expect(operation).not.toHaveBeenCalled()
  }
})

it('retains disabled settings and runtime tools without inventing registrations during capability reads', async () => {
  await mkdir(mocks.agentDir, { recursive: true })
  await writeFile(join(mocks.agentDir, 'settings.json'), JSON.stringify({ defaultTools: ['read'],
    extensions: ['-builtin:codemode', '-builtin:tool-search', '-builtin:mcp'] }))
  const runtime: CapabilityItem = { id: 'tool:codemode', kind: 'tool', name: 'codemode', label: 'Codemode',
    description: 'Earlier runtime metadata', origin: 'extension', enabled: true, available: true }
  expect(await loadAgentCapabilities(root, false, { agentDir: mocks.agentDir,
    preferences: DEFAULT_CAPABILITY_PREFERENCES, runtimeItems: [runtime] })).toEqual({ skills: [], tools: [] })
  for (const operation of [mocks.settings, mocks.loaders, mocks.codemode, mocks.search, mocks.mcp, mocks.start, mocks.shutdown]) {
    expect(operation).not.toHaveBeenCalled()
  }
})

async function guardedTool(execute: ToolDefinition['execute']) {
  mocks.codemode.mockImplementation(() => (pi: ExtensionAPI) => pi.registerTool({ ...definition('codemode'), execute }))
  const { resourceLoader } = await loader()
  return resourceLoader.getExtensions().extensions.find((entry) => entry.path === 'builtin:codemode')!.tools.get('codemode')!.definition
}
const contextWith = (registry: unknown) => ({ modelRegistry: registry }) as ExtensionToolContext
function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no })
  return { promise, resolve, reject }
}

it('budgets mixed classifier/image calls per script before dispatch and leaves global registry untouched', async () => {
  const usage = { cost: { total: 1 } }
  const registry = { classify: vi.fn(async () => ({ usage })), generateImages: vi.fn(async () => ({ usage })) }
  const originalClassify = registry.classify
  // Budget rejection is synchronous preflight, before the underlying never-reject SDK API.
  const safeTool = await guardedTool(async (_id, _params, _signal, _update, ctx) => {
    for (let n = 0; n < NATIVE_SCRIPT_MAX_MODEL_CALLS; n++) {
      if (n % 2) await ctx.modelRegistry.generateImages({} as never, {} as never)
      else await ctx.modelRegistry.classify({} as never, {} as never)
    }
    expect(() => ctx.modelRegistry.classify({} as never, {} as never)).toThrow('budget')
    return { content: [{ type: 'text', text: 'done' }], details: undefined, usage: usage as never }
  })
  for (let run = 0; run < 2; run++) {
    const result = await safeTool.execute('run', {}, undefined, undefined, contextWith(registry))
    expect(result.usage).toBe(usage) // the SDK result is the sole usage carrier
  }
  expect(registry.classify).toBe(originalClassify)
  expect(registry.classify).toHaveBeenCalledTimes(8)
  expect(registry.generateImages).toHaveBeenCalledTimes(8)
})

it('binds public methods and model dispatch to private-field registry receivers', async () => {
  class Registry {
    #value = 'private'
    getError() { return this.#value }
    async classify(_model: unknown, _context: unknown, options: { signal: AbortSignal }) {
      expect(options.signal).toBeInstanceOf(AbortSignal)
      return this.#value
    }
  }
  const registry = new Registry()
  const tool = await guardedTool(async (_id, _params, _signal, _update, ctx) => {
    expect(ctx.modelRegistry.getError()).toBe('private')
    expect(await ctx.modelRegistry.classify({} as never, {} as never)).toBe('private')
    return { content: [], details: undefined }
  })
  await tool.execute('run', {}, undefined, undefined, contextWith(registry))
  expect(registry.getError()).toBe('private')
})

it('supports SDK defineProperties tool contexts without reading guarded getters eagerly', async () => {
  const registry = { classify: vi.fn(async () => ({})) }
  const callable: ExtensionToolContext['tools'] = []
  let active = true
  let cwd = 'before'
  const assertActive = () => { if (!active) throw new Error('retired runtime') }
  const readRegistry = vi.fn()
  const readTools = vi.fn()
  const outcome = { toolCall: { type: 'toolCall' as const, id: 'outer/1', name: 'read', arguments: {} },
    result: { content: [], details: undefined }, isError: false }
  const executeTool = vi.fn(async function (this: ExtensionToolContext) {
    expect(this).toBe(context)
    assertActive()
    return outcome
  })
  // SDK runner.createToolContext adds non-enumerable, non-configurable slots;
  // executeTool is also non-writable. The base context getters remain live.
  const context = Object.defineProperties({
    get modelRegistry() {
      expect(this).toBe(context)
      readRegistry()
      assertActive()
      return registry
    },
    get cwd() { expect(this).toBe(context); assertActive(); return cwd },
    isIdle() { expect(this).toBe(context); assertActive(); return true }
  }, {
    tools: { get() { expect(this).toBe(context); readTools(); assertActive(); return callable } },
    executeTool: { value: executeTool }
  }) as unknown as ExtensionToolContext
  const descriptors = Object.getOwnPropertyDescriptors(context)
  expect(descriptors.executeTool).toMatchObject({ value: executeTool, writable: false, configurable: false, enumerable: false })
  expect(descriptors.tools).toMatchObject({ get: expect.any(Function), configurable: false, enumerable: false })
  const tool = await guardedTool(async (_id, _params, _signal, _update, ctx) => {
    expect(readRegistry).not.toHaveBeenCalled()
    expect(readTools).not.toHaveBeenCalled()
    expect(Reflect.ownKeys(ctx)).toEqual(Reflect.ownKeys(context))
    expect(ctx.isIdle()).toBe(true)
    expect(ctx.cwd).toBe('before')
    cwd = 'after'
    expect(ctx.cwd).toBe('after')
    expect(ctx.tools).toBe(callable)
    expect(await ctx.executeTool('read', {})).toBe(outcome)
    const scoped = ctx.modelRegistry
    expect(scoped).not.toBe(registry)
    expect(ctx.modelRegistry).toBe(scoped)
    expect(readRegistry).toHaveBeenCalledTimes(2)
    active = false
    expect(() => ctx.modelRegistry).toThrow('retired runtime')
    expect(() => ctx.tools).toThrow('retired runtime')
    return { content: [], details: undefined }
  })
  await tool.execute('outer', {}, undefined, undefined, context)
  expect(executeTool).toHaveBeenCalledTimes(1)
  expect(Object.getOwnPropertyDescriptors(context)).toEqual(descriptors)
})

it('scopes frozen own registry methods without changing source descriptors or bypassing the shared budget', async () => {
  const readStatus = vi.fn()
  class Registry {
    #value = 'private'
    get status() { readStatus(); return this.#value }
    getError() { return this.#value }
    async classify(_model: unknown, _context: unknown, options: { signal: AbortSignal }) {
      expect(options.signal).toBeInstanceOf(AbortSignal)
      return this.#value
    }
    async generateImages(_model: unknown, _context: unknown, options: { signal: AbortSignal }) {
      expect(options.signal).toBeInstanceOf(AbortSignal)
      return this.#value
    }
  }
  const classify = vi.fn(Registry.prototype.classify)
  const generateImages = vi.fn(Registry.prototype.generateImages)
  const registry = Object.freeze(Object.defineProperties(new Registry(), {
    classify: { value: classify },
    generateImages: { value: generateImages },
    getError: { value: Registry.prototype.getError },
    status: { get: Object.getOwnPropertyDescriptor(Registry.prototype, 'status')!.get }
  }))
  const descriptors = Object.getOwnPropertyDescriptors(registry)
  const context = Object.freeze(Object.defineProperties({}, { modelRegistry: { value: registry } })) as ExtensionToolContext
  const tool = await guardedTool(async (_id, _params, _signal, _update, ctx) => {
    expect(readStatus).not.toHaveBeenCalled()
    expect(ctx.modelRegistry.getError()).toBe('private')
    expect(Reflect.get(ctx.modelRegistry, 'status')).toBe('private')
    expect(readStatus).toHaveBeenCalledTimes(1)
    for (let n = 0; n < NATIVE_SCRIPT_MAX_MODEL_CALLS; n++) {
      const result = n % 2
        ? await ctx.modelRegistry.generateImages({} as never, {} as never)
        : await ctx.modelRegistry.classify({} as never, {} as never)
      expect(result).toBe('private')
    }
    expect(() => ctx.modelRegistry.classify({} as never, {} as never)).toThrow('budget')
    return { content: [], details: undefined }
  })
  await tool.execute('run', {}, undefined, undefined, context)
  expect(classify).toHaveBeenCalledTimes(4)
  expect(generateImages).toHaveBeenCalledTimes(4)
  expect(Object.getOwnPropertyDescriptors(registry)).toEqual(descriptors)
  expect(Object.isFrozen(registry)).toBe(true)
  expect(Object.getOwnPropertyDescriptor(context, 'modelRegistry')).toMatchObject({ value: registry, writable: false, configurable: false })
})

it('enforces the host deadline but keeps a hung SDK execution pending until its late usage result', async () => {
  vi.useFakeTimers()
  try {
    const modelResult = deferred<{ usage: NonNullable<ToolResultEvent['usage']> }>()
    const usage = eventWith('codemode', []).usage!
    const registry = { generateImages: vi.fn((_model: unknown, _context: unknown, _options: { signal: AbortSignal }) => modelResult.promise) }
    let scoped!: ExtensionToolContext
    let signal!: AbortSignal
    const onUpdate = vi.fn()
    const tool = await guardedTool(async (_id, _params, scopeSignal, update, ctx) => {
      scoped = ctx
      signal = scopeSignal!
      const result = await ctx.modelRegistry.generateImages({} as never, {} as never, { signal: new AbortController().signal })
      update?.({ content: [{ type: 'text', text: 'late update' }], details: undefined })
      return { content: [{ type: 'text', text: 'late output' }], details: { summary: 'late details' },
        structuredContent: { late: true }, usage: result.usage }
    })
    const running = tool.execute('run', { code: '// @options: {"timeout_ms":2147483647}' }, undefined, onUpdate, contextWith(registry))
    const settled = vi.fn()
    void running.then(settled, settled)
    await vi.advanceTimersByTimeAsync(NATIVE_SCRIPT_DEADLINE_MS * 2)
    expect(settled).not.toHaveBeenCalled()
    expect(signal.aborted).toBe(true)
    expect(signal.reason.message).toContain('five-minute')
    expect(registry.generateImages.mock.calls[0][2].signal.aborted).toBe(true)
    expect(() => scoped.modelRegistry.generateImages({} as never, {} as never)).toThrow('cancelled')
    expect(registry.generateImages).toHaveBeenCalledTimes(1)
    modelResult.resolve({ usage })
    const result = await running
    expect(result).toMatchObject({ isError: true, details: undefined })
    expect(result.usage).toBe(usage)
    expect(JSON.stringify(result)).not.toContain('late')
    expect(onUpdate).not.toHaveBeenCalled()
    expect(settled).toHaveBeenCalledTimes(1)
    expect(vi.getTimerCount()).toBe(0)
    // The original execute returning is a software boundary, not a provider-stop receipt.
  } finally { vi.useRealTimers() }
})

it('combines parent cancellation and prevents dispatch before and after cancellation or completion', async () => {
  const registry = { classify: vi.fn(async () => ({})) }
  let scoped!: ExtensionToolContext
  const tool = await guardedTool(async (_id, _params, _signal, _update, ctx) => {
    scoped = ctx
    return { content: [], details: undefined }
  })
  const parent = new AbortController()
  parent.abort(new Error('parent cancelled'))
  await expect(tool.execute('run', {}, parent.signal, undefined, contextWith(registry))).rejects.toThrow('parent cancelled')
  expect(registry.classify).not.toHaveBeenCalled()
  await tool.execute('run', {}, undefined, undefined, contextWith(registry))
  expect(() => scoped.modelRegistry.classify({} as never, {} as never)).toThrow('cancelled')
  expect(registry.classify).not.toHaveBeenCalled()
})

it('propagates parent abort while retaining actual pending and never extracts usage from a thrown error', async () => {
  const parent = new AbortController()
  const modelResult = deferred<never>()
  const registry = { classify: vi.fn((_model: unknown, _context: unknown, _options: { signal: AbortSignal }) => modelResult.promise) }
  let scoped!: ExtensionToolContext
  const tool = await guardedTool(async (_id, _params, _signal, _update, ctx) => {
    scoped = ctx
    await ctx.modelRegistry.classify({} as never, {} as never)
    return { content: [], details: undefined }
  })
  const running = tool.execute('run', {}, parent.signal, undefined, contextWith(registry))
  const settled = vi.fn()
  void running.then(settled, settled)
  parent.abort(new Error('stop request'))
  await Promise.resolve()
  expect(settled).not.toHaveBeenCalled()
  expect(registry.classify.mock.calls[0][2].signal.aborted).toBe(true)
  expect(() => scoped.modelRegistry.classify({} as never, {} as never)).toThrow('cancelled')
  expect(registry.classify).toHaveBeenCalledTimes(1)
  const error = Object.assign(new Error('SDK execution failed'), { usage: eventWith('codemode', []).usage })
  modelResult.reject(error)
  await expect(running).rejects.toBe(error)
  expect(settled).toHaveBeenCalledTimes(1)
})

it('passes a cancelled SDK result through the actual runToolCall pipeline with one usage consumption', async () => {
  const parent = new AbortController()
  const entered = deferred<void>()
  const completed = deferred<Awaited<ReturnType<ToolDefinition['execute']>>>()
  const usage = eventWith('codemode', []).usage!
  const tool = await guardedTool(async () => { entered.resolve(); return completed.promise })
  const call = { type: 'toolCall' as const, id: 'outer', name: 'codemode', arguments: {} }
  const consume = vi.fn(async ({ result }: { result: Awaited<ReturnType<ToolDefinition['execute']>> }) => {
    expect(result.usage).toBe(usage)
    return undefined
  })
  const context = { messages: [], tools: [{ ...tool, execute: (id: string, args: unknown, signal?: AbortSignal) =>
    tool.execute(id, args, signal, undefined, contextWith({})) }] }
  const running = runToolCall(call, {
    tools: context.tools, context, signal: parent.signal, afterToolCall: consume,
    assistantMessage: { role: 'assistant', content: [call], api: 'anthropic-messages', provider: 'fixture', model: 'fixture',
      usage, stopReason: 'toolUse', timestamp: 1 }
  })
  await entered.promise
  parent.abort(new Error('stop request'))
  await Promise.resolve()
  expect(consume).not.toHaveBeenCalled()
  completed.resolve({ content: [{ type: 'text', text: 'late SDK output' }], details: { summary: 'late SDK details' },
    structuredContent: { late: true }, usage, isError: true })
  const outcome = await running
  expect(outcome.isError).toBe(true)
  expect(outcome.result.usage).toBe(usage)
  expect(JSON.stringify(outcome.result)).not.toContain('late SDK')
  expect(outcome.result).not.toHaveProperty('structuredContent')
  expect(context.messages).toEqual([])
  expect(consume).toHaveBeenCalledTimes(1)
  await running
  expect(consume).toHaveBeenCalledTimes(1)
})

it('keeps unknown usage explicit when real SDK sandbox abort returns before a fixture model settles', async () => {
  const sdk = await vi.importActual<typeof import('@earendil-works/pi-coding-agent')>('@earendil-works/pi-coding-agent')
  mocks.codemode.mockImplementation(sdk.createCodemodeExtension)
  const registerTool = vi.fn<(tool: ToolDefinition) => void>()
  const entry = createPionNativeExtensions().find((extension) => typeof extension !== 'function' && extension.name === 'codemode')!
  if (typeof entry !== 'function') await entry.factory({ registerTool, on: () => () => {}, getAllTools: () => [], getPendingNamespaces: () => [] } as unknown as ExtensionAPI)
  const tool = registerTool.mock.calls[0][0]
  const usage = eventWith('codemode', []).usage!
  const entered = deferred<void>()
  const completed = deferred<{ provider: string; model: string; answers: {}; usage: typeof usage; stopReason: 'aborted' }>()
  const modelSettled = vi.fn()
  void completed.promise.then(modelSettled)
  const registry = {
    getModelOfType: vi.fn(() => ({ type: 'classifier', provider: 'fixture', id: 'fixture', name: 'fixture', api: 'fixture', input: ['text'] })),
    classify: vi.fn((_model: unknown, _context: unknown, _options: { signal: AbortSignal }) => { entered.resolve(); return completed.promise })
  }
  const toolContext = { ...contextWith(registry), tools: [], sessionManager: SessionManager.inMemory(root) } as unknown as ExtensionToolContext
  const parent = new AbortController()
  const consume = vi.fn()
  const onUpdate = vi.fn()
  const call = { type: 'toolCall' as const, id: 'outer', name: 'codemode', arguments: { code: `
    await models.classify({provider: 'fixture', id: 'fixture'}, {
      state: {}, questions: { ok: { type: 'bool', instructions: 'fixture', criteria: { true: 'yes', false: 'no' } } }
    });
    text('late fixture body');
  ` } }
  const context = { messages: [], tools: [{ ...tool, execute: (id: string, args: unknown, signal?: AbortSignal) =>
    tool.execute(id, args, signal, onUpdate, toolContext) }] }
  const running = runToolCall(call, {
    tools: context.tools, context, signal: parent.signal, afterToolCall: consume,
    assistantMessage: { role: 'assistant', content: [call], api: 'anthropic-messages', provider: 'fixture', model: 'fixture',
      usage, stopReason: 'toolUse', timestamp: 1 }
  })
  await entered.promise
  try {
    parent.abort(new Error('fixture cancellation'))
    const outcome = await running
    expect(registry.classify.mock.calls[0][2].signal.aborted).toBe(true)
    expect(modelSettled).not.toHaveBeenCalled() // Actual model/auth work is not represented by sandbox settlement.
    expect(outcome.isError).toBe(true)
    expect(outcome.result).not.toHaveProperty('usage')
    expect(outcome.result).not.toHaveProperty('structuredContent')
    expect(outcome.result.details).toBeUndefined()
    expect(JSON.stringify(outcome.result.content)).toContain('用量未知')
    expect(consume).toHaveBeenCalledTimes(1)
    const published = JSON.stringify(outcome)
    const updates = onUpdate.mock.calls.length
    completed.resolve({ provider: 'fixture', model: 'fixture', answers: {}, usage, stopReason: 'aborted' })
    await new Promise<void>((resolve) => setImmediate(resolve))
    expect(modelSettled).toHaveBeenCalledTimes(1)
    expect(onUpdate).toHaveBeenCalledTimes(updates)
    expect(consume).toHaveBeenCalledTimes(1)
    expect(JSON.stringify(outcome)).toBe(published)
    expect(JSON.stringify(outcome.result)).not.toContain('late fixture body')
  } finally {
    parent.abort()
    completed.resolve({ provider: 'fixture', model: 'fixture', answers: {}, usage, stopReason: 'aborted' })
    await running
  }
})

it.each(['error', 'aborted'] as const)('preserves real SDK codemode usage for a %s result using only a fixture model registry', async (stopReason) => {
  const sdk = await vi.importActual<typeof import('@earendil-works/pi-coding-agent')>('@earendil-works/pi-coding-agent')
  mocks.codemode.mockImplementation(sdk.createCodemodeExtension)
  const registerTool = vi.fn<(tool: ToolDefinition) => void>()
  const entry = createPionNativeExtensions().find((extension) => typeof extension !== 'function' && extension.name === 'codemode')!
  if (typeof entry !== 'function') await entry.factory({ registerTool, on: () => () => {}, getAllTools: () => [], getPendingNamespaces: () => [] } as unknown as ExtensionAPI)
  const tool = registerTool.mock.calls[0][0]
  const usage = eventWith('codemode', []).usage!
  const parent = new AbortController()
  const registry = {
    getModelOfType: vi.fn(() => ({ type: 'classifier', provider: 'fixture', id: 'fixture', name: 'fixture', api: 'fixture', input: ['text'] })),
    classify: vi.fn(async () => ({ provider: 'fixture', model: 'fixture', answers: {}, usage, stopReason, errorMessage: 'fixture model result' }))
  }
  const context = { ...contextWith(registry), tools: [], sessionManager: SessionManager.inMemory(root) } as unknown as ExtensionToolContext
  const result = await tool.execute('outer', { code: `
    await models.classify({provider: 'fixture', id: 'fixture'}, {
      state: {}, questions: { ok: { type: 'bool', instructions: 'fixture', criteria: { true: 'yes', false: 'no' } } }
    });
    throw new Error('fixture script failure');
  ` }, parent.signal, (update) => {
    const calls = (update.details as { calls?: { cost?: number }[] })?.calls
    // The real executor has already collected this usage before publishing its call row.
    if (stopReason === 'aborted' && calls?.some((call) => call.cost === usage.cost.total)) parent.abort(new Error('fixture parent abort'))
  }, context)
  expect(result.isError).toBe(true)
  expect(result.usage).toBe(usage)
  expect(registry.classify).toHaveBeenCalledTimes(1)
  if (stopReason === 'aborted') {
    expect(parent.signal.aborted).toBe(true)
    expect(result.details).toBeUndefined()
    expect(JSON.stringify(result.content)).not.toContain('fixture')
  } else {
    expect(JSON.stringify(result.content)).toContain('fixture script failure')
  }
})

async function resultHandler(name: 'codemode' | 'mcp') {
  const handlers: ((event: ToolResultEvent) => ToolResultEventResult | undefined)[] = []
  const pi = {
    on: (event: string, handler: (event: ToolResultEvent) => ToolResultEventResult | undefined) => {
      if (event === 'tool_result') handlers.push(handler)
      return () => {}
    },
    registerTool: vi.fn(), registerCommand: vi.fn()
  } as unknown as ExtensionAPI
  const entry = createPionNativeExtensions().find((extension) => typeof extension !== 'function' && extension.name === name)!
  if (typeof entry !== 'function') await entry.factory(pi)
  return handlers[0]
}
const eventWith = (toolName: string, content: ToolResultEvent['content'], details: unknown = undefined) => ({
  type: 'tool_result', toolCallId: 'test', input: {}, toolName, content, details,
  isError: true, usage: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 1 } }, structuredContent: { image: 'unsafe duplicate' }
}) as ToolResultEvent
// Valid static PNG fixture; projection is structural validation, not a new decoder.
const safePng = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aX1sAAAAASUVORK5CYII='

it('projects MCP preview blocks while preserving the SDK structured result and existing errors/usage', async () => {
  const handler = await resultHandler('mcp')
  const event = eventWith('mcp__server__resource', [
    { type: 'text', text: 'Original image path: /tmp/native.png' },
    { type: 'image', mimeType: 'image/png', data: 'A'.repeat(200_000) }
  ], { calls: [{ name: 'models.generateImages', durationMs: Infinity, args: 'unbounded', error: 'provider failure' }], rawImage: safePng })
  const result = handler(event)!
  expect(result.content!.every((part) => part.type === 'text')).toBe(true)
  expect(result.content![0]).toEqual(event.content[0])
  expect(result.details).toEqual({ calls: [{ name: 'models.generateImages', error: 'provider failure' }] })
  expect(result.structuredContent).toBe(event.structuredContent) // programmatic value is independent of the preview
  expect(result).not.toHaveProperty('usage') // retain SDK usage, do not duplicate it
  expect(result).not.toHaveProperty('isError') // retain SDK error state
  expect(handler(eventWith('unrelated', event.content))).toBeUndefined()
})

it('also projects the SDK shared read_mcp_resource tool instead of only namespaced server tools', async () => {
  const handler = await resultHandler('mcp')
  const result = handler(eventWith('read_mcp_resource', [
    { type: 'text', text: 'resource text' },
    { type: 'image', mimeType: 'image/png', data: 'A'.repeat(200_000) }
  ]))!
  expect(result.content![0]).toEqual({ type: 'text', text: 'resource text' })
  expect(result.content!.some((part) => part.type === 'image')).toBe(false)
})

it('does not throw for malformed image output (which would let SDK result hooks fail open)', async () => {
  const handler = await resultHandler('mcp')
  const event = eventWith('mcp__server__resource', [null] as unknown as ToolResultEvent['content'])
  expect(() => handler(event)).not.toThrow()
  expect(handler(event)!.content).toEqual([{ type: 'text', text: '原生工具输出无法安全预览，已省略。' }])
})

it.each([false, true])('keeps the MCP CallToolResult through SDK tool_result composition into real codemode (isError=%s)', async (isError) => {
  const sdk = await vi.importActual<typeof import('@earendil-works/pi-coding-agent')>('@earendil-works/pi-coding-agent')
  mocks.codemode.mockImplementation(sdk.createCodemodeExtension)
  const { resourceLoader } = await loader()
  const loaded = resourceLoader.getExtensions()
  const runner = new sdk.ExtensionRunner(loaded.extensions, loaded.runtime, root, sdk.SessionManager.inMemory(root),
    {} as ConstructorParameters<typeof sdk.ExtensionRunner>[4])
  const tool = loaded.extensions.find((entry) => entry.path === 'builtin:codemode')!.tools.get('codemode')!.definition
  const mcp = { ...definition('mcp__fixture__inspect'), outputSchema: Type.Object({}) }
  const noop = () => {}
  const getAllTools = vi.fn<ExtensionAPI['getAllTools']>(() => [{ ...mcp, exposure: 'codemode',
    sourceInfo: loaded.extensions.find((entry) => entry.path === 'builtin:mcp')!.sourceInfo }])
  // Real codemode reads pi.getAllTools lazily; bind inert SDK actions without starting a session.
  runner.bindCore({
    sendMessage: noop, sendUserMessage: noop, appendEntry: noop, appendUsage: noop, setSessionName: noop,
    getSessionName: () => undefined, setLabel: noop, getActiveTools: () => ['codemode'], getAllTools,
    getSettings: () => ({}), setActiveTools: noop, refreshTools: noop, getCommands: () => [],
    setModel: async () => false, getThinkingLevel: () => 'off', setThinkingLevel: noop
  }, {
    getModel: () => undefined, getScopedModels: () => [], isIdle: () => true, isProjectTrusted: () => false,
    getSignal: () => undefined, abort: noop, hasPendingMessages: () => false, shutdown: noop,
    getContextUsage: () => undefined, compact: noop, getSystemPrompt: () => ''
  })
  expect(getAllTools).not.toHaveBeenCalled()
  const image = { type: 'image' as const, mimeType: 'image/png', data: 'A'.repeat(200_000) }
  const value = { content: [{ type: 'text' as const, text: 'X'.repeat(80_000) }, image], structuredContent: { answer: 42 }, isError }
  const executeTool = vi.fn(async (name: string, args: Record<string, unknown>) => {
    const event = { ...eventWith(name, value.content), structuredContent: value, isError,
      toolCallId: 'outer/1', parentToolCallId: 'outer' } as ToolResultEvent
    const result = { content: event.content, details: event.details, structuredContent: value,
      ...await runner.emitToolResult(event) }
    expect(result.structuredContent).toBe(value)
    expect(result.isError).toBe(isError)
    expect((result.content[0] as { text: string }).text.length).toBe(64 * 1024)
    expect(result.content.some((part) => part.type === 'image')).toBe(false)
    expect(result.structuredContent).toHaveProperty('content.1', image)
    return { toolCall: { type: 'toolCall' as const, id: event.toolCallId, name, arguments: args }, result, isError }
  })
  const context = { modelRegistry: {}, tools: [mcp], executeTool,
    sessionManager: SessionManager.inMemory(root) } as unknown as ExtensionToolContext
  const result = await tool.execute('outer', { code: `
    const value = await tools.mcp__fixture__inspect({});
    return { answer: value.structuredContent.answer, length: value.content[0].text.length,
      imageBytes: value.content[1].data.length, isError: value.isError };
  ` }, undefined, undefined, context)
  expect(result.isError).not.toBe(true)
  const output = result.content.filter((part) => part.type === 'text').map((part) => part.text).join('\n')
  expect(output).toMatch(/"answer":\s*42/)
  expect(output).toMatch(/"length":\s*80000/)
  expect(output).toMatch(/"imageBytes":\s*200000/)
  expect(result.content.some((part) => part.type === 'image')).toBe(false)
  expect(output).not.toContain(image.data)
  expect(output).toMatch(new RegExp(`"isError":\\s*${isError}`))
  expect(getAllTools).toHaveBeenCalled()
  expect(executeTool).toHaveBeenCalledTimes(1)
})

it('projects the codemode final result once, retaining four static previews and bounded text/details', async () => {
  expect(await resultHandler('codemode')).toBeUndefined()
  const image = { type: 'image' as const, data: safePng, mimeType: 'image/png' }
  const event = eventWith('codemode', [
    { type: 'text', text: 'literal base64 text remains: ' + safePng }, ...Array.from({ length: 5 }, () => image),
    { type: 'text', text: 'X'.repeat(80_000) }
  ], { summary: 'S'.repeat(8_000), calls: Array.from({ length: 200 }, () => ({ status: 'ok', durationMs: 1, cost: 2 })) })
  const tool = await guardedTool(async () => event)
  const result = await tool.execute('outer', {}, undefined, undefined, contextWith({}))
  expect(result.usage).toBe(event.usage)
  expect(result.structuredContent).toBe(event.structuredContent)
  expect(result.content!.filter((part) => part.type === 'image')).toHaveLength(4)
  expect(result.content![0]).toEqual({ type: 'text', text: 'literal base64 text remains: ' + safePng })
  const details = result.details as { summary: string; calls: unknown[] }
  expect(details.summary).toHaveLength(4096)
  expect(details.calls).toHaveLength(128)
  expect(result.content!.filter((part) => part.type === 'text').reduce((sum, part) => sum + (part.type === 'text' ? part.text.length : 0), 0)).toBeLessThan(66_000)
})

function boundaryHarness(selection: string[] | undefined, initial: string[]) {
  const boundary = createPionNativeLoadoutBoundary(selection)
  const handlers = new Map<string, ((event: any) => unknown)[]>()
  let active = [...initial]
  const setActiveTools = vi.fn((names: string[]) => { active = [...names] })
  const getActiveTools = vi.fn(() => [...active])
  const pi = {
    getActiveTools, setActiveTools,
    on: (event: string, handler: (event: any) => unknown) => {
      handlers.set(event, [...(handlers.get(event) ?? []), handler])
      return () => {}
    }
  } as unknown as ExtensionAPI
  // SDK loads inline handlers after builtins; host initializes before binding.
  boundary.initialize(initial)
  boundary.capture(pi)
  boundary.declarations(pi)
  const emit = async (name: string, event: any = {}) => {
    let blocked: unknown
    for (const handler of handlers.get(name) ?? []) {
      const result = await handler(event)
      if (result) blocked = result
    }
    return blocked
  }
  return { emit, active: () => [...active], set: (names: string[]) => { active = [...names] }, setActiveTools, getActiveTools,
    call: (name: string, nested = false) => emit('tool_call', { toolName: name, input: {}, ...(nested ? { parentToolCallId: 'outer' } : {}) }),
    prompt: async () => {
      const event = { systemPromptOptions: { selectedTools: [...active] } }
      await emit('before_agent_start', event)
      return event.systemPromptOptions.selectedTools
    } }
}

it.each([{ selection: [] }, { selection: ['read'] }, { selection: ['-codemode', '-tool_search'] }])('blocks MCP helper autoactivation and every excluded nested call for $selection', async ({ selection }) => {
  const initial = selection.length === 0 ? ['extension_direct'] : selection[0] === 'read' ? ['read'] : ['read', 'bash', 'edit', 'write']
  const host = boundaryHarness(selection, initial)
  // Simulate MCP session_start autoactivation BEFORE the inline handlers run.
  host.set([...initial, 'codemode', 'tool_search', 'mcp__late__call'])
  await host.emit('session_start')
  expect(host.getActiveTools).toHaveBeenCalledOnce()
  expect(host.active()).toEqual(selection.length === 0 ? [] : initial)
  for (const name of ['codemode', 'tool_search', 'mcp__late__call', 'list_mcp_resources']) {
    expect(await host.call(name)).toMatchObject({ block: true })
    expect(await host.call(name, true)).toMatchObject({ block: true })
  }
  expect(await host.call('write', true)).toEqual(selection.length > 0 && selection[0] !== 'read' ? undefined : expect.objectContaining({ block: true }))
  // A later connected/replacement server and tree restoration cannot widen it.
  host.set(['read', 'codemode', 'mcp__replacement__call'])
  await host.emit('session_tree')
  expect(host.active()).toEqual(selection.length === 0 ? [] : ['read'])
  host.set(['read', 'codemode', 'mcp__delayed__call'])
  expect(await host.prompt()).toEqual(selection.length === 0 ? [] : ['read'])
})

it.each([{ selection: ['+codemode'] }, { selection: ['+grep'] }])('retains initial SDK coding permissions for modifier-only selection $selection', async ({ selection }) => {
  const initial = ['read', 'bash', 'edit', 'write', selection[0].slice(1)]
  const host = boundaryHarness(selection, initial)
  await host.emit('session_start')
  for (const name of initial) expect(await host.call(name, true)).toBeUndefined()
  expect(await host.call('mcp__unselected__write', true)).toMatchObject({ block: true })
  host.set(['read']) // a temporary hide, e.g. the existing plan guard
  expect(await host.prompt()).toEqual(['read'])
  expect(host.setActiveTools).not.toHaveBeenCalled()
})

it('uses SDK exact/* semantics for late MCP tools, with literal ? and ordered negative ceilings', async () => {
  const host = boundaryHarness(['read', 'codemode', 'mcp__docs__*', '-mcp__docs__delete*', '+mcp__docs__delete_one', '+mcp__x__get_?'], ['read', 'codemode'])
  for (const name of ['mcp__docs__get', 'mcp__docs__delete_one', 'mcp__x__get_?']) expect(await host.call(name, true)).toBeUndefined()
  for (const name of ['mcp__other__get', 'mcp__docs__delete_all', 'mcp__x__get_a', 'mcp__x__get_ab', 'write', 'tool_search']) expect(await host.call(name, true)).toMatchObject({ block: true })
  host.set(['read', 'mcp__docs__get', 'mcp__docs__delete_all'])
  expect(await host.prompt()).toEqual(['read', 'mcp__docs__get'])
})

it('resolves plain entries before modifiers and retains SDK re-added coding tools', async () => {
  const host = boundaryHarness(['-mcp__docs__*', 'mcp__docs__get', '-write', '+write'], ['read', 'write'])
  expect(await host.call('mcp__docs__get', true)).toMatchObject({ block: true })
  expect(await host.call('write', true)).toBeUndefined()
  expect(await host.call('edit', true)).toMatchObject({ block: true })
})

it('does not restrict normal native discovery without an explicit user loadout', async () => {
  const host = boundaryHarness(undefined, ['read', 'bash', 'edit', 'write'])
  host.set(['read', 'codemode', 'tool_search', 'mcp__late__get'])
  await host.emit('session_start')
  expect(await host.prompt()).toEqual(host.active())
  for (const name of host.active()) expect(await host.call(name, true)).toBeUndefined()
  expect(host.setActiveTools).not.toHaveBeenCalled()
})

it('treats SDK non-star syntax literally without disabling unrelated selected tools', async () => {
  const host = boundaryHarness(['read', 'mcp__docs__[ab]'], ['read'])
  expect(await host.call('mcp__docs__a', true)).toMatchObject({ block: true })
  expect(await host.call('mcp__docs__[ab]', true)).toBeUndefined()
  expect(await host.call('read')).toBeUndefined()
  expect(await host.prompt()).toEqual(['read'])
})

it('freezes each backend ceiling and never recaptures an expanded subset on reload', async () => {
  const first = boundaryHarness(['read'], ['read'])
  first.set(['read', 'codemode', 'mcp__late__get'])
  await first.emit('session_start')
  first.set(['read', 'write'])
  await first.emit('session_start')
  expect(await first.call('write', true)).toMatchObject({ block: true })
  const next = boundaryHarness(['+codemode'], ['read', 'bash', 'edit', 'write', 'codemode'])
  expect(await next.call('write', true)).toBeUndefined()
  expect(await first.call('codemode')).toMatchObject({ block: true })
})
