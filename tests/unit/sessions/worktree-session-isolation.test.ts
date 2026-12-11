import { afterEach, expect, it, vi } from 'vitest'
import { join, resolve } from 'node:path'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { SessionDiscovery, sessionDiscoveryDirectory } from '../../../src/main/agent/session-discovery'
import type { SessionMeta } from '../../../src/shared/types'

const info = (cwd: string, id: string): SessionMeta => ({
  projectCwd: resolve(cwd), id, path: resolve(`/tmp/${id}.jsonl`), timestamp: new Date(0).toISOString(), mtime: 1,
  messageCount: 1, preview: id
})
const roots: string[] = []
afterEach(async () => {
  vi.restoreAllMocks()
  await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true })))
})

async function storage() {
  const root = await mkdtemp(join(tmpdir(), 'pion-bridge-discovery-'))
  roots.push(root)
  return root
}

async function persisted(agentDir: string, cwd: string, id: string) {
  const directory = sessionDiscoveryDirectory(cwd, agentDir)
  const path = join(directory, `unrelated-filename-${id}.jsonl`)
  await mkdir(directory, { recursive: true })
  await writeFile(path, [
    { type: 'session', version: 3, cwd, id, timestamp: '2026-01-01T00:00:00.000Z' },
    { type: 'message', id: 'entry-1', parentId: null, timestamp: '2026-01-01T00:00:01.000Z',
      message: { role: 'user', content: id, timestamp: Date.parse('2026-01-01T00:00:01.000Z') } }
  ].map(entry => JSON.stringify(entry)).join('\n') + '\n')
  return path
}

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((accept) => { resolve = accept })
  return { promise, resolve }
}

it('filters a real colliding SDK bucket by persisted header cwd without SDK factories or filename identity', async () => {
  const agentDir = await storage()
  const root = join(agentDir, 'repository-feature')
  const other = join(agentDir, 'repository', 'feature')
  expect(sessionDiscoveryDirectory(root, agentDir)).toBe(sessionDiscoveryDirectory(other, agentDir))
  const own = await persisted(agentDir, root, 'own')
  const foreign = await persisted(agentDir, other, 'foreign')
  const list = vi.spyOn(SessionManager, 'list')
  const open = vi.spyOn(SessionManager, 'open')
  const bridge = Object.assign(Object.create(AgentBridge.prototype), { sessionDiscovery: new SessionDiscovery(() => agentDir) })
  expect((await bridge.listSessions(root)).map((session: SessionMeta) => [session.id, session.projectCwd, session.path])).toEqual([['own', root, own]])
  expect((await bridge.listSessions(other)).map((session: SessionMeta) => [session.id, session.projectCwd, session.path])).toEqual([['foreign', other, foreign]])
  expect(list).not.toHaveBeenCalled()
  expect(open).not.toHaveBeenCalled()
})

it('keeps primary and linked worktree queries separate without moving their session files', async () => {
  const agentDir = await storage()
  const root = join(agentDir, 'project')
  const worktree = join(agentDir, 'elsewhere', 'feature')
  const mainPath = await persisted(agentDir, root, 'root')
  const branchPath = await persisted(agentDir, worktree, 'feature')
  const bridge = Object.assign(Object.create(AgentBridge.prototype), { sessionDiscovery: new SessionDiscovery(() => agentDir) })
  const main = await bridge.listSessions(root)
  const branch = await bridge.listSessions(worktree)
  expect(main[0]).toMatchObject({ projectCwd: root, id: 'root', path: mainPath })
  expect(branch[0]).toMatchObject({ projectCwd: worktree, id: 'feature', path: branchPath })
  expect(main[0].path).not.toBe(branch[0].path)
})

it('shares repeated discovery without caching caller mutations', async () => {
  const pending = deferred<SessionMeta[]>()
  const list = vi.spyOn(SessionDiscovery.prototype, 'list').mockReturnValue(pending.promise)
  const bridge = Object.create(AgentBridge.prototype) as AgentBridge
  const first = bridge.listSessions('/tmp/project')
  const second = bridge.listSessions('/tmp/project')
  expect(list).toHaveBeenCalledTimes(1)
  pending.resolve([info('/tmp/project', 'own')])
  const [a, b] = await Promise.all([first, second])
  expect(a[0]).not.toHaveProperty('allMessagesText')
  a[0].name = 'caller mutation'
  expect(b[0].name).toBeUndefined()
  expect((await bridge.listSessions('/tmp/project'))[0].name).toBeUndefined()
})

it('retries first-session publication after persistence invalidates an earlier empty scan', async () => {
  const cwd = resolve('/tmp/background')
  const session = info(cwd, 'first')
  const list = vi.spyOn(SessionDiscovery.prototype, 'list').mockResolvedValueOnce([]).mockResolvedValueOnce([session])
  const send = vi.fn()
  const backend = {
    key: 'background', cwd, sessionPath: session.path,
    client: { getState: vi.fn(async () => ({ sessionFile: session.path, sessionId: session.id })) }
  }
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    historyRevision: 0, backendPool: new Map([[backend.key, backend]]),
    status: { cwd: '/tmp/selected' }, activeKey: 'selected',
    win: { webContents: { send } }, sessionManagers: new Map([[session.path, { cached: true }]]),
    sessionManagerSignatures: new Map([[session.path, 'known-file-signature']]),
    backendKeysBySessionPath: new Map(), updateRunSession: vi.fn(),
    pushRunningSessionPaths: vi.fn(), restoreQueuedRuns: vi.fn()
  })
  await bridge.syncBackendSession(backend)
  expect(bridge.sessionManagers.get(session.path)).toEqual({ cached: true })
  expect(bridge.sessionManagerSignatures.get(session.path)).toBe('known-file-signature')
  expect(send).not.toHaveBeenCalled()
  expect(backend).not.toHaveProperty('sidebarPublishedSessionPath')
  // The event regression in agent-bridge-send-queue covers this completion invalidation.
  bridge.sessionListCache.invalidate(cwd)
  await bridge.syncBackendSession(backend)
  expect(list).toHaveBeenCalledTimes(2)
  expect(backend).toHaveProperty('sidebarPublishedSessionPath', session.path)
  expect(send.mock.calls[0][1][0]).toMatchObject({ projectCwd: cwd, id: 'first' })
  expect(bridge.status.cwd).toBe('/tmp/selected')
})

it('reuses a parsed cold-session manager until the persisted file signature changes', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-cold-snapshot-'))
  try {
    const path = join(root, 'session.jsonl')
    await writeFile(path, 'first')
    const manager = (count: number) => ({
      buildSessionContext: () => ({ messages: Array.from({ length: count }, () => ({ role: 'user' })), thinkingLevel: 'off' }),
      getSessionFile: () => path, getSessionId: () => 'persisted', getSessionName: () => undefined
    })
    const open = vi.spyOn(SessionManager, 'open')
      .mockReturnValueOnce(manager(1) as unknown as SessionManager)
      .mockReturnValueOnce(manager(2) as unknown as SessionManager)
    const bridge = Object.assign(Object.create(AgentBridge.prototype), {
      activeKey: null, activeSessionPath: path, historyRevision: 0, sessionSelectionGeneration: 0,
      backendPool: new Map(), yoloSessions: new Set(), sessionManagers: new Map(), sessionManagerSignatures: new Map(),
      sessionSourceStats: new Map()
    })
    expect(await bridge.getSessionInfo()).toMatchObject({ messageCount: 1 })
    expect(await bridge.getSessionInfo()).toMatchObject({ messageCount: 1 })
    expect(open).toHaveBeenCalledTimes(1)
    await writeFile(path, 'changed file length')
    expect(await bridge.getSessionInfo()).toMatchObject({ messageCount: 2 })
    expect(open).toHaveBeenCalledTimes(2)
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

it('never publishes a delayed sidebar result over a newly selected project', async () => {
  const pending = deferred<SessionMeta[]>()
  vi.spyOn(SessionDiscovery.prototype, 'list').mockReturnValue(pending.promise)
  const send = vi.fn()
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    status: { cwd: '/tmp/old' }, win: { webContents: { send } }
  })
  const refreshing = bridge.refreshSidebarSessions(false)
  bridge.status.cwd = '/tmp/new'
  pending.resolve([info('/tmp/old', 'old')])
  await refreshing
  expect(send).not.toHaveBeenCalled()
})

it('retains displayed rows on discovery rejection instead of publishing a false empty list', async () => {
  vi.spyOn(SessionDiscovery.prototype, 'list').mockRejectedValue(new Error('discovery failed'))
  vi.spyOn(console, 'warn').mockImplementation(() => undefined)
  const send = vi.fn()
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    status: { cwd: '/tmp/project' }, win: { webContents: { send } }
  })
  await bridge.refreshSidebarSessions(false)
  expect(send).not.toHaveBeenCalled()
  await expect(bridge.listSessions('/tmp/project')).rejects.toThrow('discovery failed')
})

it('returns actual metadata totals in each exact-cwd list without a second token push or backend startup', async () => {
  const agentDir = await storage()
  const cwd = join(agentDir, 'project-feature')
  const foreign = join(agentDir, 'project', 'feature')
  const path = await persisted(agentDir, cwd, 'own')
  await persisted(agentDir, foreign, 'foreign')
  const send = vi.fn()
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    win: { webContents: { send } }, status: { cwd }, ensureActiveBackend: vi.fn(),
    sessionDiscovery: new SessionDiscovery(() => agentDir)
  })
  expect((await bridge.listSessions(cwd))[0]).toMatchObject({ id: 'own', path, totalTokens: 0 })
  expect((await bridge.listSessions(foreign))[0]).toMatchObject({ id: 'foreign', projectCwd: foreign, totalTokens: 0 })
  await writeFile(path, [
    { type: 'session', version: 3, cwd, id: 'own', timestamp: '2026-01-01T00:00:00.000Z' },
    { type: 'message', id: 'answer', message: { role: 'assistant', usage: { totalTokens: 23 } } }
  ].map(entry => JSON.stringify(entry)).join('\n') + '\n')
  bridge.sessionListCache.invalidate(cwd)
  const known = await bridge.listSessions(cwd + '/.')
  expect(known[0]).toMatchObject({ id: 'own', projectCwd: cwd, totalTokens: 23 })
  expect(await bridge.listSessions(cwd)).toEqual(known)
  expect(send).not.toHaveBeenCalled()
  expect(bridge.ensureActiveBackend).not.toHaveBeenCalled()
  expect(bridge.status.cwd).toBe(cwd)
})
