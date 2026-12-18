import { EventEmitter } from 'node:events'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { SessionManager, type RpcClient } from '@earendil-works/pi-coding-agent'
import type { JsonValue } from '@earendil-works/pi-ai'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { runDesktopCommand } from '../../../src/main/agent/desktop-commands'
import type { DesktopRuntimeRequest } from '../../../src/host/policy-pipe'
import type { PendingSessionSourceStat } from '../../../src/main/agent/agent-bridge/session-source'
import { BackendPool } from '../../../src/main/agent/backend-pool'
import { LiveSessionProjection } from '../../../src/main/agent/live-session-state'
import { PendingRequestStore } from '../../../src/main/agent/pending-requests'
import { SessionDiscovery } from '../../../src/main/agent/session-discovery'
import { nativePlanModeExtensionSource } from '../../../src/main/agent/plan-mode'
import type { BackendRecord } from '../../../src/main/agent/types'
import { EMPTY_TOKEN_USAGE, RunStore } from '../../../src/main/run-store'
import { IPC_EVENTS } from '../../../src/shared/ipc'
import type {
  AgentMode, AgentStatus, ImageContent, MessageRevertRequest, MessageRevertResult, RunOperation
} from '../../../src/shared/types'

type RpcState = Awaited<ReturnType<RpcClient['getState']>>
const OWNER_ID = 17
const roots: string[] = []
const stores: RunStore[] = []
const requestStores: PendingRequestStore[] = []
const pools: BackendPool[] = []
const children: HistoryProcess[] = []
const releases: (() => void)[] = []
const observations: Promise<unknown>[] = []

function deferred<T>(fallback: T) {
  let resolve!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((accept, decline) => { resolve = accept; reject = decline })
  releases.push(() => resolve(fallback))
  return { promise, resolve, reject }
}

// Observe rejection immediately: race tests must not leave an unhandled promise
// while they deliberately hold state, SDK stop(), or actual process exit open.
function observe<T>(promise: Promise<T>) {
  const settled = promise.then(
    (value) => ({ ok: true as const, value }),
    (error: unknown) => ({ ok: false as const, error })
  )
  observations.push(settled)
  return settled
}

class HistoryProcess extends EventEmitter {
  exitCode: number | null = null
  signalCode: NodeJS.Signals | null = null
  stdio = [{ closed: false }, { closed: false }, { closed: false }]

  close(): void {
    this.stdio.forEach((stream) => { stream.closed = true })
    this.emit('close', this.exitCode, this.signalCode)
  }

  exit(closeStdio = true): void {
    if (this.exitCode === null) {
      this.exitCode = 0
      this.emit('exit', 0, null)
    }
    if (closeStdio) this.close()
  }
}

function appendAssistant(manager: SessionManager, text: string, calls: { id: string; name: string }[] = []) {
  return manager.appendMessage({
    role: 'assistant', timestamp: 2, api: 'anthropic-messages', provider: 'anthropic', model: 'fixture-model',
    stopReason: 'stop',
    content: [{ type: 'text', text }, ...calls.map((call) => ({
      type: 'toolCall' as const, ...call, arguments: {}
    }))],
    usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } }
  })
}

function appendResult(manager: SessionManager, toolCallId: string, toolName: string, text: string, tasks?: JsonValue[]) {
  return manager.appendMessage({
    role: 'toolResult', timestamp: 3, toolCallId, toolName, isError: false,
    content: [{ type: 'text', text }], details: tasks === undefined ? undefined : { tasks }
  })
}

function transcript(root: string, name = 'project', nativeRewind = false) {
  const cwd = join(root, name)
  mkdirSync(cwd)
  const manager = SessionManager.create(cwd)
  manager.appendCustomEntry('plan-mode-state', { enabled: true })
  const first = manager.appendMessage({ role: 'user', content: 'kept prompt', timestamp: 1 })
  const call = appendAssistant(manager, 'kept reply', [
    { id: 'same-read-id', name: 'read' }, { id: 'kept-task-call', name: 'oneiron_task' }
  ])
  const keptResult = appendResult(manager, 'same-read-id', 'read', 'kept output')
  const keptTasks = appendResult(manager, 'kept-task-call', 'oneiron_task', 'kept plan', [
    { id: 1, subject: 'Kept task', status: 'completed' }
  ])
  const parentId = manager.appendThinkingLevelChange('high')
  const prefixIds = manager.getBranch().map((entry) => entry.id)
  const images: ImageContent[] = [
    { type: 'image', data: 'aW1hZ2U=', mimeType: 'image/png' },
    { type: 'image', data: 'c2Vjb25k', mimeType: 'image/webp' }
  ]
  const prefix = '  修改 @src/a.ts\r\n<file path="src/a.ts">\n原文\n</file>\n'
  const suffix = '\n尾部\t  '
  const selected = manager.appendMessage({ role: 'user', timestamp: 4,
    content: nativeRewind ? [{ type: 'text', text: prefix + suffix }, ...images]
      : [{ type: 'text', text: prefix }, images[0], { type: 'text', text: suffix }, images[1]] })
  const oldMode = manager.appendCustomEntry('plan-mode-state', { enabled: false })
  const oldReply = appendAssistant(manager, 'abandoned reply', [{ id: 'same-read-id', name: 'read' }])
  // Reused call ids make an accidental whole-file tool-result lookup observable.
  const oldResult = appendResult(manager, 'same-read-id', 'read', 'abandoned output')
  const oldTasks = appendResult(manager, 'old-task-call', 'pion_task', 'abandoned plan', [
    { id: 2, subject: 'Abandoned task', status: 'in_progress' }
  ])
  const later = manager.appendMessage({ role: 'user', content: 'later abandoned prompt', timestamp: 5 })
  appendAssistant(manager, 'later abandoned reply')
  const request: MessageRevertRequest = {
    sessionPath: manager.getSessionFile()!, sessionId: manager.getSessionId(),
    entryId: selected, expectedLeafId: manager.getLeafId()
  }
  return { manager, cwd, request, first, call, keptResult, keptTasks, parentId, prefixIds,
    selected, oldMode, oldReply, oldResult, oldTasks, later, images, text: prefix + suffix }
}

function planLifecycle(manager: SessionManager) {
  const initialTools = ['read', 'bash', 'edit', 'write', 'oneiron_ask_user']
  let tools = [...initialTools]
  const ctx = { sessionManager: manager, ui: { notify: vi.fn() } }
  type Handler = (event: unknown, context: typeof ctx) => void | Promise<void>
  const handlers = new Map<string, Handler>()
  let command!: { handler(args: string, context: typeof ctx): Promise<void> }
  const pi = {
    getAllTools: () => initialTools.map((name) => ({ name,
      sourceInfo: { source: name === 'oneiron_ask_user' ? 'sdk' : 'builtin' } })),
    getActiveTools: () => [...tools],
    setActiveTools: (names: string[]) => { tools = [...names] },
    appendEntry: (name: string, data: unknown) => manager.appendCustomEntry(name, data),
    on: (name: string, handler: Handler) => { handlers.set(name, handler) },
    registerCommand: (_name: string, registered: typeof command) => { command = registered }
  }
  const install = new Function(nativePlanModeExtensionSource().replace(
    'export default function (pi)', 'return function (pi)'
  ))() as (api: typeof pi) => void
  install(pi)
  return { event: (name: string) => handlers.get(name)!({}, ctx),
    command: (args: string) => command.handler(args, ctx) }
}

function runtime(key: string, cwd: string, path: string) {
  const manager = SessionManager.open(path)
  const child = new HistoryProcess()
  children.push(child)
  const stopStarted = deferred<void>(undefined)
  const state: RpcState = {
    sessionId: manager.getSessionId(), sessionFile: path, thinkingLevel: 'high',
    isStreaming: false, isCompacting: false, pendingMessageCount: 0,
    messageCount: manager.buildSessionContext().messages.length,
    steeringMode: 'all', followUpMode: 'all', autoCompactionEnabled: true
  }
  const client = {
    process: child as HistoryProcess | null,
    getState: vi.fn(async (): Promise<RpcState> => ({ ...state })),
    getEntries: vi.fn(async () => ({ entries: manager.getEntries(), leafId: manager.getLeafId() })),
    getTree: vi.fn(async () => ({ tree: manager.getTree(), leafId: manager.getLeafId() })),
    stop: vi.fn(async (): Promise<void> => {
      stopStarted.resolve()
      child.exit()
      client.process = null
    }),
    prompt: vi.fn(async (_message: string, _images?: ImageContent[]) => undefined),
    steer: vi.fn(async (_message: string, _images?: ImageContent[]) => undefined),
    compact: vi.fn<RpcClient['compact']>().mockRejectedValue(new Error('Unexpected fixture compaction')),
    setSessionName: vi.fn(async (_name: string) => undefined),
    setAutoRetry: vi.fn(async (_enabled: boolean) => undefined),
    setAutoCompaction: vi.fn(async (_enabled: boolean) => undefined),
    setModel: vi.fn<RpcClient['setModel']>().mockRejectedValue(new Error('Unexpected fixture model change'))
  }
  const backend: BackendRecord = {
    key, cwd, sessionPath: path, sidebarPublishedSessionPath: path,
    client: client as unknown as RpcClient,
    phase: 'running', busy: false, compacting: false, modePrimed: 'build',
    pendingRunIds: [], localFollowUps: [], companionRunIds: [], directSteering: [],
    rawQueue: { steering: [], followUp: [] }, startPromise: Promise.resolve()
  }
  const runDesktop = vi.fn((request: DesktopRuntimeRequest) => runDesktopCommand({
    sessionManager: manager, sessionId: state.sessionId, sessionFile: path
  } as import('@earendil-works/pi-coding-agent').AgentSession, request))
  return { backend, client, child, state, stopStarted, runDesktop }
}

async function fixture(nativeRewind = false) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'pion-bridge-revert-')))
  roots.push(root)
  // SDK writers and asynchronous sidebar discovery share a fixed fixture root;
  // late scans retain it after the environment stub is restored during cleanup.
  const agentDir = join(root, 'agent-data')
  vi.stubEnv('PI_CODING_AGENT_DIR', agentDir)
  const session = transcript(root, 'project', nativeRewind)
  const original = runtime('selected-backend', session.cwd, session.request.sessionPath)
  if (nativeRewind) original.backend.liveState = new LiveSessionProjection()
  const backendPool = new BackendPool()
  pools.push(backendPool)
  backendPool.add(original.backend)
  const runStore = new RunStore(join(root, 'runs.json'))
  stores.push(runStore)
  await runStore.load()
  const send = vi.fn((_channel: string, ..._args: unknown[]) => undefined)
  const pendingRequests = new PendingRequestStore({
    pushToolPermissionRequests: () => send(IPC_EVENTS.ToolPermissionRequests),
    pushExtensionUiRequests: () => send(IPC_EVENTS.ExtensionUiRequests)
  })
  requestStores.push(pendingRequests)
  const backendKeysBySessionPath = new Map([[session.request.sessionPath, original.backend.key]])
  const recreated: ReturnType<typeof runtime>[] = []
  // Only cold process construction is replaced. Pool/ensureActiveBackend, stop
  // barrier, SDK validation/append, RunStore, refresh and history APIs are real.
  // No vi.mock/doMock (and no SDK/electron singleton replacement) can leak into
  // the coverage suite's single isolate; spies below are restored after each case.
  const createBackend = vi.fn(async (key: string, cwd: string, path?: string) => {
    if (!path) throw new Error('Fixture must not create an unpersisted session runtime')
    const next = runtime(key, cwd, path)
    recreated.push(next)
    backendPool.add(next.backend)
    backendKeysBySessionPath.set(path, key)
    return next.backend
  })
  const fields = {
    policyPipes: new WeakMap([[original.client, { runDesktop: original.runDesktop, retire() {}, async confirmProcessExit() {} }]]),
    activeKey: original.backend.key as string | null,
    activeCwd: session.cwd as string | undefined,
    activeSessionPath: session.request.sessionPath as string | undefined,
    win: { webContents: { id: OWNER_ID, send } } as { webContents: { id: number; send: typeof send } } | null,
    status: { phase: 'running', cwd: session.cwd } as AgentStatus,
    stopping: false, providerMutationInFlight: false, providerReloading: false,
    providerAuthUi: { cancel: vi.fn() }, providerAuthOperation: null,
    newSessionInFlight: null as Promise<void> | null,
    sessionSelectionGeneration: 1, historyRevision: 0,
    backendPool, backendKeysBySessionPath, pendingRequests, runStore, createBackend,
    host: { sdkAgentDirPath: () => agentDir, userDataPath: () => root,
      writeClipboardText: vi.fn(), openExternal: vi.fn().mockResolvedValue(undefined) },
    sessionDiscovery: new SessionDiscovery(() => agentDir),
    desiredModes: new Map<string, AgentMode>([[original.backend.key, 'build']]),
    sessionManagers: new Map<string, SessionManager>(), sessionManagerSignatures: new Map<string, string>(),
    sessionSourceStats: new Map<string, PendingSessionSourceStat>(),
    unreadSessionPaths: new Set<string>(), yoloSessions: new Set<string>()
  }
  const bridge = Object.assign(Object.create(AgentBridge.prototype), fields) as AgentBridge
  const internals = bridge as unknown as typeof fields & {
    sessionDirFor(cwd: string): string
    ensureActiveBackend(): Promise<BackendRecord>
    stopBackend(key: string): Promise<void>
    stopHistoryWriter(backend: BackendRecord): Promise<void>
  }
  return { ...session, ...original, root, bridge, internals, send, runStore, backendPool,
    pendingRequests, createBackend, recreated }
}

type Fixture = Awaited<ReturnType<typeof fixture>>

function nativeHooks(h: Fixture) {
  return {
    source: { cwd: h.cwd, sessionPath: h.request.sessionPath, sessionId: h.request.sessionId, selectionRevision: 1 },
    assertCurrent: vi.fn(), beforeMutation: vi.fn(), committed: vi.fn<(path?: string) => void>(),
    realTarget: vi.fn<import('../../../src/shared/desktop-protocol/native-p4-sessions').NativeP4SessionCoreHooks['realTarget']>(),
    completed: vi.fn(), warning: vi.fn<(warning: string) => void>()
  }
}

function operation(h: Fixture, overrides: Partial<RunOperation> = {}): RunOperation {
  return {
    id: 'finished-run', cwd: h.cwd, sessionPath: h.request.sessionPath, sessionId: h.request.sessionId,
    kind: 'prompt', state: 'completed', createdAt: 10, agentStartedAt: 11, settledAt: 12,
    prompt: { message: 'historical prompt', images: [] }, promptPreview: 'historical prompt',
    usage: { ...EMPTY_TOKEN_USAGE, total: 23, costUsd: 0.25 }, tools: [], compactions: [], revision: 0,
    ...overrides
  }
}

function unchanged(h: Fixture, before: Buffer): void {
  expect(readFileSync(h.request.sessionPath)).toEqual(before)
  expect(h.client.prompt).not.toHaveBeenCalled()
  expect(h.client.steer).not.toHaveBeenCalled()
}

function addPending(h: Fixture, kind: 'permission' | 'extension', sessionPath = h.request.sessionPath): void {
  const shared = {
    id: 'pending', cwd: h.cwd, sessionPath, createdAt: 1, timeoutAt: 60_001
  }
  const pending = {
    backendKey: sessionPath === h.request.sessionPath ? h.backend.key : 'background-backend',
    extensionRequestId: 'extension-pending', timeout: setTimeout(() => undefined, 60_000)
  }
  if (kind === 'permission') {
    h.pendingRequests.addToolPermission(shared.id, { ...pending, request: {
      ...shared, toolName: 'write', category: 'write', policyCategories: ['write'],
      summary: 'Write a file', detail: 'fixture', risks: [], canRemember: true
    } })
  } else {
    h.pendingRequests.addExtensionUi(shared.id, { ...pending, request: {
      ...shared, method: 'confirm', title: 'Confirm fixture action'
    } })
  }
}

function holdStop(h: Fixture) {
  const stopped = deferred<void>(undefined)
  h.client.stop.mockImplementation(async () => {
    h.stopStarted.resolve()
    await stopped.promise
    h.client.process = null // SDK stop clears this just before resolving, ahead of a possible late SIGKILL exit.
  })
  return stopped
}

async function finishRestart(h: Fixture): Promise<void> {
  await Promise.all(h.backendPool.pendingStarts())
  // Also await a state read; the deferred ensureActiveBackend continuation uses
  // only this in-process client, never a real runtime or a model request.
  await h.bridge.getSessionInfo()
}

async function timeoutWriter(h: Fixture): Promise<void> {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  const stopped = holdStop(h)
  stopped.resolve()
  const result = observe(h.bridge.revertMessage(h.request, OWNER_ID))
  await h.stopStarted.promise
  await vi.advanceTimersByTimeAsync(5_001)
  expect(await result).toMatchObject({ ok: false, error: expect.objectContaining({
    message: expect.stringMatching(/Timed out.*exit and stdio close/)
  }) })
}

describe('AgentBridge conversation-only message revert', () => {
  afterEach(async () => {
    // Release all deliberate race barriers, including on an assertion failure.
    releases.splice(0).forEach((release) => release())
    children.forEach((child) => child.exit())
    // A released undo can still append/read the JSONL and schedule a cold
    // restart. Settle it before snapshotting starts or deleting its fixtures.
    await Promise.all(observations.splice(0))
    await Promise.all(pools.splice(0).flatMap((pool) => pool.pendingStarts()).map((start) => start.catch(() => undefined)))
    children.splice(0).forEach((child) => child.exit())
    releases.splice(0).forEach((release) => release())
    requestStores.splice(0).forEach((store) => store.clearAll())
    await Promise.all(stores.splice(0).map((store) => store.flush()))
    vi.restoreAllMocks()
    vi.useRealTimers()
    vi.unstubAllEnvs()
    roots.splice(0).forEach((root) => rmSync(root, { recursive: true, force: true }))
  })

  it('requires the bound host owner', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    await expect(h.bridge.revertMessage(h.request, OWNER_ID + 1)).rejects.toThrow('所属主窗口')
    h.internals.win = null
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('所属主窗口')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it.each([
    ['missing request', null], ['missing expected leaf', { expectedLeafId: undefined }],
    ['empty path', { sessionPath: '' }], ['empty session id', { sessionId: '' }], ['empty entry id', { entryId: '' }],
    ['non-string leaf', { expectedLeafId: 7 }]
  ] satisfies [string, Record<string, unknown> | null][])('rejects malformed rewind requests: %s', async (_name, patch) => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    const request = patch === null ? null : { ...h.request, ...patch }
    await expect(h.bridge.revertMessage(request as MessageRevertRequest, OWNER_ID)).rejects.toThrow('参数')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it.each(['active path', 'backend path', 'no backend', 'starting', 'error'] as const)(
    'rejects a backend which is not the ready selected session: %s', async (kind) => {
      const h = await fixture()
      const before = readFileSync(h.request.sessionPath)
      if (kind === 'active path') h.internals.activeSessionPath = join(h.root, 'other.jsonl')
      else if (kind === 'backend path') h.backend.sessionPath = join(h.root, 'other.jsonl')
      else if (kind === 'no backend') h.backendPool.delete(h.backend.key)
      else h.backend.phase = kind
      await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('所选会话就绪')
      expect(h.client.getState).not.toHaveBeenCalled()
      expect(h.client.stop).not.toHaveBeenCalled()
      unchanged(h, before)
    }
  )

  it.each([
    ['streaming', { isStreaming: true }], ['compacting', { isCompacting: true }],
    ['SDK pending queue', { pendingMessageCount: 1 }], ['session id', { sessionId: 'stale-id' }],
    ['session path', { sessionFile: '/different-session.jsonl' }], ['missing session file', { sessionFile: undefined }]
  ] satisfies [string, Partial<RpcState>][])('revalidates RPC %s before stopping the writer', async (_name, patch) => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    Object.assign(h.state, patch)
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('会话状态已变化')
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.backend.busy).toBe(false)
    expect(h.backend.historyMutation).toBe(false)
    unchanged(h, before)
  })

  it.each(['stale leaf', 'null leaf', 'missing entry', 'assistant entry'] as const)(
    'requires an exact expected leaf and a selected-branch user entry: %s', async (kind) => {
      const h = await fixture()
      const before = readFileSync(h.request.sessionPath)
      const request = { ...h.request }
      if (kind === 'stale leaf') request.expectedLeafId = h.parentId
      else if (kind === 'null leaf') request.expectedLeafId = null
      else request.entryId = kind === 'missing entry' ? 'missing' : h.oldReply
      await expect(h.bridge.revertMessage(request, OWNER_ID)).rejects.toThrow('分支已变化')
      expect(h.client.stop).not.toHaveBeenCalled()
      unchanged(h, before)
    }
  )

  it.each([
    ['running', { busy: true }], ['compacting', { compacting: true }], ['retry', { awaitingRetry: true }],
    ['active run', { activeRunId: 'active' }], ['pending run', { pendingRunIds: ['pending'] }],
    ['local follow-up', { localFollowUps: [{ runId: 'queued', text: 'later', images: [] }] }],
    ['companion run', { companionRunIds: ['companion'] }], ['direct steering', { directSteering: ['direct'] }],
    ['native steering', { rawQueue: { steering: ['steer'], followUp: [] } }],
    ['native follow-up', { rawQueue: { steering: [], followUp: ['follow'] } }],
    ['dispatch flag', { localQueueDispatching: true }],
    ['dispatch promise', { localQueueDispatchPromise: Promise.resolve() }],
    ['completion promise', { runCompletionPromise: Promise.resolve() }],
    ['checkpoint creation', { checkpointCreatePromise: Promise.resolve() }],
    ['checkpoint refresh', { checkpointRefreshPromise: Promise.resolve(null) }],
    ['subagents transition', { subagentsModePending: true }]
  ] satisfies [string, Partial<BackendRecord>][])('holds the idle gate for %s', async (_name, patch) => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    Object.assign(h.backend, patch)
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('清空排队消息')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.createBackend).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it('rejects rewind when the host is closing', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    h.internals.stopping = true
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('宿主正在关闭')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it.each(['provider mutation', 'new session', 'pending backend start'] as const)(
    'keeps an unrelated %s outside the selected rewind', async (kind) => {
      const h = await fixture()
      if (kind === 'provider mutation') h.internals.providerMutationInFlight = true
      else if (kind === 'new session') h.internals.newSessionInFlight = Promise.resolve()
      else {
        const start = deferred(h.backend)
        void h.backendPool.start('pending-start', () => start.promise, '/other')
      }
      const result = await h.bridge.revertMessage(h.request, OWNER_ID)
      expect(result.entryId).toBe(h.selected)
      expect(h.client.stop).toHaveBeenCalledOnce()
      expect(h.client.prompt).not.toHaveBeenCalled()
      if (kind === 'pending backend start') expect(h.backendPool.hasPendingStartForCwd('/other')).toBe(true)
    }
  )

  it.each(['permission', 'extension'] as const)('rejects a pending %s interaction for the selected session', async (kind) => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    addPending(h, kind)
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('清空排队消息')
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(kind === 'permission' ? h.bridge.getPendingToolPermissionRequests() : h.bridge.getPendingExtensionUiRequests())
      .toHaveLength(1)
    unchanged(h, before)
  })

  it.each(['queued', 'dispatching', 'running', 'ending'] as const)('consults durable %s runs even when the local queue is empty', async (state) => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    h.runStore.create(operation(h, { state }))
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('清空排队消息')
    expect(h.client.stop).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it('finds an older queued run beyond even the maximum RunStore display page', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    h.runStore.create(operation(h, { id: 'hidden-queue', state: 'queued', createdAt: 1, agentStartedAt: undefined }))
    for (let n = 0; n < 101; n++) h.runStore.create(operation(h, { id: `finished-${n}`, createdAt: 100 + n }))
    expect(h.runStore.list({ sessionPath: h.request.sessionPath, limit: 100 })).toHaveLength(100)
    expect(h.runStore.list({ sessionPath: h.request.sessionPath, limit: 100 }).some((run) => run.id === 'hidden-queue')).toBe(false)
    expect(h.runStore.hasUnsettledSessionRuns(h.request.sessionPath)).toBe(true)
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('清空排队消息')
    expect(h.client.stop).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it('commits one marker in the same file, preserves old entries/files/checkpoints/billing, and returns the exact draft', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath, 'utf8')
    const oldEntries = h.manager.getEntries()
    const workspaceFile = join(h.cwd, 'edited-by-agent.txt')
    writeFileSync(workspaceFile, 'Keep project changes made after this prompt\n')
    const checkpoint = { id: 'checkpoint', cwd: h.cwd, createdAt: 1,
      worktreeTree: 'historical-worktree-tree', indexTree: 'historical-index-tree', state: 'ready' as const }
    h.backend.checkpoint = checkpoint
    h.backend.checkpointStatus = { id: checkpoint.id, cwd: h.cwd, createdAt: 1,
      state: 'ready', hasChanges: true, changedFileCount: 1 }
    h.runStore.create(operation(h, { checkpoint, contextTokens: 100, contextPressure: 0.5,
      liveUsage: { ...EMPTY_TOKEN_USAGE, total: 9 } }))
    const priorRun = h.runStore.get('finished-run')!
    // Unrelated projects' queues and prompts are not authority over this session.
    const backgroundPath = join(h.root, 'background.jsonl')
    h.runStore.create(operation(h, { id: 'background-queue', sessionPath: backgroundPath, state: 'queued' }))
    addPending(h, 'permission', backgroundPath)
    addPending(h, 'extension', backgroundPath)
    await h.bridge.getEntriesPage(undefined, 1, h.request.sessionPath) // seed the old manager/signature cache
    expect(h.internals.sessionManagers.has(h.request.sessionPath)).toBe(true)

    const result: MessageRevertResult = await h.bridge.revertMessage(h.request, OWNER_ID)
    await finishRestart(h)
    expect(result).toEqual({ sessionPath: h.request.sessionPath, sessionId: h.request.sessionId,
      entryId: h.selected, previousLeafId: h.request.expectedLeafId,
      leafId: result.leafId, text: h.text, images: h.images })
    const reopened = SessionManager.open(h.request.sessionPath)
    const after = readFileSync(h.request.sessionPath, 'utf8')
    expect(after.startsWith(before)).toBe(true)
    expect(after.slice(before.length).trim().split('\n')).toHaveLength(1)
    expect(reopened.getSessionId()).toBe(h.request.sessionId)
    expect(reopened.getLeafId()).toBe(result.leafId)
    expect(reopened.getEntries().slice(0, -1)).toEqual(oldEntries)
    expect(reopened.getBranch(h.request.expectedLeafId!)).toEqual(oldEntries)
    expect(reopened.getBranch().map((entry) => entry.id)).toEqual([...h.prefixIds, result.leafId])
    expect(reopened.getEntry(result.leafId)).toMatchObject({ type: 'custom', customType: 'pion-message-revert',
      parentId: h.parentId, data: { version: 1, entryId: h.selected, previousLeafId: h.request.expectedLeafId } })
    expect(h.internals.activeSessionPath).toBe(h.request.sessionPath)
    expect(h.internals.activeKey).toBe(h.backend.key)
    expect(h.internals.desiredModes.get(h.backend.key)).toBe('plan')
    expect(h.createBackend).toHaveBeenCalledTimes(1)
    expect(h.createBackend).toHaveBeenCalledWith(h.backend.key, h.cwd, h.request.sessionPath, undefined, false)
    expect(h.backendPool.get(h.backend.key)).toBe(h.recreated[0].backend)
    expect(h.recreated[0].client.prompt).not.toHaveBeenCalled()
    expect(h.client.stop).toHaveBeenCalledTimes(1)
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect(readFileSync(workspaceFile, 'utf8')).toBe('Keep project changes made after this prompt\n')
    expect(existsSync(join(h.cwd, '.git'))).toBe(false) // no repository or Git subprocess is needed by undo
    expect(h.backend.checkpointStatus?.state).toBe('ready')
    expect(h.runStore.get('finished-run')).toEqual({ ...priorRun, contextTokens: undefined,
      contextPressure: undefined, contextUsagePending: true, liveUsage: undefined, revision: priorRun.revision + 1 })
    expect(h.runStore.get('background-queue')?.state).toBe('queued')
    expect(h.bridge.getPendingToolPermissionRequests()).toHaveLength(1)
    expect(h.bridge.getPendingExtensionUiRequests()).toHaveLength(1)
  })

  it.each(['SDK stop', 'process exit', 'stdio close'] as const)('does not open or append with the SDK while %s is still pending', async (last) => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    const stopped = holdStop(h)
    const open = vi.spyOn(SessionManager, 'open') // observe the real SDK, do not replace it
    const append = vi.spyOn(SessionManager.prototype, 'appendCustomEntry')
    const result = observe(h.bridge.revertMessage(h.request, OWNER_ID))
    await h.stopStarted.promise
    expect(h.client.process).toBe(h.child)
    if (last === 'SDK stop') h.child.exit()
    else {
      stopped.resolve()
      if (last === 'stdio close') h.child.exit(false)
    }
    await Promise.resolve()
    expect(open).not.toHaveBeenCalled()
    expect(append).not.toHaveBeenCalled()
    expect(h.createBackend).not.toHaveBeenCalled()
    expect(h.backend.historyMutation).toBe(true)
    expect(h.backend.busy).toBe(true)
    unchanged(h, before)
    stopped.resolve()
    h.child.exit()
    expect(await result).toMatchObject({ ok: true, value: { text: h.text, images: h.images } })
    expect(append).toHaveBeenCalledWith('pion-message-revert', expect.objectContaining({ entryId: h.selected }))
    await finishRestart(h)
  })

  it('holds the stopped backend through actual RPC cleanup, then releases its path', async () => {
    const h = await fixture()
    const rpc = deferred<void>(undefined)
    h.backend.controlDispatchPromises = new Set([rpc.promise])
    let finished = false
    const stopping = observe(h.internals.stopBackend(h.backend.key)).then(result => { finished = true; return result })
    await h.stopStarted.promise
    await Promise.resolve()
    expect(finished).toBe(false)
    expect(h.backendPool.get(h.backend.key)).toBe(h.backend)
    rpc.resolve()
    expect(await stopping).toMatchObject({ ok: true })
    expect(h.client.stop).toHaveBeenCalledTimes(1)
    expect(h.backendPool.get(h.backend.key)).toBeUndefined()
    expect(h.internals.backendKeysBySessionPath.has(h.request.sessionPath)).toBe(false)
  })

  it('bounds history UI waiting for actual RPC cleanup after the process closes, then releases the original barrier', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const h = await fixture()
    const rpc = deferred<void>(undefined)
    h.backend.controlDispatchPromises = new Set([rpc.promise])
    const waiting = observe(h.internals.stopHistoryWriter(h.backend))
    await h.stopStarted.promise
    expect(h.child.exitCode).toBe(0)
    await vi.advanceTimersByTimeAsync(5_001)
    expect(await waiting).toMatchObject({ ok: false, error: expect.objectContaining({ message: expect.stringContaining('Timed out') }) })
    expect(h.backend.historyStop!.client).toBe(h.client)
    expect(h.backendPool.get(h.backend.key)).toBe(h.backend)
    const shutdown = observe(h.bridge.stop())
    rpc.resolve()
    await h.backend.historyStop!.promise
    expect(await shutdown).toMatchObject({ ok: true })
    expect(h.backend.historyStopFailed).toBe(false)
    expect(h.backendPool.get(h.backend.key)).toBeUndefined()
    expect(h.internals.backendKeysBySessionPath.size).toBe(0)
    expect(h.client.stop).toHaveBeenCalledTimes(1)
  })

  it('shares a stable captured-startup adapter across repeated UI waits and application shutdown', async () => {
    const h = await fixture()
    h.backend.startupProcess = h.child
    h.client.process = null
    const stopped = holdStop(h)
    const first = observe(h.internals.stopHistoryWriter(h.backend))
    const second = observe(h.internals.stopHistoryWriter(h.backend))
    await h.stopStarted.promise
    const shutdown = observe(h.bridge.stop())
    stopped.resolve()
    h.child.exit()
    expect(await first).toMatchObject({ ok: true })
    expect(await second).toMatchObject({ ok: true })
    expect(await shutdown).toMatchObject({ ok: true })
    expect(h.client.stop).toHaveBeenCalledTimes(1)
  })

  it('shares an unknown process-stop result and retains the exact backend and path', async () => {
    const h = await fixture()
    h.client.process = null
    const stopping = h.bridge.stop()
    await expect(stopping).rejects.toMatchObject({ closeUnknown: true })
    expect(h.bridge.stop()).toBe(stopping)
    expect(h.backend.historyStopFailed).toBe(true)
    expect(h.backendPool.get(h.backend.key)).toBe(h.backend)
    expect(h.internals.backendKeysBySessionPath.get(h.request.sessionPath)).toBe(h.backend.key)
    expect(h.client.stop).not.toHaveBeenCalled()
  })

  it('aggregates shutdown cleanup/storage failures while preserving the real closeUnknown cause', async () => {
    const h = await fixture()
    const application = Object.assign(new Error('unknown runtime replacement'), { closeUnknown: true })
    h.backend.capability = { applyPromise: Promise.reject(application) } as NonNullable<BackendRecord['capability']>
    const interruption = Object.assign(new Error('unknown interruption RPC'), { closeUnknown: true })
    const stop = new Error('actual process stop failed')
    const storage = new Error('run storage failed')
    vi.spyOn(h.bridge as unknown as { interruptBackendRuns(backend: BackendRecord, reason: string): Promise<void> },
      'interruptBackendRuns').mockRejectedValueOnce(interruption)
    h.client.stop.mockImplementationOnce(async () => { h.child.exit(); throw stop })
    vi.spyOn(h.internals.runStore, 'flush').mockRejectedValueOnce(storage)
    const result = await observe(h.bridge.stop())
    expect(result).toMatchObject({ ok: false, error: expect.objectContaining({ closeUnknown: true, errors: expect.arrayContaining([application, interruption, storage]) }) })
    if (!result.ok) {
      const errors = (result.error as AggregateError).errors as Error[]
      expect(errors.some(error => error.message === stop.message)).toBe(true)
    }
    expect(h.backendPool.get(h.backend.key)).toBeUndefined()
    expect(h.backend.historyStopFailed).toBe(false)
    expect(h.client.stop).toHaveBeenCalledTimes(1)
  })

  it.each(['replacement', 'initialization', 'interruption persistence'] as const)(
    'stops backend B while backend A still owns pending %s', async (phase) => {
      const h = await fixture()
      const other = transcript(h.root, 'other-project')
      const second = runtime('other-backend', other.cwd, other.request.sessionPath)
      h.backendPool.add(second.backend)
      h.internals.backendKeysBySessionPath.set(other.request.sessionPath, second.backend.key)
      const pending = deferred<void>(undefined)
      if (phase === 'replacement') h.backend.capability = { applyPromise: pending.promise } as NonNullable<BackendRecord['capability']>
      else if (phase === 'initialization') h.backend.startPromise = pending.promise
      else {
        const target = h.bridge as unknown as { interruptBackendRuns(backend: BackendRecord, reason: string): Promise<void> }
        const interrupt = target.interruptBackendRuns.bind(h.bridge)
        vi.spyOn(target, 'interruptBackendRuns').mockImplementation((backend, reason) =>
          backend === h.backend ? pending.promise : interrupt(backend, reason))
      }
      let finished = false
      const shutdown = observe(h.bridge.stop()).then(result => { finished = true; return result })
      try {
        await vi.waitFor(() => expect(second.client.stop).toHaveBeenCalledTimes(1))
        await vi.waitFor(() => expect(h.backendPool.get(second.backend.key)).toBeUndefined())
        expect(finished).toBe(false)
        if (phase !== 'interruption persistence') {
          expect(h.client.stop).not.toHaveBeenCalled()
          expect(h.backendPool.get(h.backend.key)).toBe(h.backend)
        } else expect(h.client.stop).toHaveBeenCalledTimes(1)
      } finally {
        pending.resolve()
        expect(await shutdown).toMatchObject({ ok: true })
      }
      expect(h.client.stop).toHaveBeenCalledTimes(1)
      expect(h.backendPool.size).toBe(0)
    }
  )

  it('shares the history stop barrier when application shutdown overlaps a pending SDK stop', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    const stopped = holdStop(h)
    const reverted = observe(h.bridge.revertMessage(h.request, OWNER_ID))
    await h.stopStarted.promise
    const shutdown = observe(h.bridge.stop())
    try {
      // Shutdown has reached its SDK-stop phase; an already-owned stop stays single.
      await vi.waitFor(() => expect(h.internals.activeKey).toBeNull())
      expect(h.client.stop).toHaveBeenCalledTimes(1)
    } finally {
      stopped.resolve()
      h.child.exit()
      await Promise.all([reverted, shutdown])
    }
    expect(h.createBackend).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it('quarantines a running writer with an already-lost handle before opening history', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    h.client.process = null
    const open = vi.spyOn(SessionManager, 'open')
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('shutdown is unknown')
    expect(open).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.backend.historyStopFailed).toBe(true)
    expect(h.backendPool.get(h.backend.key)).toBe(h.backend)
    expect(h.internals.backendKeysBySessionPath.get(h.request.sessionPath)).toBe(h.backend.key)
    expect(h.createBackend).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it('quarantines a timed-out writer, then restores sending after late close without replaying undo or starting automatically', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    const open = vi.spyOn(SessionManager, 'open')
    await timeoutWriter(h)
    expect(open).not.toHaveBeenCalled()
    expect(h.backend).toMatchObject({ historyStopFailed: true, phase: 'error', historyMutation: false, busy: false })
    const pendingStatus = h.bridge.getStatus()
    expect(pendingStatus).toMatchObject({ phase: 'error', error: expect.stringContaining('等待退出收尾') })
    expect(h.backendPool.get(h.backend.key)).toBe(h.backend)
    expect(h.internals.backendKeysBySessionPath.get(h.request.sessionPath)).toBe(h.backend.key)
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('就绪')
    await expect(h.bridge.withSessionOperation(() => h.bridge.send('must not reuse writer'))).rejects.toThrow('重启 Oneiron')
    await expect(h.bridge.withSessionOperation(() => h.bridge.queue('must not enqueue'))).rejects.toThrow('重启 Oneiron')
    await expect(h.bridge.withSessionOperation(() => h.bridge.deleteSession(h.request.sessionPath))).rejects.toThrow('重启 Oneiron')
    expect(h.client.stop).toHaveBeenCalledTimes(1)
    expect(h.createBackend).not.toHaveBeenCalled()
    expect(h.child.listenerCount('exit')).toBeGreaterThan(0)
    expect(h.child.listenerCount('close')).toBeGreaterThan(0)
    expect(h.bridge.getStatus()).toBe(pendingStatus)
    // Late real closure releases this writer's isolation; the failed undo stays failed.
    h.child.exit()
    await h.backend.historyStop!.promise
    expect(h.backend.historyStopFailed).toBe(false)
    expect(h.backendPool.get(h.backend.key)).toBeUndefined()
    expect(h.internals.backendKeysBySessionPath.has(h.request.sessionPath)).toBe(false)
    expect(h.bridge.getStatus()).toMatchObject({ phase: 'ready', cwd: h.cwd, error: undefined })
    expect(h.createBackend).not.toHaveBeenCalled()
    unchanged(h, before)
    await expect(h.bridge.withSessionOperation(() => h.bridge.send('explicit input after late close'))).resolves.toBeUndefined()
    expect(h.createBackend).toHaveBeenCalledTimes(1)
    expect(h.recreated[0].client.prompt).toHaveBeenCalledExactlyOnceWith('explicit input after late close', [])
    expect(readFileSync(h.request.sessionPath)).toEqual(before)
  })

  it.each(['another error', 'selection round trip', 'replacement backend'] as const)(
    'preserves current status after late history close with %s', async (phase) => {
      const h = await fixture()
      await timeoutWriter(h)
      if (phase === 'another error') h.internals.status = { phase: 'error', cwd: h.cwd, error: 'independent current error' }
      else if (phase === 'selection round trip') {
        await expect(h.bridge.withSessionOperation(() => h.bridge.switchSession(h.request.sessionPath))).resolves.toEqual({ cancelled: false })
        expect(h.backendPool.get(h.backend.key)).toBe(h.backend)
      }
      else h.backendPool.add(runtime(h.backend.key, h.cwd, h.request.sessionPath).backend)
      const status = h.bridge.getStatus()
      h.child.exit()
      await h.backend.historyStop!.promise
      expect(h.bridge.getStatus()).toEqual(status)
      expect(h.createBackend).not.toHaveBeenCalled()
    }
  )

  it.each([
    ['rename', (h: Fixture) => h.bridge.renameSession('renamed after uncertain exit')],
    ['compact', (h: Fixture) => h.bridge.compactNow('must not compact a quarantined writer')]
  ] satisfies [string, (h: Fixture) => Promise<unknown>][])('does not reuse a quarantined writer through %s either', async (_name, mutate) => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    await timeoutWriter(h)
    await expect(h.bridge.withSessionOperation(() => mutate(h))).rejects.toThrow(/重启 Oneiron|退出状态/)
    expect(h.client.setSessionName).not.toHaveBeenCalled()
    expect(h.client.compact).not.toHaveBeenCalled()
    expect(h.createBackend).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it('keeps the actual shutdown pending after a UI timeout and releases only after late real exit/stdio', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    await timeoutWriter(h)
    let finished = false
    const shutdown = observe(h.bridge.stop()).then(result => { finished = true; return result })
    await vi.advanceTimersByTimeAsync(30_000)
    expect(finished).toBe(false)
    expect(h.backendPool.get(h.backend.key)).toBe(h.backend)
    expect(h.internals.backendKeysBySessionPath.get(h.request.sessionPath)).toBe(h.backend.key)
    expect(h.client.stop).toHaveBeenCalledTimes(1)
    await expect(h.bridge.withSessionOperation(() => h.bridge.switchSession(h.request.sessionPath))).rejects.toThrow('宿主正在关闭')
    h.child.exit(false)
    await Promise.resolve()
    expect(finished).toBe(false)
    h.child.close()
    expect(await shutdown).toMatchObject({ ok: true })
    expect(h.backendPool.size).toBe(0)
    expect(h.internals.backendKeysBySessionPath.size).toBe(0)
    expect(h.createBackend).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it('allows an unrelated session while the timed-out writer and its path stay retained', async () => {
    const h = await fixture()
    const other = transcript(h.root, 'unrelated-project')
    const before = readFileSync(h.request.sessionPath)
    await timeoutWriter(h)
    await h.bridge.start(other.cwd)
    await expect(h.bridge.switchSession(other.request.sessionPath)).resolves.toEqual({ cancelled: false })
    await finishRestart(h)
    expect(h.createBackend).toHaveBeenCalledExactlyOnceWith(other.request.sessionPath, other.cwd, other.request.sessionPath, undefined, false)
    await expect(h.bridge.switchSession(h.request.sessionPath)).resolves.toEqual({ cancelled: false })
    expect(h.internals.activeSessionPath).toBe(h.request.sessionPath)
    await expect(h.bridge.withSessionOperation(() => h.bridge.send('retained writer'))).rejects.toThrow('重启 Oneiron')
    expect(h.backendPool.get(h.backend.key)).toBe(h.backend)
    expect(h.createBackend).toHaveBeenCalledTimes(1)
    unchanged(h, before)
  })

  it('rejects migration of a quarantined source before filesystem changes', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    const targetCwd = join(h.root, 'migration-target')
    const targetDir = h.internals.sessionDirFor(targetCwd)
    await timeoutWriter(h)
    h.client.getState.mockClear()
    const open = vi.spyOn(SessionManager, 'open')
    await expect(h.bridge.migrateSessionToProject(targetCwd)).rejects.toThrow('重启 Oneiron')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(open).not.toHaveBeenCalled()
    expect(existsSync(targetDir)).toBe(false)
    expect(h.createBackend).not.toHaveBeenCalled()
    unchanged(h, before)
  })

  it('rejects migration onto a quarantined destination while its writer remains retained', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    await timeoutWriter(h)
    const sourceCwd = join(h.root, 'migration-source')
    mkdirSync(sourceCwd)
    const source = join(sourceCwd, basename(h.request.sessionPath))
    const lines = before.toString('utf8').split('\n')
    lines[0] = JSON.stringify({ ...JSON.parse(lines[0]), cwd: sourceCwd })
    writeFileSync(source, lines.join('\n'))
    const sourceBefore = readFileSync(source)
    await h.bridge.start(sourceCwd)
    h.internals.activeKey = source
    h.internals.activeSessionPath = source
    await expect(h.bridge.migrateSessionToProject(h.cwd)).rejects.toThrow('仍由其他后端占用')
    expect(h.createBackend).not.toHaveBeenCalled()
    expect(readFileSync(source)).toEqual(sourceBefore)
    unchanged(h, before)
  })

  it.each(['state', 'stop'] as const)('does not mutate either session after selection changes during %s', async (phase) => {
    const h = await fixture()
    const other = transcript(h.root, 'other-project')
    const before = readFileSync(h.request.sessionPath)
    const otherBefore = readFileSync(other.request.sessionPath)
    const state = deferred(h.state)
    const entered = deferred<void>(undefined)
    const stopped = holdStop(h)
    if (phase === 'state') h.client.getState.mockImplementationOnce(async () => { entered.resolve(); return state.promise })
    const result = observe(h.bridge.revertMessage(h.request, OWNER_ID))
    await (phase === 'state' ? entered.promise : h.stopStarted.promise)
    // Navigation retires the old mutation while its original writer still owns cleanup.
    await expect(h.bridge.withSessionOperation(() => h.bridge.switchSession(other.request.sessionPath))).resolves.toEqual({ cancelled: false })
    state.resolve(h.state)
    stopped.resolve()
    h.child.exit()
    expect(await result).toMatchObject({ ok: false, error: expect.objectContaining({ message: '会话已切换，未撤销消息' }) })
    expect(h.internals.activeSessionPath).toBe(other.request.sessionPath)
    expect(h.backendPool.get(h.backend.key)).toBe(phase === 'state' ? h.backend : undefined)
    expect(h.client.stop).toHaveBeenCalledTimes(phase === 'state' ? 0 : 1)
    expect(h.createBackend).toHaveBeenCalledOnce()
    expect(h.createBackend.mock.calls[0][2]).toBe(other.request.sessionPath)
    expect(readFileSync(other.request.sessionPath)).toEqual(otherBefore)
    unchanged(h, before)
  })

  it('detects an away-and-back selection generation and a changed owner during state loading', async () => {
    for (const change of ['generation', 'owner'] as const) {
      const h = await fixture()
      const before = readFileSync(h.request.sessionPath)
      const state = deferred(h.state)
      h.client.getState.mockReturnValueOnce(state.promise)
      const result = observe(h.bridge.revertMessage(h.request, OWNER_ID))
      if (change === 'generation') h.internals.sessionSelectionGeneration += 2
      else h.internals.win!.webContents.id += 1
      state.resolve(h.state)
      expect(await result).toMatchObject({ ok: false, error: expect.objectContaining({ message: '会话已切换，未撤销消息' }) })
      expect(h.client.stop).not.toHaveBeenCalled()
      unchanged(h, before)
    }
  })

  it('revalidates the leaf on disk after the old writer exits, not only its earlier RPC snapshot', async () => {
    const h = await fixture()
    const stopped = holdStop(h)
    const result = observe(h.bridge.revertMessage(h.request, OWNER_ID))
    await h.stopStarted.promise
    // Simulate the old process's final persisted record before its exit signal.
    const finalRecord = SessionManager.open(h.request.sessionPath).appendSessionInfo('late persisted name')
    const before = readFileSync(h.request.sessionPath)
    stopped.resolve()
    h.child.exit()
    expect(await result).toMatchObject({ ok: false, error: expect.objectContaining({ message: expect.stringContaining('分支已变化') }) })
    await finishRestart(h)
    expect(SessionManager.open(h.request.sessionPath).getLeafId()).toBe(finalRecord)
    expect(h.backend.historyStopFailed).not.toBe(true)
    unchanged(h, before)
  })

  it.each(['plan', 'build'] as const)('does not advance the expected leaf at real plan-only shutdown in %s mode', async (mode) => {
    const h = await fixture()
    const writer = SessionManager.open(h.request.sessionPath)
    const plan = planLifecycle(writer)
    await plan.event('session_start')
    await plan.command('start')
    if (mode === 'build') await plan.command('exit')
    // The current leaf is a real extension state entry, not an artificial RPC
    // snapshot that omits the runtime's session_shutdown behavior.
    h.request.expectedLeafId = writer.getLeafId()
    const oldBranch = writer.getBranch()
    const before = readFileSync(h.request.sessionPath, 'utf8')
    let shutdownLeaf: string | null = null
    h.client.getEntries.mockImplementation(async () => ({ entries: writer.getEntries(), leafId: writer.getLeafId() }))
    h.client.stop.mockImplementation(async () => {
      h.stopStarted.resolve()
      await plan.event('session_shutdown')
      shutdownLeaf = writer.getLeafId()
      h.child.exit()
      h.client.process = null
    })
    const result = await h.bridge.revertMessage(h.request, OWNER_ID)
    await finishRestart(h)
    const reopened = SessionManager.open(h.request.sessionPath)
    expect(shutdownLeaf).toBe(h.request.expectedLeafId)
    expect(result).toMatchObject({ previousLeafId: h.request.expectedLeafId, text: h.text, images: h.images })
    expect(reopened.getLeafId()).toBe(result.leafId)
    expect(reopened.getBranch(h.request.expectedLeafId!)).toEqual(oldBranch)
    const after = readFileSync(h.request.sessionPath, 'utf8')
    expect(after.startsWith(before)).toBe(true)
    expect(after.slice(before.length).trim().split('\n')).toHaveLength(1) // only the undo marker
    expect(h.client.prompt).not.toHaveBeenCalled()
  })

  it('still rejects a stale leaf when plan shutdown legitimately persists newly captured tools', async () => {
    const h = await fixture()
    const writer = SessionManager.open(h.request.sessionPath)
    writer.appendCustomEntry('plan-mode-state', { version: 1, enabled: true })
    h.request.expectedLeafId = writer.getLeafId()
    const before = readFileSync(h.request.sessionPath, 'utf8')
    const oldBranch = writer.getBranch()
    const plan = planLifecycle(writer)
    await plan.event('session_start') // legacy entry has no saved tools; restoration captures them
    h.client.getEntries.mockImplementation(async () => ({ entries: writer.getEntries(), leafId: writer.getLeafId() }))
    h.client.stop.mockImplementation(async () => {
      h.stopStarted.resolve()
      await plan.event('session_shutdown')
      h.child.exit()
      h.client.process = null
    })
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('分支已变化')
    await finishRestart(h)
    const reopened = SessionManager.open(h.request.sessionPath)
    expect(reopened.getLeafId()).not.toBe(h.request.expectedLeafId)
    expect(reopened.getBranch(h.request.expectedLeafId!)).toEqual(oldBranch)
    expect(reopened.getBranch().at(-1)).toMatchObject({ type: 'custom', customType: 'plan-mode-state',
      data: { enabled: true, toolsBeforePlanMode: ['read', 'bash', 'edit', 'write', 'oneiron_ask_user'] } })
    const after = readFileSync(h.request.sessionPath, 'utf8')
    expect(after.startsWith(before)).toBe(true)
    expect(after.slice(before.length).trim().split('\n')).toHaveLength(1)
    expect(h.backend.historyStopFailed).not.toBe(true)
    expect(h.client.prompt).not.toHaveBeenCalled()
  })

  it('returns a successful draft even when the post-commit renderer refresh fails', async () => {
    const h = await fixture()
    const error = new Error('renderer refresh failed after durable commit')
    const warn = vi.spyOn(console, 'warn')
    h.send.mockImplementation((channel) => {
      if (channel === IPC_EVENTS.AgentState) throw error
      return undefined
    })
    const result = await h.bridge.revertMessage(h.request, OWNER_ID)
    await finishRestart(h)
    expect(result).toMatchObject({ text: h.text, images: h.images, sessionPath: h.request.sessionPath })
    expect(SessionManager.open(h.request.sessionPath).getLeafId()).toBe(result.leafId)
    expect(warn).toHaveBeenCalledWith('[oneiron] reverted history refresh failed:', error)
    expect(h.backend.historyMutation).toBe(false)
    expect(h.createBackend).toHaveBeenCalledTimes(1)
    expect(h.recreated[0].client.prompt).not.toHaveBeenCalled()
  })

  it.each(['mode metadata', 'restart notification', 'cold start', 'synchronous restart setup'] as const)(
    'keeps the durable undo result when post-commit %s fails', async (phase) => {
      const h = await fixture()
      const error = new Error(`post-commit ${phase} failed`)
      const warn = vi.spyOn(console, 'warn')
      if (phase === 'mode metadata') vi.spyOn(h.internals.desiredModes, 'set').mockImplementationOnce(() => { throw error })
      else if (phase === 'restart notification') h.send.mockImplementation((channel) => {
        if (channel === IPC_EVENTS.AgentStatus) throw error
        return undefined
      })
      else if (phase === 'cold start') h.createBackend.mockRejectedValueOnce(error)
      else vi.spyOn(h.internals, 'ensureActiveBackend').mockImplementationOnce(() => { throw error })
      const result = await h.bridge.revertMessage(h.request, OWNER_ID)
      // Failed starts are expected here, not a reason to discard the draft.
      await Promise.all(h.backendPool.pendingStarts().map((start) => start.catch(() => undefined)))
      expect(result).toMatchObject({ text: h.text, images: h.images, sessionPath: h.request.sessionPath })
      expect(SessionManager.open(h.request.sessionPath).getLeafId()).toBe(result.leafId)
      expect(h.backend.historyMutation).toBe(false)
      expect(h.backend).toMatchObject({ historyMutation: false, busy: false })
      expect(h.backend.historyStopFailed).not.toBe(true)
      if (phase === 'mode metadata') expect(warn).toHaveBeenCalledWith('[oneiron] reverted history refresh failed:', error)
      expect(h.client.prompt).not.toHaveBeenCalled()
    }
  )

  it.each(['backend start', 'state read'] as const)('retires a pre-dispatch %s when rewind replaces its writer', async phase => {
    const h = await fixture()
    const start = deferred<void>(undefined), entered = deferred<void>(undefined)
    const state = deferred(h.state)
    if (phase === 'backend start') h.backend.startPromise = start.promise
    else h.client.getState.mockImplementationOnce(async () => { entered.resolve(); return state.promise })
    const pending = observe(h.bridge.withSessionOperation(() => h.bridge.send('stale input')))
    if (phase === 'state read') await entered.promise
    const result = await h.bridge.revertMessage(h.request, OWNER_ID)
    expect(result.entryId).toBe(h.selected)
    await finishRestart(h)
    start.resolve()
    state.resolve(h.state)
    expect(await pending).toMatchObject({ ok: false })
    expect(h.client.prompt).not.toHaveBeenCalled()
    expect(h.recreated[0].client.prompt).not.toHaveBeenCalled()
    expect(h.client.stop).toHaveBeenCalledOnce()
  })

  it('keeps a dispatched run after rejection without creating a queued retry', async () => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    const dispatchError = new Error('fixture dispatch rejected')
    h.client.prompt.mockRejectedValueOnce(dispatchError)
    await expect(h.bridge.withSessionOperation(() => h.bridge.send('pre-dispatch prompt'))).rejects.toBe(dispatchError)
    // that the backend writer stopped. Keep the unknown run, not a queued retry.
    expect(h.backend.promptDispatch).toBeUndefined()
    expect(h.backend.busy).toBe(true)
    expect(h.backend.activeRunId).toEqual(expect.any(String))
    expect(h.runStore.get(h.backend.activeRunId!)).toMatchObject({
      state: 'interrupted', dispatchedAt: expect.any(Number),
      prompt: { message: 'pre-dispatch prompt' }
    })
    expect(h.backend.pendingRunIds).toEqual([])
    expect(h.backend.localFollowUps).toEqual([])
    expect(h.backend.queueAutoReady).toBe(false)
    expect(h.backend.steeringDispatchPromises ?? []).toEqual([])
    expect(h.runStore.get(h.backend.activeRunId!)?.settledAt).toBeUndefined()
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('清空排队消息')
    expect(h.client.prompt).toHaveBeenCalledTimes(1)
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(readFileSync(h.request.sessionPath)).toEqual(before)
  })

  it('does not block the selected rewind on unrelated session operations', async () => {
    const h = await fixture()
    const first = deferred('first')
    const last = deferred('last')
    const a = h.bridge.withSessionOperation(() => first.promise)
    const b = observe(h.bridge.withSessionOperation(() => last.promise))
    first.resolve('first')
    await expect(a).resolves.toBe('first')
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).resolves.toMatchObject({ entryId: h.selected })
    last.reject(new Error('last failed'))
    expect(await b).toMatchObject({ ok: false, error: expect.objectContaining({ message: 'last failed' }) })
    await expect(h.bridge.withSessionOperation(() => { throw new Error('synchronous failure') })).rejects.toThrow('synchronous failure')
    expect(h.client.stop).toHaveBeenCalledOnce()
  })

  it.each(['state', 'stop'] as const)('keeps the selected writer reserved during undo %s', async (phase) => {
    const h = await fixture()
    const before = readFileSync(h.request.sessionPath)
    const state = deferred(h.state)
    const entered = deferred<void>(undefined)
    const stopped = holdStop(h)
    if (phase === 'state') h.client.getState.mockImplementationOnce(async () => { entered.resolve(); return state.promise })
    const result = observe(h.bridge.revertMessage(h.request, OWNER_ID))
    await (phase === 'state' ? entered.promise : h.stopStarted.promise)
    expect(h.backend.historyMutation).toBe(true)
    await expect(h.bridge.withSessionOperation(() => h.bridge.send('new prompt'))).rejects.toThrow('Agent 运行状态已改变')
    await expect(h.bridge.revertMessage(h.request, OWNER_ID)).rejects.toThrow('清空排队消息')
    expect(h.client.compact).not.toHaveBeenCalled()
    expect(h.client.setSessionName).not.toHaveBeenCalled()
    expect(h.client.setModel).not.toHaveBeenCalled()
    unchanged(h, before)
    state.resolve(h.state)
    stopped.resolve()
    h.child.exit()
    expect(await result).toMatchObject({ ok: true, value: { text: h.text } })
    await finishRestart(h)
    await expect(h.bridge.withSessionOperation(() => h.bridge.setAutoRetry(false))).resolves.toBeUndefined()
    expect(h.recreated[0].client.setAutoRetry).toHaveBeenCalledWith(false)
    expect(h.backend.historyMutation).toBe(false)
  })

  it.each(['copy', 'fork'] as const)('native %s reads the selected background branch while streaming', async operation => {
    const h = await fixture(), hooks = nativeHooks(h)
    const other = join(h.root, 'other.jsonl')
    h.internals.activeSessionPath = other
    h.internals.activeKey = other
    h.backend.busy = true
    h.backend.activeRunId = 'running'
    h.state.isStreaming = true
    h.state.pendingMessageCount = 1
    const lease = h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    const { leafId, points } = await lease.forkPoints()
    expect(points).toContainEqual({ entryId: h.selected, preview: h.text })
    await lease.mutate(operation, { entryId: h.selected, expectedLeafId: leafId }, hooks)
    const [child] = hooks.realTarget.mock.calls[0]
    expect(SessionManager.open(child.sessionPath!).getHeader()?.parentSession).toBe(h.request.sessionPath)
    expect(h.internals.activeSessionPath).toBe(other)
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(hooks.completed).toHaveBeenCalledOnce()
  })

  it('uses the saved identity and rejects an old fork point when the cold branch advances', async () => {
    const h = await fixture(), hooks = nativeHooks(h)
    h.backendPool.delete(h.backend.key)
    const capture = (target = hooks.source) => h.bridge.captureNativeSessionIntent(target, OWNER_ID, hooks.assertCurrent)
    await expect(capture({ ...hooks.source, sessionId: 'other' }).forkPoints()).rejects.toThrow('identity changed')
    const { leafId, points } = await capture().forkPoints()
    expect(points).toContainEqual({ entryId: h.selected, preview: h.text })
    SessionManager.open(h.request.sessionPath).appendSessionInfo('updated')
    await expect(capture().mutate('fork', { entryId: h.selected, expectedLeafId: leafId }, hooks)).rejects.toThrow('leaf changed')
    expect(hooks.beforeMutation).not.toHaveBeenCalled()
    expect(h.createBackend).not.toHaveBeenCalled()
  })

  it('native fork refuses a missing pipe or a response from a retired selection without reading the tree', async () => {
    const h = await fixture(), hooks = nativeHooks(h)
    const lease = h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    h.runDesktop.mockImplementationOnce(async () => {
      h.internals.sessionSelectionGeneration++
      return JSON.stringify({ points: [], leafId: null })
    })
    await expect(lease.forkPoints()).rejects.toThrow('retired')
    const next = h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    h.internals.policyPipes.delete(h.client)
    await expect(next.forkPoints()).rejects.toThrow('unavailable')
    expect(h.client.getEntries).not.toHaveBeenCalled()
  })

  it('retries a native deletion from disk after its writer exited but stop reported failure', async () => {
    const h = await fixture()
    const hooks = { ...nativeHooks(h), newDraft: vi.fn() }
    const capture = () => h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    const captureSession = vi.fn(async () => {})
    Object.assign(h.bridge, { usageLedger: { captureSession } })
    h.client.stop.mockImplementationOnce(async () => { h.child.exit(); throw new Error('stop failed') })
    await expect(capture().mutate('delete', {}, hooks)).rejects.toThrow('stop failed')
    expect(h.backendPool.get(h.backend.key)).toBeUndefined()
    expect(existsSync(h.request.sessionPath)).toBe(true)
    expect(hooks.beforeMutation).not.toHaveBeenCalled()
    await capture().mutate('delete', {}, hooks)
    expect(existsSync(h.request.sessionPath)).toBe(false)
    expect(captureSession).toHaveBeenCalledExactlyOnceWith(h.request.sessionPath)
    expect(hooks.committed).toHaveBeenCalledOnce()
    expect(hooks.newDraft).toHaveBeenCalledExactlyOnceWith(h.cwd)
    expect(hooks.completed).toHaveBeenCalledOnce()
    expect(h.client.stop).toHaveBeenCalledOnce()
    expect(h.createBackend).not.toHaveBeenCalled()
  })

  it('only stops the selected idle writer for native delete, even with a different active key', async () => {
    const h = await fixture(), hooks = nativeHooks(h)
    const other = join(h.root, 'other.jsonl')
    h.internals.activeSessionPath = other
    h.internals.activeKey = other
    Object.assign(h.bridge, { usageLedger: { captureSession: async () => {} } })
    const remove = () => h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent).mutate('delete', {}, hooks)
    h.backend.busy = true
    await expect(remove()).rejects.toThrow('pending')
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(existsSync(h.request.sessionPath)).toBe(true)
    h.backend.busy = false
    await remove()
    expect(h.client.stop).toHaveBeenCalledOnce()
    expect(h.internals.activeSessionPath).toBe(other)
    expect(existsSync(h.request.sessionPath)).toBe(false)
    expect(hooks.completed).toHaveBeenCalledOnce()
  })

  it('keeps the native file lease after process exit through publication and source removal', async () => {
    const h = await fixture(), hooks = nativeHooks(h)
    const destinationCwd = join(h.root, 'destination')
    mkdirSync(destinationCwd)
    const target = join(h.internals.sessionDirFor(destinationCwd), basename(h.request.sessionPath))
    const captureSession = vi.fn(async () => {
      expect(h.backendPool.get(h.backend.key)).toBeUndefined()
      expect(h.internals.backendKeysBySessionPath.has(h.request.sessionPath)).toBe(false)
      expect(existsSync(h.request.sessionPath)).toBe(true)
    })
    Object.assign(h.bridge, { usageLedger: { captureSession } })
    const lease = h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    await lease.mutate('migrate', { destinationCwd }, hooks)
    expect(captureSession).toHaveBeenCalledTimes(2)
    expect(hooks.warning).not.toHaveBeenCalled()
    expect(hooks.committed).toHaveBeenCalledWith(target)
    expect(hooks.completed).toHaveBeenCalledOnce()
    expect(existsSync(h.request.sessionPath)).toBe(false)
    expect(existsSync(target)).toBe(true)
    expect(h.client.stop).toHaveBeenCalledOnce()
    expect(h.createBackend).not.toHaveBeenCalled()
  })

  it.each(['copy', 'fork'] as const)('native %s uses actual child header and retains original selection without SDK activation', async operation => {
    const h = await fixture(), hooks = nativeHooks(h)
    const selection = h.internals.sessionSelectionGeneration
    const lease = h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    const { points, leafId } = await lease.forkPoints()
    expect(points).toContainEqual({ entryId: h.selected, preview: h.text })
    expect(leafId).toBe(h.request.expectedLeafId)
    await lease.mutate(operation, { entryId: h.selected, expectedLeafId: leafId }, hooks)
    expect(h.client.getEntries).not.toHaveBeenCalled()
    expect(hooks.committed).toHaveBeenCalledTimes(1)
    const [actual, text, images] = hooks.realTarget.mock.calls[0]
    const child = SessionManager.open(actual.sessionPath!)
    expect(actual).toEqual({ cwd: h.cwd, sessionPath: child.getSessionFile(), sessionId: child.getHeader()!.id })
    expect(actual.sessionId).not.toBe(h.request.sessionId)
    expect(h.internals.activeSessionPath).toBe(h.request.sessionPath)
    expect(h.internals.sessionSelectionGeneration).toBe(selection)
    expect(hooks.completed).toHaveBeenCalledTimes(1)
    expect(h.createBackend).not.toHaveBeenCalled()
    if (operation === 'fork') {
      // Real SDK branching replaces the writer manager's index with the child
      // branch before realTarget runs; the selected message stays in the source.
      expect(child.getEntry(h.selected)).toBeUndefined()
      expect(SessionManager.open(h.request.sessionPath).getEntry(h.selected)).toMatchObject({
        type: 'message', message: { role: 'user', content: expect.arrayContaining(h.images) }
      })
      expect(text).toBe(h.text); expect(images).toEqual(h.images)
    } else { expect(text).toBe(''); expect(images).toEqual([]) }
  })

  it('native fork preserves publication but rejects adoption when source ledger capture retires its selection', async () => {
    const h = await fixture(), hooks = nativeHooks(h)
    const before = readFileSync(h.request.sessionPath)
    let current = true
    hooks.assertCurrent.mockImplementation(() => { if (!current) throw new Error('Native selection retired') })
    const captureSession = vi.fn(async () => { current = false })
    Object.assign(h.bridge, { usageLedger: { captureSession } })
    const lease = h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    await expect(lease.mutate('fork', { entryId: h.selected }, hooks)).rejects.toMatchObject({
      message: expect.stringContaining('分支已创建'), cause: { message: 'Native selection retired' }
    })
    expect(hooks.beforeMutation).toHaveBeenCalledTimes(1)
    expect(hooks.committed).toHaveBeenCalledTimes(1)
    const path = hooks.committed.mock.calls[0][0]!
    const [header] = readFileSync(path, 'utf8').trimEnd().split('\n').map(line => JSON.parse(line))
    expect(header).toMatchObject({ parentSession: h.request.sessionPath, cwd: h.cwd })
    expect(header.id).not.toBe(h.request.sessionId)
    expect(hooks.realTarget.mock.calls[0][0]).toEqual({ cwd: h.cwd, sessionPath: path, sessionId: header.id })
    expect(captureSession.mock.calls).toEqual([[h.request.sessionPath], [path]])
    expect(hooks.completed).not.toHaveBeenCalled()
    expect(readFileSync(h.request.sessionPath)).toEqual(before)
    expect(h.internals.activeSessionPath).toBe(h.request.sessionPath)
    expect(h.createBackend).not.toHaveBeenCalled()
  })

  it('native copy retains actual path/header fact when post-create usage capture fails', async () => {
    const h = await fixture(), hooks = nativeHooks(h)
    const captureSession = vi.fn(async (_path: string) => {})
    captureSession.mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error('Post-create capture failed'))
    Object.assign(h.bridge, { usageLedger: { captureSession } })
    const lease = h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    await expect(lease.mutate('copy', {}, hooks)).resolves.toBeUndefined()
    const path = hooks.committed.mock.calls[0][0]!
    expect(existsSync(path)).toBe(true)
    const [header] = readFileSync(path, 'utf8').trimEnd().split('\n').map(line => JSON.parse(line))
    expect(header).toMatchObject({ cwd: h.cwd, parentSession: h.request.sessionPath })
    expect(header.id).not.toBe(h.request.sessionId)
    expect(hooks.realTarget.mock.calls[0][0]).toEqual({ cwd: h.cwd, sessionPath: path, sessionId: header.id })
    expect(captureSession.mock.calls).toEqual([[h.request.sessionPath], [path]])
    expect(hooks.warning).toHaveBeenCalledExactlyOnceWith(expect.stringContaining(path))
    expect(hooks.completed).toHaveBeenCalledTimes(1)
    expect(h.internals.activeSessionPath).toBe(h.request.sessionPath)
  })

  it.each(['copy', 'fork'] as const)('native %s closes publication before awaiting its single post-create ledger request', async operation => {
    const h = await fixture(), hooks = nativeHooks(h)
    const captured = deferred<void>(undefined), committed = deferred<void>(undefined)
    const failure = new Error('Held post-create capture failed')
    hooks.committed.mockImplementation(() => { committed.resolve() })
    const captureSession = vi.fn(async () => {})
    captureSession.mockResolvedValueOnce(undefined).mockImplementationOnce(() => captured.promise)
    Object.assign(h.bridge, { usageLedger: { captureSession } })
    const lease = h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    let settled = false
    const outcome = observe(lease.mutate(operation, { entryId: h.selected }, hooks)).then(result => { settled = true; return result })
    await committed.promise
    // Committed is emitted only after sync and actual source/target closes.
    const path = hooks.committed.mock.calls[0][0]!
    expect(SessionManager.open(path).getHeader()!.id).not.toBe(h.request.sessionId)
    const facts = (h.bridge as unknown as { sessionPublicationFacts: Set<import('../../../src/main/agent/session-publication').SessionPublicationFact> }).sessionPublicationFacts
    const [fact] = [...facts]
    expect(fact).toMatchObject({ published: true, path })
    expect(fact.source).toBeUndefined(); expect(fact.target).toBeUndefined(); expect(fact.directory).toBeUndefined()
    expect(fact.usageCapture).toBeInstanceOf(Promise)
    expect(hooks.realTarget).toHaveBeenCalledTimes(1)
    expect(settled).toBe(false)
    expect(captureSession).toHaveBeenCalledTimes(2)
    captured.reject(failure)
    expect(await outcome).toMatchObject({ ok: true })
    await expect(fact.usageCapture).resolves.toEqual(expect.stringContaining('用量归档未完成'))
    expect(hooks.warning).toHaveBeenCalledExactlyOnceWith(expect.stringContaining(path))
    expect(facts.has(fact)).toBe(false)
    expect(settled).toBe(true)
    expect(captureSession).toHaveBeenCalledTimes(2)
    expect(hooks.completed).toHaveBeenCalledTimes(1)
    expect(h.internals.activeSessionPath).toBe(h.request.sessionPath)
    expect(h.createBackend).not.toHaveBeenCalled()
  })

  it('retired native copy retains committed header facts and waits the original ledger request even when publication rejects adoption', async () => {
    const h = await fixture(), hooks = nativeHooks(h)
    const captured = deferred<void>(undefined), committed = deferred<void>(undefined)
    let current = true, settled = false
    hooks.assertCurrent.mockImplementation(() => { if (!current) throw new Error('Native selection retired') })
    hooks.committed.mockImplementation(() => { committed.resolve() })
    const captureSession = vi.fn(async () => {})
    captureSession.mockResolvedValueOnce(undefined).mockImplementationOnce(() => { current = false; return captured.promise })
    Object.assign(h.bridge, { usageLedger: { captureSession } })
    const lease = h.bridge.captureNativeSessionIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    const outcome = observe(lease.mutate('copy', {}, hooks)).then(result => { settled = true; return result })
    await committed.promise
    await Promise.resolve()
    expect(hooks.realTarget).toHaveBeenCalledTimes(1)
    expect(settled).toBe(false)
    expect(captureSession).toHaveBeenCalledTimes(2)
    captured.resolve()
    expect(await outcome).toMatchObject({ ok: false, error: {
      message: expect.stringContaining('分支已创建'), cause: { message: 'Native selection retired' }
    } })
    expect(settled).toBe(true)
    const path = hooks.committed.mock.calls[0][0]!
    expect(hooks.realTarget.mock.calls[0][0].sessionId).toBe(SessionManager.open(path).getHeader()!.id)
    expect(captureSession).toHaveBeenCalledTimes(2)
    expect(hooks.warning).not.toHaveBeenCalled()
    expect(hooks.completed).not.toHaveBeenCalled()
    expect(h.internals.activeSessionPath).toBe(h.request.sessionPath)
    expect(h.createBackend).not.toHaveBeenCalled()
  })

  it.runIf(process.platform === 'linux')('native revert waits SDK stop plus actual exit and all stdio close before writer and retains private payload without restart', async () => {
    const h = await fixture(true), hooks = nativeHooks(h), stopped = holdStop(h)
    const before = readFileSync(h.request.sessionPath)
    const lease = h.bridge.captureNativeRewindIntent(hooks.source, OWNER_ID, hooks.assertCurrent)
    const leaf = h.request.expectedLeafId!
    const prepared = await lease.prepareRevert(h.selected, leaf, hooks.assertCurrent)
    const outcome = observe(lease.commitRevert(h.selected, leaf,
      { cwd: h.cwd, prepared, beforeAppend: hooks.beforeMutation }, hooks.assertCurrent))
    await h.stopStarted.promise
    stopped.resolve()
    h.child.exit(false)
    await new Promise<void>(resolve => setImmediate(resolve))
    expect(hooks.beforeMutation).not.toHaveBeenCalled()
    expect(readFileSync(h.request.sessionPath)).toEqual(before)
    h.child.close()
    const result = await outcome
    expect(result).toMatchObject({ ok: true, value: { sessionPath: h.request.sessionPath,
      sessionId: h.request.sessionId, entryId: h.selected, text: h.text, images: h.images } })
    if (!result.ok) throw result.error
    expect(h.client.getEntries).not.toHaveBeenCalled()
    expect(h.runDesktop.mock.calls.map(([request]) => request.name)).toEqual(['rewind-entry', 'rewind-mode'])
    const after = readFileSync(h.request.sessionPath)
    expect(after.subarray(0, before.length)).toEqual(before)
    expect(after.subarray(before.length).toString('utf8').trim().split('\n')).toHaveLength(1)
    expect(SessionManager.open(h.request.sessionPath).getLeafId()).toBe(result.value.leafId)
    expect(hooks.beforeMutation).toHaveBeenCalledTimes(1)
    expect(h.createBackend).not.toHaveBeenCalled()
  })

  it('pages, indexes, and restores task history only from the selected branch, with coherent mode and tool results', async () => {
    const h = await fixture()
    const stalePage = await h.bridge.getEntriesPage(undefined, 1, h.request.sessionPath)
    expect(stalePage).toMatchObject({ mode: 'build', taskSnapshot: [{ id: 2, title: 'Abandoned task' }] })
    expect((await h.bridge.getHistoryIndex(h.request.sessionPath))?.landmarks.map((item) => item.entryId))
      .toEqual([h.first, h.selected, h.later])
    const result = await h.bridge.revertMessage(h.request, OWNER_ID)
    await finishRestart(h)
    const ids = [...h.prefixIds, result.leafId]
    const lastPage = await h.bridge.getEntriesPage(undefined, 1, h.request.sessionPath)
    const callEnd = h.prefixIds.indexOf(h.call) + 1
    // Latest display omits the metadata/revert marker tail, without changing
    // the selected leaf, physical bounds, task fold or explicit pagination.
    expect(lastPage).toMatchObject({ start: callEnd - 1, end: ids.length, total: ids.length,
      leafId: result.leafId, mode: 'plan', entries: [{ id: h.call }],
      taskSnapshot: [{ id: 1, title: 'Kept task', status: 'completed' }] })
    expect((await h.bridge.getEntriesPage())?.entries.map((entry) => entry.id)).toEqual(ids.slice(0, callEnd))
    expect((await h.bridge.getEntriesPage(ids.length, 1, h.request.sessionPath))?.entries.map((entry) => entry.id))
      .toEqual([result.leafId])
    const callPage = await h.bridge.getEntriesPage(callEnd, 1, h.request.sessionPath)
    expect(callPage?.entries.map((entry) => entry.id)).toEqual([h.call])
    expect(callPage?.toolResults.map((entry) => entry.id)).toEqual([h.keptResult, h.keptTasks])
    expect(callPage?.toolResults.some((entry) => entry.id === h.oldResult)).toBe(false)
    expect(callPage?.mode).toBe('plan')
    expect(callPage?.taskSnapshot).toEqual(lastPage?.taskSnapshot)
    const index = await h.bridge.getHistoryIndex(h.request.sessionPath)
    expect(index).toMatchObject({ sessionPath: h.request.sessionPath, leafId: result.leafId, totalEntries: ids.length,
      landmarks: [{ entryId: h.first, entryIndex: h.prefixIds.indexOf(h.first), ordinal: 1,
        snippet: 'kept prompt', responseSnippet: 'kept reply' }] })
    expect(index?.landmarks).toHaveLength(1)
    expect(await h.bridge.getSessionTaskHistory(h.request.sessionPath)).toEqual([{
      key: h.first, entryId: h.first, ordinal: 1, prompt: 'kept prompt',
      timestamp: h.manager.getEntry(h.first)!.timestamp,
      tasks: [{ id: 1, title: 'Kept task', status: 'completed', activeForm: undefined, description: undefined }]
    }])
    const reopened = SessionManager.open(h.request.sessionPath)
    expect(reopened.getEntry(h.oldTasks)).toBeDefined()
    expect(reopened.getEntry(h.oldMode)).toBeDefined()
    const before = readFileSync(h.request.sessionPath)
    // Full RPC getEntries still includes abandoned entries; ancestry, not mere
    // membership in that response, must reject a second undo of the old prompt.
    await expect(h.bridge.revertMessage({ ...h.request, expectedLeafId: result.leafId }, OWNER_ID)).rejects.toThrow('分支已变化')
    expect(h.recreated[0].client.stop).not.toHaveBeenCalled()
    expect(readFileSync(h.request.sessionPath)).toEqual(before)
  })
})
