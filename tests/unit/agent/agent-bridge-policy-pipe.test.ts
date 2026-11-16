import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import * as atomicJson from '../../../src/main/atomic-json-file'
import type { RpcClient } from '@earendil-works/pi-coding-agent'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../src/main/agent/backend-pool'
import type { BackendRecord } from '../../../src/main/agent/types'
import { RunStore } from '../../../src/main/run-store'
import type { PolicyExecutionRequest } from '../../../src/shared/desktop-protocol/policy-runtime'

const roots: string[] = []
afterEach(async () => { vi.restoreAllMocks(); await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true }))) })

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'pion-policy-gateway-'))
  roots.push(root)
  const bridge = new AgentBridge(new RunStore(join(root, 'runs.json')), undefined, undefined, undefined, undefined, {
    userDataPath: () => root, sdkAgentDirPath: () => join(root, 'agent'),
    writeClipboardText: () => {}, openExternal: async () => {}
  })
  const client = {} as RpcClient
  const backend = { key: 'gateway', cwd: root, client, activeRunId: 'run', phase: 'running', busy: true } as BackendRecord
  const internal = bridge as unknown as {
    backendPool: BackendPool
    authorizeRuntimeExecution(backend: BackendRecord, client: RpcClient, request: PolicyExecutionRequest, assertPipe: () => void): Promise<() => void>
    clearToolPermissionRequest(id: string): unknown
    clearSubagentPermissions(backend: BackendRecord): void
    yoloSessions: Set<string>
    toolPermissionStore: {
      load(): Promise<void>
      readSource(): Promise<unknown>
    }
  }
  internal.backendPool.add(backend)
  await bridge.getToolPermissionPolicy(root)
  const input: PolicyExecutionRequest = {
    toolCallId: 'call', toolName: 'fetch', cwd: root, categories: ['network'],
    permission: { toolName: 'fetch', category: 'network', policyCategories: ['network'],
      summary: 'fetch', detail: 'fetch', risks: [], canRemember: true }
  }
  let alive = true
  return { bridge, backend, client, internal, input, root,
    disconnect: () => { alive = false },
    authorize: () => internal.authorizeRuntimeExecution(backend, client, input, () => { if (!alive) throw new Error('pipe retired') }) }
}

it('authorizes at execution, remembers only the current client and policy epoch, and rechecks at commit', async () => {
  const h = await fixture()
  const pending = h.authorize()
  await Promise.resolve()
  const request = h.bridge.getPendingToolPermissionRequests()[0]
  expect(request.toolName).toBe('fetch')
  await h.bridge.resolveToolPermission(request.id, 'allow-session')
  const assertCurrent = await pending
  expect(() => assertCurrent()).not.toThrow()
  const remembered = await h.authorize()
  expect(() => remembered()).not.toThrow()
  await h.bridge.setToolPermissionPolicy(h.root, { network: 'deny' })
  expect(() => assertCurrent()).toThrow()
  await expect(h.authorize()).rejects.toThrow()
})

it('rejects an approval after backend retirement and treats risks as single-use', async () => {
  const h = await fixture()
  h.input.permission!.risks = ['sensitive-path']
  const pending = h.authorize()
  const observed = pending.catch(error => error)
  await Promise.resolve()
  const request = h.bridge.getPendingToolPermissionRequests()[0]
  expect(request.canRemember).toBe(false)
  await expect(h.bridge.resolveToolPermission(request.id, 'allow-session')).rejects.toThrow()
  h.internal.backendPool.delete(h.backend.key)
  await expect(h.bridge.resolveToolPermission(request.id, 'allow-once')).rejects.toThrow()
  expect(await observed).toBeInstanceOf(Error)
})

it('remembers complete category combinations without combining separate approvals', async () => {
  const h = await fixture()
  await h.bridge.setToolPermissionPolicy(h.root, { read: 'ask', network: 'ask' })
  for (const category of ['read', 'network'] as const) {
    h.input.categories = [category]
    h.input.permission!.category = category
    h.input.permission!.policyCategories = [category]
    const approval = h.authorize()
    await Promise.resolve()
    const request = h.bridge.getPendingToolPermissionRequests()[0]
    await h.bridge.resolveToolPermission(request.id, 'allow-session')
    await approval
  }
  h.input.categories = ['read', 'network']
  h.input.permission!.policyCategories = ['network', 'read']
  const combined = h.authorize()
  await Promise.resolve()
  const request = h.bridge.getPendingToolPermissionRequests()[0]
  expect(request.policyCategories).toEqual(['network', 'read'])
  await h.bridge.resolveToolPermission(request.id, 'allow-session')
  await combined
  h.input.categories.reverse()
  const lease = await h.authorize()
  expect(() => lease()).not.toThrow()
})

it('YOLO skips ordinary prompts, retains deny and epoch checks, and rejects ComputerUse', async () => {
  const h = await fixture()
  h.internal.yoloSessions.add(h.backend.key)
  h.input.permission!.risks = ['sensitive-path']
  const lease = await h.authorize()
  expect(h.bridge.getPendingToolPermissionRequests()).toHaveLength(0)
  await h.bridge.setToolPermissionPolicy(h.root, { network: 'deny' })
  expect(() => lease()).toThrow()
  await expect(h.authorize()).rejects.toThrow()
  await h.bridge.setToolPermissionPolicy(h.root, { network: 'ask' })
  h.input.toolName = 'pion_computer_observe'
  h.input.permission!.toolName = h.input.toolName
  await expect(h.authorize()).rejects.toThrow()
})

it.each(['queued', 'staged'] as const)('rejects project approval when pipe retires while %s', async stage => {
  const h = await fixture()
  await h.bridge.setToolPermissionPolicy(h.root, { network: 'ask' })
  const before = await readFile(join(h.root, 'pion-tool-permissions.json'), 'utf8')
  const approval = h.authorize()
  const observed = approval.catch(error => error)
  await Promise.resolve()
  const request = h.bridge.getPendingToolPermissionRequests()[0]
  const store = h.internal.toolPermissionStore
  let reached!: () => void, resume!: () => void
  const entered = new Promise<void>(resolve => { reached = resolve })
  const gate = new Promise<void>(resolve => { resume = resolve })
  if (stage === 'queued') {
    // Hold the actual source read inside the shared policy queue.
    const original = store.readSource.bind(store)
    vi.spyOn(store, 'readSource').mockImplementation(async () => { reached(); await gate; return original() })
  } else {
    const original = atomicJson.writeAtomicJson
    vi.spyOn(atomicJson, 'writeAtomicJson').mockImplementation((path, content, beforePublish) =>
      original(path, content, () => { h.disconnect(); beforePublish?.() }))
  }
  const resolution = h.bridge.resolveToolPermission(request.id, 'allow-project')
  if (stage === 'queued') { await entered; h.disconnect(); resume() }
  await expect(resolution).rejects.toThrow()
  expect(await readFile(join(h.root, 'pion-tool-permissions.json'), 'utf8')).toBe(before)
  expect((await h.bridge.getToolPermissionPolicy(h.root)).rules.network).toBe('ask')
  h.internal.clearToolPermissionRequest(request.id)
  expect(await observed).toBeInstanceOf(Error)
  vi.restoreAllMocks()
})

it('retires a factory preflight before waiting for its original start', async () => {
  const h = await fixture()
  let release!: () => void, retired = false, spawned = false
  const gate = new Promise<void>(resolve => { release = resolve })
  const client = { process: null, stop: vi.fn(async () => { retired = true }) }
  const backend = { key: 'preflight', cwd: h.root, client, phase: 'starting' } as unknown as BackendRecord
  const pool = new BackendPool()
  Object.assign(h.bridge, {
    backendPool: pool,
    runtimeFactory: { didNotSpawn: (candidate: unknown) => candidate === client },
    revokeComputerUseAgent: vi.fn(), cancelModelProviderAuth: vi.fn(), markSubagentBackendGone: vi.fn(),
    interruptBackendRuns: vi.fn(async () => {}), pushRunningSessionPaths: vi.fn(), setStatus: vi.fn(),
    pushRunCheckpoint: vi.fn(), runStore: { flush: vi.fn(async () => {}) }
  })
  const start = pool.startWithLimit(backend.key, async () => {
    pool.add(backend)
    await gate
    if (retired) { pool.delete(backend.key); throw new Error('retired') }
    spawned = true
    return backend
  }, () => false, async () => {})
  void start.catch(() => {})
  await Promise.resolve(); await Promise.resolve()
  const stopped = h.bridge.stop()
  let done = false
  void stopped.then(() => { done = true }, () => { done = true })
  expect(client.stop).toHaveBeenCalledOnce()
  expect(retired).toBe(true)
  await Promise.resolve()
  expect(done).toBe(false)
  release()
  // stop observes the original start failure; retirement still prevents spawn.
  const failure = await stopped.catch(error => error)
  expect(failure).toBeInstanceOf(AggregateError)
  expect(failure.errors).toEqual(expect.arrayContaining([expect.objectContaining({ message: 'retired' })]))
  expect(spawned).toBe(false)
})

it('clears private subagent approvals without writing an SDK UI response', async () => {
  const h = await fixture()
  const write = vi.fn()
  Object.assign(h.client, { process: { stdin: { write } } })
  h.input.permission!.subagent = true
  const approval = h.authorize()
  const observed = approval.catch(error => error)
  await Promise.resolve()
  expect(h.bridge.getPendingToolPermissionRequests()).toHaveLength(1)
  h.internal.clearSubagentPermissions(h.backend)
  expect(write).not.toHaveBeenCalled()
  expect(await observed).toBeInstanceOf(Error)
})
