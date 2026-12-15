import { resolve, join } from 'node:path'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { duplexPair } from 'node:stream'
import * as policyPipe from '../../../src/host/policy-pipe'
import * as permissionRuntime from '../../../src/main/agent/permission-runtime'
import { ToolPermissionStore } from '../../../src/main/tool-permissions'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ExtensionAPI } from '@earendil-works/pi-coding-agent'
import { createPionRuntime, parseRuntimeArgs } from '../../../src/main/agent/runtime-host'
import * as capabilitySettings from '../../../src/main/capability-settings'
import * as capabilityCatalogue from '../../../src/main/capability-catalogue'
import * as capabilityMcp from '../../../src/main/agent/capability-mcp'
import * as nativeExtensions from '../../../src/main/agent/native-extensions'
import { DEFAULT_CAPABILITY_PREFERENCES } from '../../../src/shared/capability-settings'

const mocks = vi.hoisted(() => ({ services: vi.fn(), session: vi.fn(), runtime: vi.fn(), settings: vi.fn(), create: vi.fn(), open: vi.fn(), image: vi.fn(), auth: vi.fn() }))
vi.mock('@earendil-works/pi-coding-agent', async (original) => ({
  ...await original<typeof import('@earendil-works/pi-coding-agent')>(),
  createAgentSessionServices: mocks.services,
  createAgentSessionFromServices: mocks.session,
  createAgentSessionRuntime: mocks.runtime,
  SettingsManager: { create: mocks.settings },
  SessionManager: { create: mocks.create, open: mocks.open }
}))
vi.mock('../../../src/main/agent/image-generation', () => ({ createImageGenerationTool: mocks.image }))
const cwd = resolve('project')
const fakeSession = (sessionManager: unknown, getActiveToolNames = () => ['read', 'bash', 'edit', 'write']) => ({
  sessionManager, getActiveToolNames, subscribe: vi.fn(() => vi.fn()), dispose: vi.fn()
})
beforeEach(() => {
  vi.clearAllMocks()
  // These cases cover the no-preferences Pi activation path. Do not inherit
  // the running Oneiron instance's capability file or scan its real resources.
  vi.stubEnv('PION_CAPABILITY_SETTINGS_FILE', undefined)
  vi.stubEnv('PION_OWNED_PLAN_MODE_EXTENSION', undefined)
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', undefined)
  const manager = { getCwd: () => cwd, buildSessionContext: () => ({ messages: [] }),
    getEntries: () => [], getBranch: () => [], getEntry: () => undefined,
    getSessionId: () => 'mock-session', getSessionFile: () => undefined, appendMessage: vi.fn(),
    getHeader: () => ({ type: 'session', version: 3, id: 'mock-session', cwd, timestamp: '' }) }
  const settings = { getEnabledModels: () => [], getDefaultProvider: () => undefined, getDefaultModel: () => undefined, getDefaultTools: () => undefined, getSettings: () => ({}), applyOverrides: vi.fn(), getBlockImages: () => false, getTransport: () => 'sse' }
  mocks.create.mockReturnValue(manager)
  mocks.open.mockReturnValue(manager)
  mocks.settings.mockReturnValue(settings)
  mocks.auth.mockResolvedValue(undefined)
  mocks.image.mockImplementation((options) => ({
    name: 'oneiron_generate_image',
    // Exercise only the injected runtime boundary, not the real image API.
    execute: async (signal: AbortSignal) => options.getAuth({ signal, minOAuthValidityMs: 300_000 })
  }))
  // Each SDK replacement gets its own service/model runtime objects.
  mocks.services.mockImplementation(async () => ({ settingsManager: settings, modelRuntime: { getAuth: mocks.auth }, resourceLoader: { getExtensions: () => ({ extensions: [] }), getSkills: () => ({ skills: [] }) }, diagnostics: [] }))
  mocks.session.mockImplementation(async ({ sessionManager }) => ({ session: fakeSession(sessionManager), extensionsResult: {} }))
  mocks.runtime.mockImplementation(async (factory, target) => ({ ...await factory(target), dispose: vi.fn() }))
})
afterEach(() => { vi.unstubAllEnvs() })

it('carries compiled Plan restore/tree/replacement facts over the existing pipe into Bridge without tree RPCs', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-narrow-mode-'))
  // The owned entry need not be read back or carry a special basename.
  const extension = join(root, 'owned-plan.ts')
  const userExtension = join(root, 'user-plan.ts')
  vi.stubEnv('PION_OWNED_PLAN_MODE_EXTENSION', extension)
  const [server, clientStream] = duplexPair()
  const store = new ToolPermissionStore(() => root)
  const owner = policyPipe.attachPolicyOwnerPipe(server, { cwd, store, assertCurrent() {}, questions: async () => ({ timeoutMinutes: null }) })
  const connected = policyPipe.connectPermissionRuntimeChannel(clientStream)
  await Promise.all([owner.ready, connected.ready])
  const open = vi.spyOn(policyPipe, 'openPermissionRuntimeChannel').mockResolvedValue(connected.channel)
  const boundary = vi.spyOn(permissionRuntime, 'installPermissionExecutionBoundary').mockImplementation(() => ({ wrapTool: tool => tool }))
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '1')
  const manager = mocks.create()
  manager.getSessionFile = () => join(root, 'session.jsonl')
  let enabled = true
  manager.getBranch = () => enabled ? [{ type: 'custom', customType: 'plan-mode-state', data: { enabled: true } }] : []
  const install = (index: number, setActiveTools = vi.fn()) => {
    const factories = mocks.services.mock.calls[index][0].resourceLoaderOptions.extensionFactories
    const registered = new Map<string, Function>()
    const plan = factories.filter((item: any) => item.name === 'pion-owned-plan-mode')
    expect(plan).toHaveLength(1)
    expect(mocks.services.mock.calls[index][0].resourceLoaderOptions.additionalExtensionPaths).toEqual([userExtension])
    plan[0].factory({ on: (name: string, fn: Function) => registered.set(name, fn), registerCommand: vi.fn(),
      getAllTools: () => [{ name: 'read', sourceInfo: { source: 'builtin' } }],
      getActiveTools: () => ['read', 'write'], setActiveTools, appendEntry: vi.fn() })
    return registered
  }
  try {
    const initial = await createPionRuntime(['--mode', 'rpc', '--extension', extension, '--extension', userExtension], cwd)
    const hooks = install(0)
    expect(owner.readNativeMode()).toBeUndefined()
    await hooks.get('session_start')!({}, { sessionManager: manager })
    const fact = owner.readNativeMode()!
    expect(fact).toMatchObject({ mode: 'plan', sessionId: 'mock-session', revision: 1 })
    const client = { getEntries: vi.fn(() => { throw new Error('unexpected tree RPC') }),
      getCommands: vi.fn().mockRejectedValue(new Error('ordinary capability read failed')) }
    const backend = { key: 'key', cwd, client, sessionPath: manager.getSessionFile(),
      liveState: { backendId: 'backend' } }
    const bridge = Object.assign(Object.create(AgentBridge.prototype), { desiredModes: new Map(), policyPipes: new WeakMap([[client, owner]]) })
    const state = { sessionId: 'mock-session', sessionFile: manager.getSessionFile() }
    expect(bridge.readNativeModeFact(backend, state)).toBe('plan')
    Object.assign(backend, { capability: { epoch: {} } })
    bridge.getProjectTrust = () => ({ decision: 'trusted' })
    await expect(bridge.readCapabilityCommands(backend)).rejects.toThrow('ordinary capability read failed')
    expect(bridge.readNativeModeFact(backend, state)).toBe('plan')
    const target = { cwd, sessionPath: state.sessionFile, sessionId: state.sessionId, selectionRevision: 1 }
    Object.assign(bridge, { cachedNativeTaskScope: () => ({ backendId: 'backend' }), existingNativeBackend: () => backend,
      nativeBackendAvailable: () => true, sessionInfoScopeOwned: () => true, historyRevision: 1,
      sessionSelectionGeneration: 1, activeCwd: cwd, activeSessionPath: state.sessionFile, getActiveBackend: () => backend,
      getProjectTrust: () => ({ decision: 'trusted' }), yoloSessions: new Set(),
      win: { isDestroyed: () => false, webContents: { isDestroyed: () => false, mainFrame: { detached: false } } },
      sessionInfoSnapshots: new WeakMap([[backend, { revision: 1, info: state }]]) })
    const modeLease = bridge.captureNativeModeControl(target, () => {})!
    expect(modeLease.read().mode).toBe('plan')
    // Ordinary appends leave this single fact valid; no leaf equality gate.
    expect(bridge.readNativeModeFact(backend, state)).toBe('plan')
    enabled = false
    await hooks.get('session_tree')!({}, { sessionManager: manager })
    expect(bridge.readNativeModeFact(backend, state)).toBe('build')
    expect(modeLease.read().mode).toBe('build')
    expect(bridge.readNativeModeFact(backend, { ...state, sessionId: 'other' })).toBeUndefined()
    await hooks.get('session_shutdown')!({}, { sessionManager: manager })
    expect(owner.readNativeMode()).toBeUndefined()
    expect(bridge.readNativeModeFact(backend, state)).toBeUndefined()
    expect(modeLease.read().mode).toBeNull()
    enabled = true
    const failedReload = install(0, vi.fn(() => { throw new Error('reload tools failed') }))
    await expect(failedReload.get('session_start')!({}, { sessionManager: manager })).rejects.toThrow('reload tools failed')
    expect(owner.readNativeMode()).toBeUndefined()
    expect(bridge.readNativeModeFact(backend, state)).toBeUndefined()
    await failedReload.get('session_shutdown')!({}, { sessionManager: manager })
    await install(0).get('session_start')!({}, { sessionManager: manager })
    const reloaded = owner.readNativeMode()!
    expect(reloaded.runtimeId).toBe(fact.runtimeId)
    expect(modeLease.read().mode).toBe('plan')
    enabled = false
    await hooks.get('session_tree')!({}, { sessionManager: manager })
    expect(owner.readNativeMode()).toEqual(reloaded)
    initial.session.dispose()
    const [factory, runtimeTarget] = mocks.runtime.mock.calls[0]
    await factory(runtimeTarget)
    expect(owner.readNativeMode()).toBeUndefined()
    expect(modeLease.read().mode).toBeNull()
    enabled = true
    await hooks.get('session_start')!({}, { sessionManager: manager })
    expect(owner.readNativeMode()).toBeUndefined()
    await install(1).get('session_start')!({}, { sessionManager: manager })
    const next = owner.readNativeMode()!
    expect(next.runtimeId).not.toBe(fact.runtimeId)
    // Runtime replacement publishes directly; capability metadata stays absent.
    expect(bridge.readNativeModeFact(backend, state)).toBe('plan')
    expect(modeLease.read().mode).toBe('plan')
    const nextClient = { ...client }
    backend.client = nextClient
    expect(bridge.readNativeModeFact(backend, state)).toBeUndefined()
    bridge.policyPipes.set(nextClient, owner)
    expect(bridge.readNativeModeFact(backend, state)).toBe('plan')
    backend.cwd = `${cwd}-other`
    expect(bridge.readNativeModeFact(backend, state)).toBeUndefined()
    backend.cwd = cwd
    backend.sessionPath = join(root, 'other.jsonl')
    expect(bridge.readNativeModeFact(backend, state)).toBeUndefined()
    expect(client.getEntries).not.toHaveBeenCalled()
    expect(mocks.runtime).toHaveBeenCalledOnce()
    expect(mocks.auth).not.toHaveBeenCalled()
  } finally {
    open.mockRestore(); boundary.mockRestore()
    await connected.channel.shutdown()
    await owner.confirmProcessExit()
    server.destroy(); clientStream.destroy()
    await store.shutdown()
    await rm(root, { recursive: true, force: true })
  }
})

it('leaves the CLI plan entry untouched without the private policy pipe', async () => {
  const extension = resolve(cwd, 'ordinary-plan.ts')
  vi.stubEnv('PION_OWNED_PLAN_MODE_EXTENSION', extension)
  await createPionRuntime(['--mode', 'rpc', '--extension', extension], cwd)
  const options = mocks.services.mock.calls[0][0].resourceLoaderOptions
  expect(options.additionalExtensionPaths).toEqual([extension])
  expect(options.extensionFactories.some((item: any) => item.name === 'pion-owned-plan-mode')).toBe(false)
})

it.each([
  { args: [], paths: [] },
  { args: ['--extension', './worker.ts'], paths: [resolve(cwd, 'worker.ts')] },
  { args: ['--no-extensions', '--no-skills', '--tools', 'read,grep'], paths: [] }
])('leaves inherited owned Plan metadata inert when this invocation has no Plan entry: $args', async ({ args, paths }) => {
  vi.stubEnv('PION_OWNED_PLAN_MODE_EXTENSION', resolve(cwd, 'parent-owned-plan.ts'))
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '1')
  const open = vi.spyOn(policyPipe, 'openPermissionRuntimeChannel').mockResolvedValue({
    publishNativeMode: vi.fn(), shutdown: vi.fn(), retire: vi.fn()
  } as any)
  const boundary = vi.spyOn(permissionRuntime, 'installPermissionExecutionBoundary').mockImplementation(() => ({ wrapTool: tool => tool }))
  try {
    await createPionRuntime(['--mode', 'rpc', ...args], cwd)
    const options = mocks.services.mock.calls[0][0].resourceLoaderOptions
    expect(options.additionalExtensionPaths).toEqual(paths)
    expect(options.extensionFactories.some((item: any) => item.name === 'pion-owned-plan-mode')).toBe(false)
  } finally { open.mockRestore(); boundary.mockRestore() }
})

it('parses only the private RPC arguments and fails closed on unknown flags', () => {
  expect(parseRuntimeArgs(['--mode', 'rpc', '--no-approve', '--extension', './permissions.ts'], cwd)).toMatchObject({ approved: false, extensions: [resolve(cwd, 'permissions.ts')] })
  expect(() => parseRuntimeArgs(['--session'], cwd)).toThrow(/Missing/)
  expect(() => parseRuntimeArgs(['--mode', 'print'], cwd)).toThrow(/RPC/)
  expect(() => parseRuntimeArgs(['--unexpected'], cwd)).toThrow(/Unsupported/)
})

it('injects a compiled SDK tool, preserves trust gating, and recreates tools for replacement sessions', async () => {
  const initial = await createPionRuntime(['--mode', 'rpc', '--no-approve', '--extension', './permissions.ts'], cwd)
  expect(mocks.settings).toHaveBeenCalledWith(cwd, expect.any(String), { projectTrusted: false })
  expect(mocks.session).toHaveBeenCalledWith(expect.objectContaining({ customTools: [expect.objectContaining({ name: 'oneiron_ask_user' }), expect.objectContaining({ name: 'oneiron_subagents' }), expect.objectContaining({ name: 'oneiron_generate_image' })] }))
  expect(mocks.image).toHaveBeenCalledWith({ cwd, getAuth: expect.any(Function) })
  expect(mocks.auth).not.toHaveBeenCalled()
  expect(mocks.services).toHaveBeenCalledWith(expect.objectContaining({ resourceLoaderOptions: { additionalExtensionPaths: [resolve(cwd, 'permissions.ts')], extensionFactories: [
    expect.objectContaining({ name: 'codemode', builtin: true, replaceable: true }),
    expect.objectContaining({ name: 'tool-search', builtin: true, replaceable: true }),
    expect.objectContaining({ name: 'mcp', builtin: true, replaceable: true }),
    expect.any(Function), expect.objectContaining({ name: 'pion-subagents', factory: expect.any(Function) }),
    expect.any(Function), expect.any(Function),
    expect.objectContaining({ name: 'pion-message-identities', factory: expect.any(Function) }),
    expect.objectContaining({ name: 'pion-conversation-timing', factory: expect.any(Function) })
  ] } }))
  const [factory, target] = mocks.runtime.mock.calls[0]
  // Match SDK teardownCurrent: disposal precedes replacement factory invocation.
  initial.session.dispose()
  await factory({ ...target, sessionStartEvent: { reason: 'new' } })
  expect(mocks.session).toHaveBeenCalledTimes(2)
  expect(mocks.image).toHaveBeenCalledTimes(2)
  const firstFactories = mocks.services.mock.calls[0][0].resourceLoaderOptions.extensionFactories
  const nextFactories = mocks.services.mock.calls[1][0].resourceLoaderOptions.extensionFactories
  for (let index = 0; index < 3; index++) {
    expect(nextFactories[index]).not.toBe(firstFactories[index])
    expect(nextFactories[index].factory).not.toBe(firstFactories[index].factory)
  }
  for (const index of [3, 5]) expect(nextFactories[index]).not.toBe(firstFactories[index])
  const firstImage = mocks.session.mock.calls[0][0].customTools[2]
  const secondImage = mocks.session.mock.calls[1][0].customTools[2]
  expect(secondImage).not.toBe(firstImage)
  expect(mocks.auth).not.toHaveBeenCalled()
  await expect(factory({ ...target, cwd: resolve('other-project') })).rejects.toThrow(/跨项目/)
  await expect(factory({ ...target, sessionManager: { ...target.sessionManager, getCwd: () => resolve('other-project') } })).rejects.toThrow(/跨项目/)
  expect(mocks.image).toHaveBeenCalledTimes(2)
})

it('only installs automatic naming for opted-in new interactive sessions', async () => {
  for (const [args, enabled] of [
    [['--auto-name'], true],
    [['--auto-name', '--session', 'saved.jsonl'], false],
    [['--auto-name', '--no-extensions'], false]
  ] as const) {
    const runtime = await createPionRuntime(['--mode', 'rpc', ...args], cwd)
    const factories = mocks.services.mock.lastCall![0].resourceLoaderOptions.extensionFactories
    expect(factories.some((item: { name?: string }) => item.name === 'pion-session-auto-name')).toBe(enabled)
    runtime.session.dispose()
  }
})

it('restores the timing append wrapper before rebuilding a session', async () => {
  const manager = mocks.create()
  const baseAppend = manager.appendMessage
  const initial = await createPionRuntime(['--mode', 'rpc'], cwd)
  const firstAppend = manager.appendMessage
  expect(firstAppend).not.toBe(baseAppend)
  initial.session.dispose()
  expect(manager.appendMessage).toBe(baseAppend)
  const [factory, target] = mocks.runtime.mock.calls[0]
  const replacement = await factory(target)
  expect(manager.appendMessage).not.toBe(baseAppend)
  expect(manager.appendMessage).not.toBe(firstAppend)
  replacement.session.dispose()
  expect(manager.appendMessage).toBe(baseAppend)
  expect(mocks.auth).not.toHaveBeenCalled()
})

it('captures each backend’s own model runtime and only resolves Codex OAuth when the image tool executes', async () => {
  const initial = await createPionRuntime(['--mode', 'rpc', '--approve'], cwd)
  const [factory, target] = mocks.runtime.mock.calls[0]
  const nextAuth = vi.fn().mockResolvedValue(undefined)
  const services = await mocks.services.mock.results[0].value
  const nextModels = { getAuth: nextAuth }
  mocks.services.mockResolvedValue({ ...services, modelRuntime: nextModels })
  initial.session.dispose()
  await factory({ ...target, sessionStartEvent: { reason: 'resume' } })
  expect(mocks.auth).not.toHaveBeenCalled()
  expect(nextAuth).not.toHaveBeenCalled()
  const signal = new AbortController().signal
  await mocks.session.mock.calls[0][0].customTools[2].execute(signal)
  expect(mocks.auth).toHaveBeenCalledWith('openai-codex', { signal, minOAuthValidityMs: 300_000 })
  expect(nextAuth).not.toHaveBeenCalled()
  await mocks.session.mock.calls[1][0].customTools[2].execute(signal)
  expect(nextAuth).toHaveBeenCalledWith('openai-codex', { signal, minOAuthValidityMs: 300_000 })
  expect(mocks.auth).toHaveBeenCalledTimes(1)
  expect(mocks.auth.mock.contexts[0]).toBe(services.modelRuntime)
  expect(mocks.auth.mock.contexts[0]).toHaveProperty('getAuth', mocks.auth)
  expect(nextAuth.mock.contexts[0]).toBe(nextModels)
})

it.each([
  { selection: undefined }, { selection: [] }, { selection: ['read'] },
  { selection: ['-codemode', '-tool_search'] }, { selection: ['+codemode', '+tool_search'] }
])('delegates default activation to Pi without overriding settings ($selection)', async ({ selection }) => {
  const settings = mocks.settings()
  const raw = selection === undefined ? {} : { defaultTools: selection }
  settings.getSettings = () => raw
  const getDefaultTools = vi.fn(() => selection)
  settings.getDefaultTools = getDefaultTools
  // Present registered native helpers: the removed host policy would force
  // +codemode/+tool_search for an undefined loadout even before MCP connects.
  mocks.services.mockResolvedValue({
    settingsManager: settings, modelRuntime: { getAuth: mocks.auth }, diagnostics: [],
    resourceLoader: { getExtensions: () => ({ extensions: [
      { path: 'builtin:codemode', tools: new Map([['codemode', { definition: { name: 'codemode' } }]]) },
      { path: 'builtin:tool-search', tools: new Map([['tool_search', { definition: { name: 'tool_search' } }]]) }
    ] }) }
  })
  await createPionRuntime(['--mode', 'rpc'], cwd)
  expect(settings.applyOverrides).not.toHaveBeenCalled()
  expect(settings.getSettings()).toEqual(raw)
  expect(getDefaultTools).not.toHaveBeenCalled()
  expect(mocks.services.mock.calls[0][0].settingsManager).toBe(settings)
  expect(mocks.session.mock.calls[0][0]).not.toHaveProperty('tools')
  expect(mocks.session.mock.calls[0][0]).not.toHaveProperty('noTools')
})

it('freezes raw explicit loadouts before RPC MCP lifecycle binding', async () => {
  const settings = mocks.settings()
  settings.getSettings = () => ({ defaultTools: ['+codemode', '+mcp__docs__*', '-mcp__docs__delete*'] })
  settings.getDefaultTools = () => ['codemode', 'mcp__docs__*']
  const initial = ['read', 'bash', 'edit', 'write', 'codemode']
  const getActiveToolNames = vi.fn(() => [...initial])
  mocks.session.mockResolvedValue({ session: fakeSession(mocks.create(), getActiveToolNames), extensionsResult: {} })
  await createPionRuntime(['--mode', 'rpc'], cwd)
  expect(settings.applyOverrides).not.toHaveBeenCalled()
  expect(getActiveToolNames).toHaveBeenCalledTimes(1)
  const factories = mocks.services.mock.calls[0][0].resourceLoaderOptions.extensionFactories
  const handlers = new Map<string, (event: any) => unknown>()
  const pi = {
    getActiveTools: () => ['read', 'codemode', 'tool_search', 'mcp__other__get'],
    setActiveTools: vi.fn(),
    on: (name: string, handler: (event: any) => unknown) => { handlers.set(name, handler); return () => {} }
  }
  factories[3](pi) // execution gate
  factories[5](pi) // no-policy declaration lifecycle
  // Binding after creation sees an MCP-expanded loadout; it cannot recapture it.
  handlers.get('session_start')!({ reason: 'startup' })
  const call = (toolName: string) => handlers.get('tool_call')!({ toolName, input: {}, parentToolCallId: 'codemode/1' })
  expect(call('write')).toBeUndefined()
  expect(call('mcp__docs__get')).toBeUndefined()
  expect(call('mcp__docs__delete_all')).toMatchObject({ block: true })
  expect(call('mcp__other__get')).toMatchObject({ block: true })
  expect(call('tool_search')).toMatchObject({ block: true })
})

it('uses capability lifecycle declarations and the single ceiling gate without duplicate loadout hooks', async () => {
  vi.stubEnv('PION_CAPABILITY_SETTINGS_FILE', '/fixture/capabilities.json')
  const settings = mocks.settings()
  settings.getSettings = () => ({ defaultTools: ['read'] })
  settings.getDefaultTools = () => ['read']
  const loadout = nativeExtensions.createPionNativeLoadoutBoundary(['read'])
  const spies = [
    vi.spyOn(capabilitySettings, 'readCapabilityPreferences').mockResolvedValue(DEFAULT_CAPABILITY_PREFERENCES),
    vi.spyOn(capabilityCatalogue, 'readCapabilityResources').mockResolvedValue({ catalogueRevision: 'fixture', items: [], notices: [],
      extensionPaths: [], skillPaths: [], promptPaths: [], themePaths: [] }),
    vi.spyOn(capabilityMcp, 'loadCapabilityMcpConfiguration').mockReturnValue({ config: { servers: [], errors: [] }, items: [], notices: [] }),
    vi.spyOn(nativeExtensions, 'createPionNativeLoadoutBoundary').mockReturnValue(loadout)
  ]
  try {
    await createPionRuntime(['--mode', 'rpc'], cwd)
    const factories = mocks.services.mock.calls[0][0].resourceLoaderOptions.extensionFactories
    expect(factories).not.toContain(loadout.capture)
    expect(factories).not.toContain(loadout.declarations)
    let active = ['read', 'write']
    const handlers = new Map<string, (...args: any[]) => unknown>()
    const policy = factories.find((entry: { name?: string }) => entry.name === 'pion-capability-policy')
    policy.factory({ registerCommand: vi.fn(), getMcpServers: () => [],
      getActiveTools: () => [...active], setActiveTools: (names: string[]) => { active = [...names] },
      getAllTools: () => ['read', 'write'].map(name => ({ name, exposure: 'direct',
        sourceInfo: { path: `builtin:${name}`, source: 'builtin', scope: 'temporary', origin: 'top-level' } })),
      on: (name: string, handler: (...args: any[]) => unknown) => { handlers.set(name, handler) }
    } as unknown as ExtensionAPI)
    const allowed = vi.spyOn(loadout, 'allowed')
    expect(handlers.get('tool_call')!({ toolName: 'read' })).toBeUndefined()
    expect(allowed).toHaveBeenCalledExactlyOnceWith('read')
    allowed.mockClear()
    expect(handlers.get('tool_call')!({ toolName: 'write' })).toMatchObject({ block: true })
    expect(allowed).toHaveBeenCalledExactlyOnceWith('write')
    for (const type of ['session_start', 'session_tree', 'before_agent_start']) {
      active = ['read', 'write'] // Simulate an SDK registry/branch loadout refresh.
      const event = { systemPromptOptions: { selectedTools: [...active] } }
      const ctx = { sessionManager: { getBranch: () => [] } }
      handlers.get(type)!(event, ctx)
      expect(active).toEqual(['read'])
      if (type === 'before_agent_start') expect(event.systemPromptOptions.selectedTools).toEqual(['read'])
      active = [] // A user-hidden/empty subset remains empty across every hook.
      handlers.get(type)!(event, ctx)
      expect(active).toEqual([])
    }
  } finally { spies.forEach(spy => spy.mockRestore()) }
})

it('rejects a stored session from another project before creating services or tools', async () => {
  mocks.open.mockReturnValue({ getCwd: () => resolve('other-project') })
  await expect(createPionRuntime(['--mode', 'rpc', '--session', 'foreign.jsonl'], cwd)).rejects.toThrow('不匹配')
  expect(mocks.services).not.toHaveBeenCalled()
  expect(mocks.image).not.toHaveBeenCalled()
  expect(mocks.auth).not.toHaveBeenCalled()
})
