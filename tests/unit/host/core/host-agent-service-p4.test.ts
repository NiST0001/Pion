import { lstat, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { RpcClient } from '@earendil-works/pi-coding-agent'
import { ProviderAuthService } from '../../../../src/main/provider-auth'
import { openAgentService } from '../../../../src/host/agent-service'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { CommandRunner } from '../../../../src/main/command-runner'
import { VerificationService } from '../../../../src/main/verification'
import { SessionOrganizationStore } from '../../../../src/main/session-organization'
import { SubagentSettingsStore } from '../../../../src/main/subagent-settings'
import { AppSettings } from '../../../../src/main/app-settings'
import { UsageLedger } from '../../../../src/main/usage-ledger'
import type { NativeModelCatalogMetadata } from '../../../../src/host/native/business/model-catalog'

const catalogPorts = vi.hoisted(() => ({ read: vi.fn(), retire: vi.fn(), shutdown: vi.fn() }))
vi.mock('../../../../src/host/native/business/model-catalog', async importOriginal => ({
  ...await importOriginal<typeof import('../../../../src/host/native/business/model-catalog')>(),
  createNativeModelCatalog: vi.fn(() => catalogPorts)
}))
beforeEach(() => {
  catalogPorts.read.mockReset().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json', providers: [], models: [] })
  catalogPorts.retire.mockReset()
  catalogPorts.shutdown.mockReset().mockResolvedValue(undefined)
})
import { AGENT_METHODS, parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { AGENT_READ_ONLY_METHODS } from '../../../../src/host/agent-read-only'
import type { NativeBusinessRequest } from '../../../../src/shared/desktop-protocol/native-business'

const roots: string[] = []
afterEach(async () => { vi.restoreAllMocks(); await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true }))) })
async function open(readOnly = false) {
  const root = await mkdtemp(join(tmpdir(), 'pion-p4-integration-')); roots.push(root)
  const paths = { userData: join(root, 'profile'), sdkAgentDir: join(root, 'unopened-sdk'),
    nodeExecutable: join(root, 'absent-node'), runtimeEntry: join(root, 'absent-runtime'), readOnly }
  // Every exercised Git/verification execution is a mock; unexpected process dispatch fails.
  vi.spyOn(CommandRunner.prototype, 'run').mockRejectedValue(new Error('Actual exec forbidden in integration fixture'))
  return { root, paths, service: await openAgentService(paths, () => {}) }
}
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
const wire = (params: NativeBusinessRequest) => ({ kind: 'request' as const, id: 1, method: 'business.request' as const, params })

it.each([true, false])('applies the persisted interactive background preference %s after successful startup', async enabled => {
  const root = await mkdtemp(join(tmpdir(), 'pion-p4-usage-startup-')); roots.push(root)
  const userData = join(root, 'profile')
  await mkdir(userData)
  await writeFile(join(userData, 'pion-settings.json'), JSON.stringify({ usageBackgroundCollectionEnabled: enabled, usageBillingStartDay: 23 }))
  const background = vi.spyOn(UsageLedger.prototype, 'setBackgroundCollectionEnabled')
  const overview = vi.spyOn(UsageLedger.prototype, 'getOverview')
  const service = await openAgentService({ userData, sdkAgentDir: join(root, 'sdk'),
    nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'runtime') }, () => {})
  try {
    expect(background).toHaveBeenCalledExactlyOnceWith(enabled)
    expect(overview).not.toHaveBeenCalled()
    expect(catalogPorts.read).not.toHaveBeenCalled()
    await expect(service.request(wire({ domain: 'usage', operation: 'settings', target: null, args: {}, intentRevision: 1 })))
      .resolves.toMatchObject({ payload: { backgroundCollectionEnabled: enabled, startDay: 23 } })
    await service.request(wire({ domain: 'usage', operation: 'setStartDay', target: null, args: { startDay: 31 }, intentRevision: 2 }))
    expect(JSON.parse(await readFile(join(userData, 'pion-settings.json'), 'utf8'))).toMatchObject({
      usageBackgroundCollectionEnabled: enabled, usageBillingStartDay: 31 })
    await service.request(wire({ domain: 'usage', operation: 'setBackgroundCollection', target: null,
      args: { enabled: !enabled }, intentRevision: 3 }))
    expect(background).toHaveBeenLastCalledWith(!enabled)
    expect(JSON.parse(await readFile(join(userData, 'pion-settings.json'), 'utf8'))).toMatchObject({
      usageBackgroundCollectionEnabled: !enabled, usageBillingStartDay: 31 })
  } finally { await service.shutdown() }
})

it('leaves startup background collection disabled for readonly and failed settings reads', async () => {
  const background = vi.spyOn(UsageLedger.prototype, 'setBackgroundCollectionEnabled')
  const h = await open(true)
  await h.service.shutdown()
  expect(background).not.toHaveBeenCalled()
  vi.spyOn(AppSettings.prototype, 'load').mockRejectedValue(new Error('settings unreadable'))
  await expect(open()).rejects.toThrow('initialization')
  expect(background).not.toHaveBeenCalled()
  expect(catalogPorts.read).not.toHaveBeenCalled()
})

it('shares one complete catalog snapshot across provider and subagent ports and pages without rereading', async () => {
  const metadata: NativeModelCatalogMetadata = { source: 'fixed-sdk-builtin-and-models-json',
    providers: [{ id: 'new-provider', name: 'New display name', configured: 'unknown' }],
    models: [{ provider: 'new-provider', id: 'new-model', name: 'New model display', api: 'new-api', transport: 'new-api',
      reasoning: false, contextWindow: 100, maxTokens: 10, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } }] }
  catalogPorts.read.mockResolvedValue(metadata)
  vi.spyOn(AgentBridge.prototype, 'readNativeExistingSubagentModels').mockReturnValue(null)
  const h = await open()
  try {
    const request = (operation: string, args: unknown, intentRevision: number) =>
      h.service.request(wire({ domain: 'models', operation, args, target: null, intentRevision }))
    const initial = await request('snapshot', {}, 1) as { payload: { pagination: { snapshotId: string } } }
    expect(initial).toMatchObject({ payload: { providers: [{ id: 'new-provider', name: 'New display name', visible: true, configured: 'unknown' }],
      subagentModels: [{ provider: 'new-provider', id: 'new-model' }], models: [] } })
    expect(catalogPorts.read).toHaveBeenCalledOnce()
    await expect(request('pageSnapshot', { snapshotId: initial.payload.pagination.snapshotId, provider: 'new-provider', providerOffset: 0, modelOffset: 0 }, 2))
      .resolves.toMatchObject({ payload: { catalog: { models: [{ provider: 'new-provider', api: 'new-api' }] } } })
    expect(catalogPorts.read).toHaveBeenCalledOnce()
    await expect(request('setProviderVisible', { provider: 'new-provider', visible: false }, 3))
      .resolves.toMatchObject({ payload: { providers: [{ id: 'new-provider', visible: false }], subagentModels: [{ provider: 'new-provider', id: 'new-model' }] } })
    expect(JSON.parse(await readFile(join(h.paths.userData, 'pion-provider-visibility.json'), 'utf8')))
      .toEqual({ version: 1, disabledProviderIds: ['new-provider'] })
  } finally { await h.service.shutdown() }
})

it('retires catalog publication and waits for the actual metadata read and catalog shutdown', async () => {
  const metadata = deferred<NativeModelCatalogMetadata>()
  const entered = deferred<void>(), catalogClose = deferred<void>()
  catalogPorts.read.mockImplementation(() => { entered.resolve(); return metadata.promise })
  catalogPorts.shutdown.mockReturnValue(catalogClose.promise)
  const h = await open()
  try {
    const request = h.service.request(wire({ domain: 'models', operation: 'snapshot', args: {}, target: null, intentRevision: 1 }))
    const rejected = expect(request).rejects.toThrow()
    await entered.promise
    const closing = h.service.shutdown()
    await vi.waitFor(() => expect(catalogPorts.retire).toHaveBeenCalled())
    expect(catalogPorts.shutdown).not.toHaveBeenCalled()
    let closed = false
    void closing.then(() => { closed = true }, () => { closed = true })
    metadata.resolve({ source: 'fixed-sdk-builtin-and-models-json', providers: [], models: [] })
    await rejected
    await vi.waitFor(() => expect(catalogPorts.shutdown).toHaveBeenCalledOnce())
    expect(closed).toBe(false)
    catalogClose.resolve(); await closing
    await expect(lstat(join(h.paths.userData, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { metadata.resolve({ source: 'fixed-sdk-builtin-and-models-json', providers: [], models: [] }); catalogClose.resolve(); await h.service.shutdown() }
})

it('strictly exposes a single business route and keeps all business outside the explicit readonly gate', async () => {
  expect(AGENT_METHODS).toContain('business.request')
  expect(AGENT_READ_ONLY_METHODS).toEqual([
    'display.read', 'display.collections', 'control.status', 'session.list', 'session.state', 'session.entries',
    'session.history.page', 'session.history.index', 'permission.pending', 'question.pending'
  ])
  expect(AGENT_READ_ONLY_METHODS).not.toContain('business.request')
  const params: NativeBusinessRequest = { domain: 'usage', operation: 'settings', target: null, args: {}, intentRevision: 1 }
  expect(parseAgentRequest(JSON.stringify(wire(params)))).toEqual(wire(params))
  for (const value of [{ ...params, extra: true }, { ...params, intentRevision: 0 }, { ...params, args: { ipcChannel: 'anything' } }]) {
    expect(() => parseAgentRequest(JSON.stringify(wire(value)))).toThrow()
  }
  const h = await open(true)
  try {
    for (const domain of ['models', 'capabilities', 'tasks', 'git', 'workflows', 'sessions', 'usage', 'commands'] as const) {
      await expect(h.service.request(wire({ ...params, domain }))).rejects.toThrow('Read-only method rejected')
    }
    await expect(lstat(h.paths.sdkAgentDir)).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { await h.service.shutdown() }
})

it('composes all eight domains with cache-only metadata and explicit auth port availability', async () => {
  const background = vi.spyOn(UsageLedger.prototype, 'setBackgroundCollectionEnabled')
  const sdkStart = vi.spyOn(RpcClient.prototype, 'start').mockRejectedValue(new Error('SDK start forbidden in metadata fixture'))
  const authFactory = vi.spyOn(ProviderAuthService, 'forAgentDir').mockImplementation(() => { throw new Error('Auth factory forbidden in metadata fixture') })
  const authLogin = vi.spyOn(AgentBridge.prototype, 'loginModelProvider').mockRejectedValue(new Error('Auth login forbidden in metadata fixture'))
  const authLogout = vi.spyOn(AgentBridge.prototype, 'logoutModelProvider').mockRejectedValue(new Error('Auth logout forbidden in metadata fixture'))
  const h = await open()
  expect(background).toHaveBeenCalledExactlyOnceWith(true)
  const target = { cwd: h.root, sessionPath: null, sessionId: null, selectionRevision: 1 }
  const discovered = vi.spyOn(AgentBridge.prototype, 'listSessions').mockResolvedValue([
    { projectCwd: h.root, path: join(h.root, 'session.jsonl'), id: 'session', preview: '', timestamp: '2025-01-01', mtime: 1, messageCount: 0 }
  ])
  const verification = vi.spyOn(VerificationService.prototype, 'listRuns').mockReturnValue([])
  const models = vi.spyOn(AgentBridge.prototype, 'captureNativeModelControl').mockReturnValue(null)
  try {
    await h.service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target } })
    const business = (domain: NativeBusinessRequest['domain'], operation: string, args: unknown = {}, scoped = true) =>
      h.service.request(wire({ domain, operation, args, target: scoped ? target : null, intentRevision: 1 }))
    await expect(business('usage', 'settings', {}, false)).resolves.toMatchObject({ domain: 'usage', payload: { backgroundCollectionEnabled: true } })
    await expect(business('capabilities', 'question.get')).resolves.toMatchObject({ domain: 'capabilities', payload: { timeoutMinutes: 10 } })
    await expect(business('tasks', 'snapshot')).resolves.toMatchObject({ domain: 'tasks', payload: { status: 'unavailable', reason: 'scope-unverified' } })
    await expect(business('models', 'snapshot')).resolves.toMatchObject({ domain: 'models', payload: {
      availability: 'unavailable', catalogAvailability: 'available', providersAvailability: 'available', subagentModelsAvailability: 'available',
      subagents: { defaultModel: null }, authentication: 'available'
    } })
    expect(models).toHaveBeenCalledWith(target, expect.any(Function))
    // Global auth metadata stays lazy; Linux composes the normal system opener
    // without probing or launching it.
    await expect(business('models', 'authState', {}, false)).resolves.toMatchObject({ payload: {
      availability: 'available', scope: 'global', phase: 'idle', actualPending: false,
      operationId: null, providersAvailability: 'unavailable', providers: [], links: [],
      openUrlAvailability: process.platform === 'linux' ? 'available' : 'unsupported'
    } })
    expect(CommandRunner.prototype.run).not.toHaveBeenCalled()
    await expect(business('models', 'openAuthUrl', { operationId: 'absent-operation', linkId: 'absent-link' }, false))
      .rejects.toThrow()
    await expect(business('commands', 'list')).resolves.toMatchObject({ domain: 'commands', payload: {
      status: 'display', commands: expect.any(Array)
    } })
    await expect(business('sessions', 'snapshot')).resolves.toMatchObject({ domain: 'sessions', payload: { cwd: h.root } })
    expect(discovered).toHaveBeenCalledWith(h.root)
    await expect(business('workflows', 'verification.list')).resolves.toMatchObject({ domain: 'workflows', payload: { runs: [] } })
    expect(verification).toHaveBeenCalledWith(h.root, undefined)
    await expect(business('workflows', 'workflow.list')).rejects.toThrow(/unsupported/i)
    // Domain parse runs before any Git port. No live Git command runs here.
    await expect(business('git', 'status', { cwd: '/foreign' })).rejects.toThrow()
    expect(CommandRunner.prototype.run).not.toHaveBeenCalled()
    for (const spy of [sdkStart, authFactory, authLogin, authLogout]) expect(spy).not.toHaveBeenCalled()
    await expect(lstat(h.paths.sdkAgentDir)).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { await h.service.shutdown() }
})

it('materializes public model metadata and persists visibility through the real display store only', async () => {
  catalogPorts.read.mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json',
    providers: [{ id: 'fixture', name: 'Fixture display', configured: 'unknown' }],
    models: [{ provider: 'fixture', id: 'exact', name: 'Exact display', api: 'fixture-api', transport: 'fixture-api',
      reasoning: true, contextWindow: 100, maxTokens: 10, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } }] })
  const h = await open()
  const target = { cwd: h.root, sessionPath: null, sessionId: null, selectionRevision: 1 }
  let materialized = false
  const model = { provider: 'fixture', id: 'exact', transport: 'fixture-api', reasoning: true }
  const setModel = vi.fn(), setThinking = vi.fn()
  vi.spyOn(AgentBridge.prototype, 'captureNativeModelControl').mockReturnValue({
    backendId: 'display-fact', assertCurrent() {},
    async read() { materialized = true; return { models: [model], selected: model, thinkingLevels: ['off'], thinking: 'off' } },
    setModel, setThinking
  })
  vi.spyOn(AgentBridge.prototype, 'readNativeExistingSubagentModels').mockImplementation(() => {
    expect(materialized).toBe(true)
    return [{ provider: model.provider, id: model.id }]
  })
  const providers = vi.spyOn(AgentBridge.prototype, 'getModelProviders').mockRejectedValue(new Error('forbidden auth factory'))
  const submodels = vi.spyOn(AgentBridge.prototype, 'getSubagentModels').mockRejectedValue(new Error('forbidden auth factory'))
  try {
    await h.service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target } })
    const result = await h.service.request(wire({ domain: 'models', operation: 'setProviderVisible',
      args: { provider: 'fixture', visible: false }, target, intentRevision: 1 }))
    expect(result).toMatchObject({ payload: { models: [{ provider: 'fixture', id: 'exact', visible: false }], providersAvailability: 'available',
      providers: [{ id: 'fixture', name: 'Fixture display', configured: 'unknown', visible: false }],
      subagentModels: [{ provider: 'fixture', id: 'exact' }] } })
    expect(JSON.parse(await readFile(join(h.paths.userData, 'pion-provider-visibility.json'), 'utf8'))).toEqual({ version: 1, disabledProviderIds: ['fixture'] })
    for (const spy of [providers, submodels, setModel, setThinking]) expect(spy).not.toHaveBeenCalled()
    await expect(lstat(h.paths.sdkAgentDir)).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { await h.service.shutdown() }
})

it('holds business requests, domain shutdown and both explicit stores before profile release', async () => {
  const pending = deferred<{ timeoutMinutes: number }>()
  const entered = deferred<void>()
  const query = vi.spyOn(AgentBridge.prototype, 'getCapabilitySettings').mockImplementation(async () => { entered.resolve(); return pending.promise as never })
  const organizationClose = deferred<void>()
  const subagentClose = deferred<void>()
  const organization = vi.spyOn(SessionOrganizationStore.prototype, 'shutdown').mockReturnValue(organizationClose.promise)
  const subagents = vi.spyOn(SubagentSettingsStore.prototype, 'shutdown').mockReturnValue(subagentClose.promise)
  const h = await open()
  const target = { cwd: h.root, sessionPath: null, sessionId: null, selectionRevision: 1 }
  try {
    await h.service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target } })
    const request = h.service.request(wire({ domain: 'capabilities', operation: 'snapshot', args: {}, target, intentRevision: 1 }))
    const rejected = expect(request).rejects.toThrow()
    await entered.promise
    const closing = h.service.shutdown()
    let closed = false
    void closing.then(() => { closed = true }, () => { closed = true })
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(organization).not.toHaveBeenCalled()
    pending.resolve({ timeoutMinutes: 10 })
    await rejected
    // Store shutdown is admitted only after the actual domain operation drains.
    await vi.waitFor(() => expect(organization).toHaveBeenCalledOnce())
    expect(subagents).toHaveBeenCalledOnce()
    expect(closed).toBe(false)
    organizationClose.resolve(); subagentClose.resolve()
    await closing
    await expect(lstat(join(h.paths.userData, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
    expect(query).toHaveBeenCalledOnce()
  } finally { pending.resolve({ timeoutMinutes: 10 }); organizationClose.resolve(); subagentClose.resolve(); await h.service.shutdown() }
})

it('keeps a pending business selection current when an identical selection reorders target fields', async () => {
  const result = deferred<Awaited<ReturnType<AgentBridge['getCapabilitySettings']>>>()
  const entered = deferred<void>()
  vi.spyOn(AgentBridge.prototype, 'getCapabilitySettings').mockImplementation(() => { entered.resolve(); return result.promise })
  const h = await open()
  const target = { cwd: h.root, sessionPath: null, sessionId: null, selectionRevision: 1 }
  const reordered = { selectionRevision: 1, sessionId: null, sessionPath: null, cwd: h.root }
  const snapshot = { revision: 1, catalogueRevision: 'fixture', items: [], notices: [],
    application: { state: 'no-backend' as const, requestedRevision: 1, pendingBackends: 0 } }
  try {
    await h.service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target, viewEpoch: 1 } })
    const request = h.service.request(wire({ domain: 'capabilities', operation: 'snapshot', args: {}, target, intentRevision: 1 }))
    await entered.promise
    expect(await h.service.request({ kind: 'request', id: 2, method: 'conversation.select',
      params: { target: reordered, viewEpoch: 1 } })).toEqual({ phase: 'accepted', target })
    result.resolve(snapshot)
    await expect(request).resolves.toMatchObject({ payload: snapshot })
  } finally { result.resolve(snapshot); await h.service.shutdown() }
})

it('fences a pending business selection through A to B to A', async () => {
  const result = deferred<never>()
  const entered = deferred<void>()
  vi.spyOn(AgentBridge.prototype, 'getCapabilitySettings').mockImplementation(() => { entered.resolve(); return result.promise })
  const h = await open()
  const target = { cwd: h.root, sessionPath: null, sessionId: null, selectionRevision: 1 }
  try {
    await h.service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target } })
    const request = h.service.request(wire({ domain: 'capabilities', operation: 'snapshot', args: {}, target, intentRevision: 1 }))
    const rejected = expect(request).rejects.toThrow()
    await entered.promise
    for (const selected of [{ ...target, cwd: join(h.root, 'B'), selectionRevision: 2 }, { ...target, selectionRevision: 3 }]) {
      await h.service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target: selected } })
    }
    result.resolve({ revision: 1 } as never)
    await rejected
  } finally { result.resolve({} as never); await h.service.shutdown() }
})
