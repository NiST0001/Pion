import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../src/main/agent/backend-pool'
import type { BackendRecord } from '../../../src/main/agent/types'
import { QUESTION_WAIT_WIDGET_KEY } from '../../../src/shared/question-settings'
import { SUBAGENT_SESSION_WIDGET_KEY } from '../../../src/shared/subagent-sessions'

const roots: string[] = []

afterEach(async () => {
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })))
})

function deferred() {
  let resolve!: () => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<void>((accept, decline) => { resolve = accept; reject = decline })
  return { promise, resolve, reject }
}

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'pion-usage-bridge-'))
  roots.push(root)
  // Exercise the public SDK snapshot and writer in this private directory only.
  // Metadata before the user also covers a lazy, metadata-only fork child.
  const manager = SessionManager.create(root, root)
  const parent = manager.appendCustomEntry('ledger-fixture', { isolated: true })
  const user = manager.appendMessage({ role: 'user', timestamp: 1, content: 'fork here' })
  const path = manager.getSessionFile()!
  const transcript = await readFile(path, 'utf8')
  const sourceHeader = structuredClone(manager.getHeader()!)
  const branch = vi.spyOn(manager, 'createBranchedSession')
  const fields = {
    activeKey: 'selected',
    activeCwd: root,
    activeSessionPath: join(root, 'selected.jsonl'),
    sessionSelectionGeneration: 1,
    stopping: false,
    status: { phase: 'ready', cwd: root },
    backendPool: new BackendPool(),
    backendKeysBySessionPath: new Map(),
    sessionManagers: new Map(),
    sessionManagerSignatures: new Map(),
    unreadSessionPaths: new Set(),
    resolveListedSession: vi.fn(async (requested: string) => requested),
    stopBackend: vi.fn(async () => undefined),
    openSessionManager: vi.fn(() => manager),
    activateLogicalSession: vi.fn((_path: string, _cwd: string) => undefined),
    pushSessionInfo: vi.fn(async () => undefined),
    refreshSidebarSessions: vi.fn(async () => undefined)
  }
  // Bypass constructor services: no runtime/client, user configuration or credentials.
  const bridge = Object.assign(Object.create(AgentBridge.prototype), fields) as AgentBridge
  fields.activateLogicalSession.mockImplementation(selected => {
    (bridge as unknown as typeof fields).activeSessionPath = selected
  })
  const captureSession = vi.fn((_path: string): Promise<void> => Promise.resolve())
  const scheduleSession = vi.fn((_path: string) => undefined)
  bridge.configureUsageLedger({ captureSession, scheduleSession })
  return { bridge, fields: bridge as unknown as typeof fields, manager, branch, root, path,
    transcript, sourceHeader, parent, user, captureSession, scheduleSession }
}

async function expectPublishedChild(h: Awaited<ReturnType<typeof fixture>>) {
  const child = h.manager.getSessionFile()!
  const header = h.manager.getHeader()!
  expect(child).not.toBe(h.path)
  expect(header).toMatchObject({ cwd: h.root, parentSession: h.path })
  expect(header.id).not.toBe(h.sourceHeader.id)
  expect(child.endsWith(`_${header.id}.jsonl`)).toBe(true)
  const lines = (await readFile(child, 'utf8')).trimEnd().split('\n').map(line => JSON.parse(line))
  expect(lines).toEqual([header, ...h.manager.getEntries()])
  expect(h.manager.getEntry(h.parent)).toMatchObject({ type: 'custom', parentId: null })
  await expect(readFile(h.path, 'utf8')).resolves.toBe(h.transcript)
}

describe('AgentBridge usage ledger integration', () => {
  it.each([false, true])('waits for actual collection before unlink and keeps ordinary failure ancillary (%s)', async (rejectCapture) => {
    const h = await fixture()
    const archive = deferred()
    const failure = new Error('ledger persistence failed')
    h.captureSession.mockImplementation(() => archive.promise)
    let settled = false
    const observed = h.bridge.deleteSession(h.path).then(
      (value) => { settled = true; return { value } },
      (error: unknown) => { settled = true; return { error } }
    )
    try {
      await vi.waitFor(() => expect(h.captureSession).toHaveBeenCalledExactlyOnceWith(h.path))
      await expect(readFile(h.path, 'utf8')).resolves.toBe(h.transcript)
      expect(settled).toBe(false)
      if (rejectCapture) {
        archive.reject(failure)
        expect(await observed).toEqual({ value: { activeSessionChanged: false } })
        await expect(readFile(h.path, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
        expect(h.fields.refreshSidebarSessions).toHaveBeenCalledOnce()
        expect(h.fields.status).toMatchObject({ error: expect.stringContaining('用量采集失败') })
      } else {
        archive.resolve()
        expect(await observed).toEqual({ value: { activeSessionChanged: false } })
        await expect(readFile(h.path, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
      }
      expect(h.fields.activeSessionPath).toBe(join(h.root, 'selected.jsonl'))
    } finally {
      archive.resolve()
      await observed // Drain the real operation before removing its private temp directory.
    }
  })

  it('holds the exact path during collection and ignores unrelated pending starts', async () => {
    const h = await fixture()
    const archive = deferred()
    h.captureSession.mockReturnValue(archive.promise)
    const gate = deferred()
    const starting = h.fields.backendPool.start('other', async () => {
      await gate.promise
      return { key: 'other' } as BackendRecord
    }, join(h.root, 'other'))
    const deletion = h.bridge.deleteSession(h.path).catch((error: unknown) => error)
    await vi.waitFor(() => expect(h.captureSession).toHaveBeenCalledExactlyOnceWith(h.path))
    const guarded = h.bridge as unknown as {
      createBackend(key: string, cwd: string, path: string): Promise<BackendRecord>
      assertSessionLoadAllowed(path: string): void
    }
    await expect(guarded.createBackend(h.path, h.root, h.path)).rejects.toThrow('归档并删除')
    archive.resolve()
    expect(await deletion).toEqual({ activeSessionChanged: false })
    expect(h.fields.backendPool.pendingStarts()).toEqual([starting])
    gate.resolve()
    await starting
    await expect(readFile(h.path, 'utf8')).rejects.toMatchObject({ code: 'ENOENT' })
    expect(() => guarded.assertSessionLoadAllowed(h.path)).not.toThrow()
  })

  it('rechecks the deletion slot before SDK clone creation', async () => {
    const h = await fixture()
    const archive = deferred(), listed = deferred()
    h.captureSession.mockReturnValue(archive.promise)
    h.fields.resolveListedSession.mockImplementationOnce(async requested => { await listed.promise; return requested })
    const copying = h.bridge.copySession(h.path).catch((error: unknown) => error)
    const deleting = h.bridge.deleteSession(h.path).catch((error: unknown) => error)
    await vi.waitFor(() => expect(h.captureSession).toHaveBeenCalledExactlyOnceWith(h.path))
    listed.resolve()
    expect(await copying).toEqual(expect.objectContaining({ message: '正在归档并删除会话，请稍后重试' }))
    expect(h.manager.createBranchedSession).not.toHaveBeenCalled()
    archive.resolve()
    expect(await deleting).toEqual({ activeSessionChanged: false })
  })

  it('does not clear a newly selected session after a delayed delete capture', async () => {
    const h = await fixture()
    const archive = deferred()
    h.fields.activeSessionPath = h.path
    h.captureSession.mockReturnValue(archive.promise)
    const deletion = h.bridge.deleteSession(h.path)
    await vi.waitFor(() => expect(h.captureSession).toHaveBeenCalledExactlyOnceWith(h.path))
    const newlySelected = join(h.root, 'new-selection.jsonl')
    h.fields.activeSessionPath = newlySelected
    archive.resolve()
    await expect(deletion).resolves.toEqual({ activeSessionChanged: false })
    expect(h.fields.activeSessionPath).toBe(newlySelected)
  })

  it('retires a waiting clone on stop and shares the real stop receipt', async () => {
    const h = await fixture()
    const archive = deferred(), stopped = deferred()
    h.captureSession.mockReturnValue(archive.promise)
    const stopBackends = vi.fn(() => stopped.promise)
    Object.assign(h.bridge, { stopBackends })
    const copy = h.bridge.copySession(h.path).catch((error: unknown) => error)
    await vi.waitFor(() => expect(h.captureSession).toHaveBeenCalledExactlyOnceWith(h.path))
    // Retire adoption after positive publication closure, while the original
    // source capture still owns the operation. This keeps the error boundary exact.
    await vi.waitFor(() => {
      const { sessionPublicationFacts } = h.bridge as unknown as {
        sessionPublicationFacts: Set<import('../../../src/main/agent/session-publication').SessionPublicationFact>
      }
      const [fact] = [...sessionPublicationFacts]
      expect(fact.evidence?.durability).toBeDefined()
      expect(fact.source).toBeUndefined()
      expect(fact.target).toBeUndefined()
    })
    const generation = h.fields.sessionSelectionGeneration
    const stopping = h.bridge.stop()
    expect(h.bridge.stop()).toBe(stopping)
    expect(stopBackends).toHaveBeenCalledTimes(1)
    expect(h.fields.sessionSelectionGeneration).toBe(generation + 1)
    archive.resolve()
    expect(await copy).toEqual(expect.objectContaining({ message: expect.stringContaining('未自动切换') }))
    expect(h.manager.createBranchedSession).toHaveBeenCalledTimes(1)
    expect(h.fields.activateLogicalSession).not.toHaveBeenCalled()
    stopped.resolve()
    await stopping
  })

  it.each(['copy', 'fork', 'fork-selected'] as const)('keeps SDK %s success and reports source archival failure', async operation => {
    const h = await fixture()
    h.captureSession.mockImplementation(async () => {
      expect(h.branch).toHaveBeenCalledTimes(1)
      expect(h.manager.getSessionFile()).not.toBe(h.path)
      throw new Error('source not archived')
    })
    if (operation === 'fork-selected') h.fields.activeSessionPath = h.path
    const status = h.fields.status
    const pending = operation === 'copy' ? h.bridge.copySession(h.path)
      : operation === 'fork' ? h.bridge.forkSession(h.path, h.user) : h.bridge.forkAt(h.user)
    const result = await pending
    const child = h.manager.getSessionFile()!
    expect(result).toMatchObject({ cancelled: false, warning: expect.stringContaining(child),
      ...(operation === 'copy' ? {} : { text: 'fork here' }) })
    expect(h.captureSession).toHaveBeenCalledExactlyOnceWith(h.path)
    expect(h.fields.activeSessionPath).toBe(child)
    expect(h.fields.status).toBe(status)
    await expectPublishedChild(h)
    if (operation === 'copy') expect(h.manager.getEntry(h.user)).toMatchObject({ parentId: h.parent })
    else expect(h.manager.getEntry(h.user)).toBeUndefined()
    expect(h.fields.pushSessionInfo).toHaveBeenCalledTimes(1)
  })

  it.each([false, true])('captures source and child once, retaining the copy if child archival fails (%s)', async failChild => {
    const h = await fixture()
    h.captureSession.mockImplementation(async path => {
      expect(h.branch).toHaveBeenCalledTimes(1)
      if (failChild && path !== h.path) throw new Error('child not archived')
    })
    const status = h.fields.status
    const result = await h.bridge.copySession(h.path)
    const child = h.manager.getSessionFile()!
    expect(result).toEqual({ cancelled: false,
      ...(failChild ? { warning: expect.stringContaining(child) } : {}) })
    expect(h.captureSession.mock.calls).toEqual([[h.path], [child]])
    expect(h.fields.activeSessionPath).toBe(child)
    expect(h.fields.status).toBe(status)
    await expectPublishedChild(h)
    expect(h.manager.getEntry(h.user)).toMatchObject({ parentId: h.parent })
  })

  it('collects root background persistence notices, never nested or private packets', async () => {
    const h = await fixture()
    let emit: (event: unknown) => void = () => { throw new Error('listener not attached') }
    const backend = {
      key: 'background', cwd: h.root, sessionPath: h.path,
      phase: 'running', busy: false, compacting: false, pendingRunIds: [],
      client: { onEvent: (listener: (event: unknown) => void) => { emit = listener } },
      startPromise: Promise.resolve()
    } as unknown as BackendRecord
    h.fields.backendPool.add(backend)
    const trackBackendEvent = vi.fn()
    Object.assign(h.bridge, {
      desiredModes: new Map(),
      sessionCompletedListeners: new Set(),
      trackBackendEvent,
      completeCompanionRuns: vi.fn(),
      dispatchNextLocalFollowUp: vi.fn(),
      pushRunningSessionPaths: vi.fn(),
      syncBackendSession: vi.fn(async () => undefined)
    })
    ;(h.bridge as unknown as { attachBackendEvents(value: BackendRecord): void }).attachBackendEvents(backend)
    const persistence = [
      { type: 'message_end', message: { role: 'assistant', content: [], stopReason: 'stop' } },
      { type: 'agent_settled' },
      ...['usage', 'compaction', 'branch_summary'].map((type) => ({ type: 'entry_appended', entry: { type } }))
    ]
    // A different session is selected throughout; collection must not depend on UI forwarding.
    for (const event of persistence) emit(event)
    expect(h.scheduleSession.mock.calls).toEqual(persistence.map(() => [h.path]))
    h.scheduleSession.mockClear()
    for (const event of persistence) emit({ ...event, parentToolCallId: 'nested-tool' })
    // Reserved malformed packets are consumed before even message/usage-shaped payloads.
    emit({ ...persistence[0], widgetKey: QUESTION_WAIT_WIDGET_KEY })
    emit({ ...persistence[0], widgetKey: SUBAGENT_SESSION_WIDGET_KEY })
    emit({ type: 'entry_appended', entry: { type: 'message' } })
    expect(h.scheduleSession).not.toHaveBeenCalled()
    expect(trackBackendEvent).toHaveBeenCalledWith(backend,
      expect.objectContaining({ parentToolCallId: 'nested-tool' }), expect.any(String))
    expect(h.captureSession).not.toHaveBeenCalled()
  })
})
