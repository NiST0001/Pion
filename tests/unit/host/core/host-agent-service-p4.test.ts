import { lstat, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { DatabaseSync } from 'node:sqlite'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { RpcClient, SessionManager } from '@earendil-works/pi-coding-agent'
import { sessionDiscoveryDirectory } from '../../../../src/main/agent/session-discovery'
import { ProviderAuthService } from '../../../../src/main/provider-auth'
import { openAgentService } from '../../../../src/host/agent-service'
import { NativeSystemHelperRunner } from '../../../../src/host/native/system/helper-runner'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import type { BridgeRuntime } from '../../../../src/main/agent/agent-bridge/runtime'
import { LiveSessionProjection } from '../../../../src/main/agent/live-session-state'
import type { BackendRecord } from '../../../../src/main/agent/types'
import type { NativeConversationTarget } from '../../../../src/shared/desktop-protocol/native-conversation'
import type { SessionInfo } from '../../../../src/shared/types'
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
function waitForPort(port: Promise<void>, request: Promise<unknown>) {
  return Promise.race([port, request.then(result => { throw new Error(`Request returned before reaching port: ${JSON.stringify(result)}`) })])
}

async function openModelRuntime(kind: 'saved' | 'prepared') {
  const h = await open()
  const actual = { cwd: h.root, sessionPath: join(h.root, 'fixture.jsonl'), sessionId: 'session-a', selectionRevision: 1 }
  const target = kind === 'prepared' ? { ...actual, sessionPath: null, sessionId: null } : actual
  const live = new LiveSessionProjection()
  const first = { provider: 'fixture', id: 'first', api: 'fixture-api', reasoning: true }
  const next = { ...first, id: 'next' }
  const selected = { provider: next.provider, id: next.id, transport: next.api }
  const state = { sessionId: actual.sessionId, sessionFile: actual.sessionPath, model: first, thinkingLevel: 'low',
    isStreaming: false, isCompacting: false, pendingMessageCount: 0 }
  const client = {
    getState: vi.fn(async () => ({ ...state })), getAvailableModels: vi.fn(async () => [first, next]),
    setModel: vi.fn(async (provider: string, id: string) => {
      const choice = [first, next].find(model => model.provider === provider && model.id === id)
      if (!choice) throw new Error('Unknown fixture model')
      state.model = choice
    }),
    setThinkingLevel: vi.fn(async (level: string) => { state.thinkingLevel = level === 'xhigh' ? 'high' : level })
  }
  const backend: BackendRecord = { key: 'fixture-backend', cwd: actual.cwd, sessionPath: actual.sessionPath,
    liveState: live, client: client as unknown as RpcClient, phase: 'running', busy: false, compacting: false,
    pendingRunIds: [], localFollowUps: [], startPromise: Promise.resolve() }
  const info = (): SessionInfo => ({ ...state, provider: state.model.provider, modelId: state.model.id, model: state.model.id,
    liveState: live.snapshot(actual.cwd, actual.sessionPath), messageCount: 0 })
  let bridge: BridgeRuntime | undefined
  const install = (instance: AgentBridge) => {
    bridge = instance as BridgeRuntime
    bridge.backendPool.add(backend)
  }
  const remove = () => { bridge?.backendPool.delete(backend.key) }
  const sdkStart = vi.spyOn(RpcClient.prototype, 'start').mockRejectedValue(new Error('No SDK process in model fixture'))
  vi.spyOn(AgentBridge.prototype, 'getProjectTrust').mockReturnValue({ decision: 'trusted' } as never)
  vi.spyOn(AgentBridge.prototype, 'getNativeConversationState').mockImplementation(async scoped => {
    expect(scoped).toEqual(actual)
    return info()
  })
  vi.spyOn(AgentBridge.prototype, 'prepareNativeNewConversation').mockImplementation(async function (this: AgentBridge, intent, _mode, guard) {
    expect(intent).toEqual(target)
    guard(); install(this)
    return { info: info(), discard: async () => { remove() } }
  })
  vi.spyOn(AgentBridge.prototype, 'prepareNativeConversation').mockImplementation(async function (this: AgentBridge, scoped, guard, options) {
    expect(scoped).toEqual(actual)
    guard()
    if (options?.resume) install(this)
    else expect(options?.expectedBackendId).toBe(live.backendId)
    return info()
  })
  // Mode/YOLO belong to first Send; the fixture supplies only those ports and the
  // conversation RPC transport. Model capture, guards and snapshots are real.
  vi.spyOn(AgentBridge.prototype, 'setMode').mockResolvedValue()
  vi.spyOn(AgentBridge.prototype, 'setYoloMode').mockResolvedValue()
  const sendEntered = deferred<void>(), sendReceipt = deferred<void>()
  const dispatch = async (accepted: (() => void) | undefined, invoked: (() => void) | undefined) => {
    invoked?.(); sendEntered.resolve()
    await sendReceipt.promise
    accepted?.()
  }
  vi.spyOn(AgentBridge.prototype, 'dispatchNativePrepared').mockImplementation((scoped, id, type, _message, _images, accepted, invoked) => {
    expect(scoped).toEqual(actual)
    expect(id).toBe(live.backendId)
    expect(type).toBe('send')
    return dispatch(accepted, invoked)
  })
  vi.spyOn(AgentBridge.prototype, 'captureNativeConversationSend').mockImplementation(async (scoped, guard) => {
    expect(scoped).toEqual(actual)
    guard()
    return { info: info(), mode: 'build', tracksSendInvocation: true, dispatch: (_kind, _message, _images, accepted, invoked) => {
      guard(); return dispatch(accepted, invoked)
    } }
  })
  const abortEntered = deferred<void>(), abortReceipt = deferred<void>()
  const sdkAbort = vi.spyOn(AgentBridge.prototype, 'abortNativeConversation').mockImplementation((scoped, id) => {
    expect(scoped).toEqual(actual)
    expect(id).toBe(kind === 'prepared' ? live.backendId : undefined)
    abortEntered.resolve()
    return abortReceipt.promise
  })
  let id = 0, intentRevision = 0
  const request = (method: Parameters<typeof h.service.request>[0]['method'], params: unknown) =>
    h.service.request({ kind: 'request', id: ++id, method, params })
  const select = (scope: NativeConversationTarget = target, viewEpoch = 1) => request('conversation.select', { target: scope, viewEpoch })
  const models = (operation: string, args: object = {}, scope: NativeConversationTarget = target) =>
    request('business.request', { domain: 'models', operation, target: scope, args, intentRevision: ++intentRevision })
  const modes = (operation: string, args: object = {}, scope: NativeConversationTarget = target) =>
    request('business.request', { domain: 'capabilities', operation, target: scope, args, intentRevision: ++intentRevision })
  const send = () => request('conversation.send', { target, message: 'offline fixture', mode: 'build', kind: 'send' })
  const abort = () => request('conversation.abort', { target })
  const modelArgs = { backendId: live.backendId, ...selected }
  const thinkingArgs = { backendId: live.backendId, level: 'xhigh' }
  const close = async () => { sendReceipt.resolve(); abortReceipt.resolve(); remove(); await h.service.shutdown() }
  try {
    await expect(select()).resolves.toMatchObject({ phase: 'accepted', target })
    const prepare = kind === 'prepared' ? request('conversation.start', { target, mode: 'build' }) : request('conversation.resume', { target })
    await expect(prepare).resolves.toMatchObject({ phase: 'accepted', info: { liveState: { backendId: live.backendId } } })
    return { actual, target, client, backend, state, sdkStart, sdkAbort, selected, modelArgs, thinkingArgs, models, modes, bridge: bridge!,
      send, sendEntered, sendReceipt, abort, abortEntered, abortReceipt, select, close }
  } catch (error) { await close(); throw error }
}

async function prepareSwitches(h: Awaited<ReturnType<typeof openModelRuntime>>) {
  Object.assign(h.bridge, { activeKey: h.backend.key, activeCwd: h.actual.cwd, activeSessionPath: h.actual.sessionPath })
  const prompt = vi.fn(async () => 'handled')
  Object.assign(h.client, { prompt, getCommands: async () => [{ name: 'pion-subagents', source: 'extension',
    sourceInfo: { path: '<inline:pion-subagents>', source: 'inline', scope: 'temporary', origin: 'top-level' } }] })
  vi.mocked(AgentBridge.prototype.setYoloMode).mockRestore()
  await h.bridge.toSessionInfo(h.backend)
  return prompt
}

it('uses the prepared draft backend for both switches and keeps YOLO on through first Send', async () => {
  const h = await openModelRuntime('prepared')
  const expectedBackendId = h.modelArgs.backendId
  try {
    const prompt = await prepareSwitches(h)
    const initial = { backendId: expectedBackendId, active: true, yolo: false, subagents: false }
    await expect(h.modes('mode.get')).resolves.toMatchObject({ target: h.target, payload: initial })
    await expect(h.modes('plan.set', { expectedBackendId, enabled: true })).resolves.toMatchObject({ payload: { supported: false } })
    await expect(h.modes('yolo.set', { expectedBackendId: 'old', enabled: true, confirmed: true })).rejects.toThrow('backend-mismatch')
    await expect(h.modes('yolo.set', { expectedBackendId, enabled: true, confirmed: true }))
      .resolves.toMatchObject({ target: h.target, payload: { ...initial, yolo: true } })
    await expect(h.modes('subagents.set', { expectedBackendId, enabled: true }))
      .resolves.toMatchObject({ target: h.target, payload: { ...initial, yolo: true, subagents: true } })
    expect(prompt).toHaveBeenCalledExactlyOnceWith('/pion-subagents on')
    h.sendReceipt.resolve()
    await expect(h.send()).resolves.toMatchObject({ phase: 'accepted', target: h.actual })
    await expect(h.modes('mode.get', {}, h.actual)).resolves.toMatchObject({ payload: { ...initial, yolo: true, subagents: true } })
    expect(h.sdkStart).not.toHaveBeenCalled()
  } finally { await h.close() }
})

it('holds the draft during a switch and retires the command on a new unsent selection', async () => {
  const h = await openModelRuntime('prepared')
  const entered = deferred<void>(), release = deferred<void>()
  try {
    const prompt = await prepareSwitches(h)
    h.client.getState.mockImplementationOnce(async () => { entered.resolve(); await release.promise; return h.state })
    const writing = h.modes('subagents.set', { expectedBackendId: h.modelArgs.backendId, enabled: true })
    await waitForPort(entered.promise, writing)
    await expect(h.send()).resolves.toMatchObject({ phase: 'not-sent', errorCode: 'operation-pending' })
    const next = { ...h.target, selectionRevision: 2 }
    await expect(h.select(next)).resolves.toMatchObject({ phase: 'accepted', target: next })
    await expect(h.modes('mode.get', {}, next)).resolves.toMatchObject({ payload: { supported: false } })
    expect(h.bridge.backendPool.get(h.backend.key)).toBe(h.backend)
    release.resolve()
    await expect(writing).rejects.toThrow(/retired|stale-selection/)
    expect(prompt).not.toHaveBeenCalled()
    expect(h.sdkStart).not.toHaveBeenCalled()
  } finally { release.resolve(); await h.close() }
})

it('composes a saved model setter with actual pending Send and Stop, and permits explicit retry after SDK rejection', async () => {
  const h = await openModelRuntime('saved')
  const setterEntered = deferred<void>(), setter = deferred<void>()
  const failure = new Error('Fixture SDK authentication rejected')
  h.client.setModel.mockImplementationOnce(async () => { setterEntered.resolve(); await setter.promise; throw failure })
  try {
    const sending = h.send()
    await waitForPort(h.sendEntered.promise, sending)
    const stopping = h.abort()
    await waitForPort(h.abortEntered.promise, stopping)
    const action = h.models('setModel', h.modelArgs)
    const rejected = expect(action).rejects.toBe(failure)
    void rejected.catch(() => {})
    await waitForPort(setterEntered.promise, action)
    await expect(h.models('setThinking', h.thinkingArgs)).rejects.toThrow('pending')
    expect(h.client.setThinkingLevel).not.toHaveBeenCalled()
    setter.resolve(); await rejected
    expect(h.client.setModel).toHaveBeenCalledExactlyOnceWith(h.selected.provider, h.selected.id)
    expect(h.client.getAvailableModels).not.toHaveBeenCalled()
    await expect(h.models('setModel', h.modelArgs)).resolves.toMatchObject({ target: h.target, payload: { selected: h.selected } })
    expect(h.client.setModel).toHaveBeenCalledTimes(2)
    expect(h.client.getAvailableModels).toHaveBeenCalledOnce()
    h.abortReceipt.resolve(); h.sendReceipt.resolve()
    await expect(stopping).resolves.toMatchObject({ phase: 'accepted', target: h.actual })
    await expect(sending).resolves.toMatchObject({ phase: 'accepted', target: h.actual })
    expect(h.sdkStart).not.toHaveBeenCalled()
  } finally { setter.resolve(); await h.close() }
})

it.each(['snapshot', 'setThinking'] as const)('preserves prepared %s through Stop and first Send binding the same SDK client', async operation => {
  const h = await openModelRuntime('prepared')
  const entered = deferred<void>(), receipt = deferred<void>()
  const hold = async () => { entered.resolve(); await receipt.promise }
  if (operation === 'snapshot') {
    const getModels = h.client.getAvailableModels.getMockImplementation()!
    h.client.getAvailableModels.mockImplementationOnce(async () => { await hold(); return getModels() })
  } else {
    const setThinking = h.client.setThinkingLevel.getMockImplementation()!
    h.client.setThinkingLevel.mockImplementationOnce(async level => { await hold(); await setThinking(level) })
  }
  try {
    const action = h.models(operation, operation === 'snapshot' ? {} : h.thinkingArgs)
    await waitForPort(entered.promise, action)
    const sending = h.send()
    await waitForPort(h.sendEntered.promise, sending)
    const stopping = h.abort()
    h.abortReceipt.resolve()
    await expect(stopping).resolves.toMatchObject({ phase: 'accepted', target: h.actual })
    expect(h.sdkAbort).toHaveBeenCalledOnce()
    h.sendReceipt.resolve()
    await expect(sending).resolves.toMatchObject({ phase: 'accepted', target: h.actual })
    if (operation === 'snapshot') {
      await expect(h.models('snapshot', {}, h.actual)).resolves.toMatchObject({ target: h.actual })
    } else await expect(h.models(operation, h.thinkingArgs, h.actual)).rejects.toThrow('pending')
    receipt.resolve()
    await expect(action).resolves.toMatchObject({ operation, target: h.target, payload: { availability: 'available',
      backendId: h.modelArgs.backendId, thinking: operation === 'snapshot' ? 'low' : 'high' } })
    expect(h.client.getAvailableModels).toHaveBeenCalledTimes(operation === 'snapshot' ? 2 : 1)
    if (operation === 'setThinking') expect(h.client.setThinkingLevel).toHaveBeenCalledExactlyOnceWith('xhigh')
    expect(h.sdkStart).not.toHaveBeenCalled()
  } finally { receipt.resolve(); await h.close() }
})

it.each(['A→B→A', 'view epoch', 'view ABA', 'client'] as const)('rejects a late model snapshot after changing %s and scopes the read slot by target', async change => {
  const h = await openModelRuntime('saved')
  const reading = deferred<void>(), receipt = deferred<void>()
  const getModels = h.client.getAvailableModels.getMockImplementation()!
  h.client.getAvailableModels.mockImplementationOnce(async () => { reading.resolve(); await receipt.promise; return getModels() })
  try {
    const action = h.models('snapshot')
    const rejected = expect(action).rejects.toThrow(/retired|stale-selection/)
    void rejected.catch(() => {})
    await waitForPort(reading.promise, action)
    let target = h.target
    if (change === 'A→B→A') {
      await expect(h.select({ ...target, sessionPath: join(target.cwd, 'b.jsonl'), sessionId: 'session-b', selectionRevision: 2 }))
        .resolves.toMatchObject({ phase: 'accepted' })
      target = { ...target, selectionRevision: 3 }
      await expect(h.select(target)).resolves.toMatchObject({ phase: 'accepted', target })
    } else if (change === 'view epoch' || change === 'view ABA') {
      await expect(h.select(target, 2)).resolves.toMatchObject({ phase: 'accepted', target })
      if (change === 'view ABA') await expect(h.select(target, 1)).resolves.toMatchObject({ phase: 'accepted', target })
    } else {
      h.backend.client = { ...h.client } as unknown as RpcClient
    }
    const read = () => expect(h.models('snapshot', {}, target)).resolves.toMatchObject({ target, payload: {
      availability: 'available', backendId: h.modelArgs.backendId } })
    if (change === 'A→B→A') await read()
    else await expect(h.models('snapshot', {}, target)).rejects.toThrow('pending')
    receipt.resolve(); await rejected
    if (change !== 'A→B→A') await read()
    expect(h.client.getAvailableModels).toHaveBeenCalledTimes(2)
  } finally { receipt.resolve(); await h.close() }
})

it('forwards the saved period and collection time when another usage writer is active', async () => {
  const { paths, service } = await open()
  const path = join(paths.userData, 'pion-usage-ledger.json')
  const collectedAt = Date.parse('2026-06-01T10:00:00Z')
  try {
    await mkdir(paths.userData, { recursive: true })
    await writeFile(path, JSON.stringify({ data: { version: 1, revision: 7, collectedAt, sessions: [] } }))
    const writer = new DatabaseSync(path + '.lock')
    try {
      writer.exec('BEGIN IMMEDIATE')
      await expect(service.request(wire({ domain: 'usage', operation: 'overview', target: null,
        args: { month: '2026-06' }, intentRevision: 1 }))).resolves.toMatchObject({
        payload: { scope: 'global', overview: { revision: 7, collectedAt, period: { month: '2026-06' }, warnings: ['ledger-locked'] } }
      })
    } finally { writer.close() }
  } finally { await service.shutdown() }
})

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

const localBotProvider = { id: 'pion-lmstudio-local', visible: true, configured: 'unknown' }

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
    expect(initial).toMatchObject({ payload: { providers: [{ id: 'new-provider', name: 'New display name', visible: true, configured: 'unknown' }, localBotProvider],
      subagentModels: [{ provider: 'new-provider', id: 'new-model' }], models: [] } })
    expect(catalogPorts.read).toHaveBeenCalledOnce()
    await expect(request('pageSnapshot', { snapshotId: initial.payload.pagination.snapshotId, provider: 'new-provider', providerOffset: 0, modelOffset: 0 }, 2))
      .resolves.toMatchObject({ payload: { catalog: { models: [{ provider: 'new-provider', api: 'new-api' }] } } })
    expect(catalogPorts.read).toHaveBeenCalledOnce()
    await expect(request('setProviderVisible', { provider: 'new-provider', visible: false }, 3))
      .resolves.toMatchObject({ payload: { providers: [{ id: 'new-provider', visible: false }, localBotProvider], subagentModels: [{ provider: 'new-provider', id: 'new-model' }] } })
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
  const helper = vi.spyOn(NativeSystemHelperRunner.prototype, 'run').mockRejectedValue(new Error('Desktop launch forbidden in metadata fixture'))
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
    const desktop = ['linux', 'darwin', 'win32'].includes(process.platform)
    await expect(business('notifications', 'settings', {}, false)).resolves.toMatchObject({ payload: {
      available: desktop, pending: 0, lastDelivery: 'none'
    } })
    await expect(business('models', 'authState', {}, false)).resolves.toMatchObject({ payload: {
      availability: 'available', scope: 'global', phase: 'idle', actualPending: false,
      operationId: null, providersAvailability: 'unavailable', providers: [], links: [],
      openUrlAvailability: desktop ? 'available' : 'unsupported'
    } })
    expect(helper).not.toHaveBeenCalled()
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
    // Extra arguments cannot redirect the captured Git root.
    await expect(business('git', 'status', { cwd: '/foreign' })).rejects.toThrow()
    expect(vi.mocked(CommandRunner.prototype.run).mock.calls.map(([, spec]) => spec.cwd)).toEqual([h.root])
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
  const read = vi.fn(async () => { materialized = true; return { models: [model], selected: model, thinkingLevels: ['off'], thinking: 'off' } })
  const cacheReads: boolean[] = []
  vi.spyOn(AgentBridge.prototype, 'captureNativeModelControl').mockReturnValue({
    backendId: 'display-fact', assertCurrent() {}, read,
    setModel, setThinking
  })
  vi.spyOn(AgentBridge.prototype, 'readNativeExistingSubagentModels').mockImplementation(() => {
    cacheReads.push(materialized)
    return materialized ? [{ provider: model.provider, id: model.id }] : []
  })
  const providers = vi.spyOn(AgentBridge.prototype, 'getModelProviders').mockRejectedValue(new Error('forbidden auth factory'))
  const submodels = vi.spyOn(AgentBridge.prototype, 'getSubagentModels').mockRejectedValue(new Error('forbidden auth factory'))
  try {
    await h.service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target } })
    const result = await h.service.request(wire({ domain: 'models', operation: 'setProviderVisible',
      args: { provider: 'fixture', visible: false }, target, intentRevision: 1 }))
    expect(result).toMatchObject({ payload: { models: [{ provider: 'fixture', id: 'exact', visible: false }], providersAvailability: 'available',
      providers: [{ id: 'fixture', name: 'Fixture display', configured: 'unknown', visible: false }, localBotProvider],
      subagentModels: [{ provider: 'fixture', id: 'exact' }] } })
    expect(JSON.parse(await readFile(join(h.paths.userData, 'pion-provider-visibility.json'), 'utf8'))).toEqual({ version: 1, disabledProviderIds: ['fixture'] })
    expect(read).toHaveBeenCalledTimes(1)
    expect(cacheReads).toEqual([true])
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

it('renames a sidebar-selected session without resuming it and refreshes the saved title', async () => {
  const start = vi.spyOn(RpcClient.prototype, 'start').mockRejectedValue(new Error('Unexpected SDK start'))
  const { root: cwd, paths, service } = await open()
  try {
    const file = SessionManager.create(cwd, sessionDiscoveryDirectory(cwd, paths.sdkAgentDir))
    const leaf = file.appendMessage({ role: 'user', content: '原文', timestamp: 1 })
    const target = { cwd, sessionPath: file.getSessionFile()!, sessionId: file.getSessionId(), selectionRevision: 1 }
    const select = (selectionRevision: number) => service.request({ kind: 'request', id: selectionRevision,
      method: 'conversation.select', params: { target: { ...target, selectionRevision }, viewEpoch: 7 } })
    const snapshot = (intentRevision: number) => service.request(wire({ domain: 'sessions', operation: 'snapshot',
      args: {}, target, intentRevision }))
    const rename = (intentRevision: number, name: string) => service.request(wire({ domain: 'sessions', operation: 'rename',
      args: { name, selectionEpoch: 7, selectionIntent: 1, confirmed: true }, target, intentRevision }))
    await select(1)
    await expect(snapshot(1)).resolves.toMatchObject({ payload: { mutations: ['copy', 'fork', 'rename', 'delete'] } })
    await expect(rename(2, '新标题')).resolves.toMatchObject({ payload: { phase: 'accepted', displayCurrent: true } })
    await expect(snapshot(3)).resolves.toMatchObject({ payload: { sessions: [{ title: '新标题' }] } })
    const command = (message: string) => service.request({ kind: 'request', id: 5, method: 'conversation.send',
      params: { target, message, kind: 'send', mode: 'build' } })
    await expect(command('/name')).resolves.toMatchObject({ command: { status: 'display', text: '新标题' } })
    await expect(command('/name 设置标题')).resolves.toMatchObject({ command: { status: 'display', text: '已提交会话名称。' } })
    await expect(service.request(wire({ domain: 'preferences', operation: 'session.read', args: {}, target,
      intentRevision: 6 }))).resolves.toMatchObject({ payload: { active: false, sessionName: '设置标题' } })
    const expectedLeafId = SessionManager.open(target.sessionPath).getLeafId()
    await expect(service.request(wire({ domain: 'sessions', operation: 'forkPoints', args: {}, target, intentRevision: 7 })))
      .resolves.toMatchObject({ payload: { leafId: expectedLeafId, points: [{ entryId: leaf, preview: '原文' }] } })
    for (const operation of ['copy', 'fork'] as const) {
      const args = { selectionEpoch: 7, selectionIntent: 1, confirmed: true,
        ...(operation === 'fork' && { entryId: leaf, expectedLeafId }) }
      await expect(service.request(wire({ domain: 'sessions', operation, args, target, intentRevision: operation === 'copy' ? 8 : 9 })))
        .resolves.toMatchObject({ payload: { phase: 'accepted', displayCurrent: true,
          effect: { adoptedTarget: { cwd, sessionId: expect.any(String), sessionPath: expect.any(String) } } } })
    }
    await select(2)
    await expect(rename(10, '过期操作')).rejects.toThrow()
    await expect(command('/name 过期命令')).resolves.toMatchObject({ errorCode: 'stale-selection' })
    const saved = SessionManager.open(target.sessionPath)
    expect(saved.getSessionName()).toBe('设置标题')
    expect(saved.getBranch().slice(1)).toMatchObject([{ type: 'session_info', parentId: leaf }, { type: 'session_info' }])
    expect(start).not.toHaveBeenCalled()
  } finally { await service.shutdown() }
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
