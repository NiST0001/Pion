import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import { afterEach, expect, it } from 'vitest'
import { AgentBridge } from '../../src/main/agent/agent-bridge'

const roots: string[] = []
afterEach(async () => { await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true }))) })

it.each(['openSessionManager', 'openCurrentSessionManager'] as const)
('preserves the real opened file bucket for copies, forks and empty children via %s', async method => {
  const root = await mkdtemp(join(tmpdir(), 'pion-session-storage-'))
  roots.push(root)
  const cwd = join(root, 'project'), bucket = join(root, 'custom-sessions')
  const original = SessionManager.create(cwd, bucket)
  const first = original.appendMessage({ role: 'user', content: 'first', timestamp: 1 })
  const second = original.appendMessage({ role: 'user', content: 'second', timestamp: 2 })
  const path = original.getSessionFile()!
  const saved = await readFile(path, 'utf8')
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    sessionManagers: new Map(), sessionManagerSignatures: new Map(),
    sessionListCache: { invalidate: () => {} }
  }) as {
    openSessionManager(path: string): SessionManager
    openCurrentSessionManager(path: string): Promise<SessionManager>
    createForkedSession(manager: SessionManager, entryId: string): { path: string; text: string }
  }
  const manager = await bridge[method](path)
  expect(manager.getCwd()).toBe(cwd)
  expect(manager.getSessionFile()).toBe(path)
  expect(manager.getSessionDir()).toBe(bucket)
  expect(await bridge[method](path)).toBe(manager)
  // A non-empty fork/copy and a first-message fork both stay beside the source.
  expect(dirname(manager.createBranchedSession(second)!)).toBe(bucket)
  expect(dirname(bridge.createForkedSession(manager, second).path)).toBe(bucket)
  expect(dirname(bridge.createForkedSession(manager, first).path)).toBe(bucket)
  expect(await readFile(path, 'utf8')).toBe(saved)
  // The same manager storage setting feeds SDK replacement /new operations.
  manager.newSession()
  expect(dirname(manager.getSessionFile()!)).toBe(bucket)
  expect(manager.getCwd()).toBe(cwd)
  expect(await readFile(path, 'utf8')).toBe(saved)
})
