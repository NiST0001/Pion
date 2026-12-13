import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import * as files from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { publishSessionChild, type SessionPublicationFact } from '../../../src/main/agent/session-publication'
import type { NativeP4SessionCoreHooks } from '../../../src/shared/desktop-protocol/native-p4-sessions'

// ESM namespace exports are read-only; only this module's open export is a
// facade. Every successful open still returns the actual FileHandle.
vi.mock('node:fs/promises', async importOriginal => {
  const actual = await importOriginal<typeof import('node:fs/promises')>()
  return { ...actual, open: vi.fn(actual.open) }
})
let realOpen: typeof files.open
const roots: string[] = []
beforeEach(async () => {
  const root = mkdtempSync(join(tmpdir(), 'pion-fork-agent-')); roots.push(root)
  vi.stubEnv('PI_CODING_AGENT_DIR', root)
  realOpen = (await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')).open
  vi.mocked(files.open).mockReset().mockImplementation(realOpen)
})
afterEach(() => {
  vi.unstubAllEnvs()
  vi.restoreAllMocks()
  vi.mocked(files.open).mockReset()
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true })
})
function source(settings = false, assistant = false) {
  const root = mkdtempSync(join(tmpdir(), 'pion-fork-publication-')); roots.push(root)
  const manager = SessionManager.create(root, root)
  if (settings) manager.appendThinkingLevelChange('low')
  const first = manager.appendMessage({ role: 'user', content: 'first', timestamp: 1234 })
  if (assistant) manager.appendMessage({ role: 'assistant', content: [{ type: 'text', text: 'done' }],
    api: 'openai-responses', provider: 'openai', model: 'fixture', stopReason: 'stop', timestamp: 2345,
    usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } } })
  const second = manager.appendMessage({ role: 'user', content: 'second', timestamp: 3456 })
  const path = manager.getSessionFile()!
  // The real SDK persists the first user, including settings that precede it.
  // Keep that SDK-written file intact; no runtime or private flush participates.
  expect(readFileSync(path, 'utf8')).toBe([manager.getHeader(), ...manager.getEntries()].map(e => JSON.stringify(e)).join('\n') + '\n')
  return { root, manager, path, first, second }
}
function bridge() {
  const host: AgentBridge = Object.create(AgentBridge.prototype)
  const facts = new Set<SessionPublicationFact>()
  const captureForkUsage = vi.fn(async (_source: string, _child: string) => {})
  const rememberTranscriptModel = vi.fn(async (_path: string) => {})
  // Keep private fixture state in external typed references; intersecting the
  // real class with duplicate private fields collapses the harness to never.
  const state = {
    sessionSelectionGeneration: 0, stopInFlight: false, sessionManagers: new Map<string, SessionManager>(),
    sessionManagerSignatures: new Map<string, string>(), sessionPublicationFacts: facts,
    assertHistoryAvailable: vi.fn(), assertSessionLoadAllowed: vi.fn(),
    captureForkUsage, rememberTranscriptModel
  }
  for (const [key, value] of Object.entries(state)) Reflect.set(host, key, value)
  return { host, facts, captureForkUsage, rememberTranscriptModel }
}
function metadataBranch(manager: SessionManager, first: string) {
  const parentId = manager.getEntry(first)!.parentId
  if (!parentId) throw new Error('Metadata parent fixture required')
  manager.createBranchedSession(parentId)
  return manager
}
function hooks(manager: SessionManager) {
  const events: string[] = []
  const intent: NativeP4SessionCoreHooks = {
    source: { cwd: manager.getCwd(), sessionPath: manager.getSessionFile()!, sessionId: manager.getSessionId(), selectionRevision: 1 },
    sourceLeafId: manager.getLeafId(), assertCurrent: vi.fn(), beforeMutation: () => { events.push('before') },
    committed: path => { expect(events[0]).toBe('before'); expect(existsSync(path!)).toBe(true); events.push('committed') },
    realTarget: target => {
      const lines = readFileSync(target.sessionPath!, 'utf8').trim().split('\n').map(line => JSON.parse(line))
      expect(dirname(target.sessionPath!)).toBe(dirname(manager.getSessionFile()!))
      expect(lines[0].id).toBe(target.sessionId)
      expect(basename(target.sessionPath!)).toMatch(new RegExp(`_${target.sessionId}\\.jsonl$`))
      events.push('target')
    }, completed: () => { events.push('completed') }
  }
  return { intent, events }
}

describe.skipIf(process.platform === 'win32')('real SDK branch snapshot publication (directory fsync hosts)', () => {
  it('documents the metadata-only branch lazy-flush/open-missing identity bug without a runtime', () => {
    const { manager, first } = source(true)
    const parentId = manager.getEntry(first)!.parentId!
    const path = manager.createBranchedSession(parentId)!
    const actualId = manager.getSessionId()
    expect(manager.getEntries().map(entry => entry.type)).toEqual(['thinking_level_change'])
    expect(manager.getLeafId()).toBe(parentId)
    expect(existsSync(path)).toBe(false)
    expect(SessionManager.open(path).getSessionId()).not.toBe(actualId)
  })

  it.each([false, true])('publishes a first-user fork with settings=%s and no assistant', async settings => {
    const { manager, path, first } = source(settings)
    const before = readFileSync(path, 'utf8')
    const { intent, events } = hooks(manager)
    let publishedPath = ''
    const published = vi.fn()
    intent.published = published
    const committed = intent.committed
    intent.committed = path => { publishedPath = path!; committed(path) }
    const parent = manager.getEntry(first)!.parentId
    const expected = parent ? manager.getBranch(parent) : []
    await expect(bridge().host.forkSession(path, first, intent)).resolves.toEqual({ text: 'first', cancelled: false })
    const actual = SessionManager.open(publishedPath)
    expect(actual.getEntries()).toEqual(settings ? expected : [])
    expect(actual.getLeafId()).toBe(settings ? expected.at(-1)!.id : null)
    expect(actual.getHeader()!.parentSession).toBe(path)
    expect(published).toHaveBeenCalledWith(expect.objectContaining({ origin: 'host-link', path: publishedPath,
      header: expect.objectContaining({ id: actual.getSessionId(), parentSession: path }) }))
    expect(actual.buildSessionContext().model).toBeNull()
    expect(events).toEqual(['before', 'committed', 'target', 'completed'])
    expect(readFileSync(path, 'utf8')).toBe(before)
  })

  it('preserves user-only entries, their real IDs and clocks', async () => {
    const { manager, path, second, first } = source()
    let childPath = ''
    const { intent } = hooks(manager)
    const committed = intent.committed
    intent.committed = path => { childPath = path!; committed(path) }
    await bridge().host.forkSession(path, second, intent)
    const actual = SessionManager.open(childPath)
    expect(actual.getEntries().map(e => e.id)).toEqual([first])
    expect(actual.getEntry(first)).toEqual(manager.getEntry(first))
    expect(actual.getHeader()!.parentSession).toBe(path)
  })

  it.each([false, true])('verifies SDK already-flushed conversation branches with assistant=%s without replacing their inode', async assistant => {
    const { manager, path, root, first } = source(false, assistant)
    const firstEntry = manager.getEntry(first)
    const originalOpen = realOpen
    const synced: string[] = []
    vi.mocked(files.open).mockImplementation(async (...args: Parameters<typeof files.open>) => {
      const handle = await originalOpen(...args)
      if (String(args[0]) !== path) {
        const sync = handle.sync.bind(handle)
        vi.spyOn(handle, 'sync').mockImplementation(async () => { await sync(); synced.push(String(args[0])) })
      }
      return handle
    })
    let inode: number | undefined
    const result = await publishSessionChild(manager, () => {
      manager.createBranchedSession(assistant ? manager.getLeafId()! : first)
      expect(existsSync(manager.getSessionFile()!)).toBe(true)
      inode = statSync(manager.getSessionFile()!).ino
      return manager
    }, { assertCurrent() {}, beforeMutation() {}, retain() {}, committed() {} })
    const info = await files.stat(result.path)
    expect(synced).toEqual([result.path, root])
    expect(info.ino).toBe(inode)
    expect(result.manager.getEntry(first)).toEqual(firstEntry)
    expect(SessionManager.open(result.path).getEntries()).toEqual(result.manager.getEntries())
    expect(SessionManager.open(result.path).buildSessionContext().model).toEqual(assistant ? { provider: 'openai', modelId: 'fixture' } : null)
    const before = readFileSync(result.path, 'utf8')
    expect(SessionManager.open(result.path).getSessionId()).toBe(result.header.id)
    expect((await files.stat(result.path)).ino).toBe(inode)
    expect(readFileSync(result.path, 'utf8')).toBe(before)
  })

  it.each(['owner', 'directory-sync', 'target-close'] as const)('retains SDK-existing publication separately from durability after %s failure', async failureAt => {
    const { manager, path, root } = source(false, true)
    const originalOpen = realOpen
    const failure = new Error(failureAt)
    let retired = false
    let fact: SessionPublicationFact | undefined
    let realClose: (() => Promise<void>) | undefined
    let heldTarget: Awaited<ReturnType<typeof files.open>> | undefined
    let failedClose: Promise<void> | undefined
    const published = vi.fn(() => { if (failureAt === 'owner') retired = true })
    const committed = vi.fn()
    const fileSync = vi.fn()
    const directorySync = vi.fn()
    vi.mocked(files.open).mockImplementation(async (...args: Parameters<typeof files.open>) => {
      const handle = await originalOpen(...args)
      if (String(args[0]) === root) {
        const sync = handle.sync.bind(handle)
        vi.spyOn(handle, 'sync').mockImplementation(async () => {
          directorySync()
          if (failureAt === 'directory-sync') throw failure
          await sync()
        })
      } else if (String(args[0]) !== path) {
        const sync = handle.sync.bind(handle)
        vi.spyOn(handle, 'sync').mockImplementation(async () => { fileSync(); await sync() })
        if (failureAt === 'target-close') {
          heldTarget = handle
          realClose = handle.close.bind(handle)
          vi.spyOn(handle, 'close').mockImplementation(() => {
            failedClose = Promise.reject(failure)
            return failedClose
          })
        }
      }
      return handle
    })
    try {
      const result = publishSessionChild(manager, () => {
        manager.createBranchedSession(manager.getLeafId()!)
        return manager
      }, { assertCurrent() { if (retired) throw failure }, beforeMutation() {},
        retain(value) { fact = value }, published, committed })
      if (failureAt === 'owner') await expect(result).rejects.toMatchObject({
        message: expect.stringContaining('分支已创建'), cause: failure
      })
      else {
        await expect(result).resolves.toMatchObject({ manager })
        expect(fact!.warning).toContain(failureAt)
      }
      expect(published).toHaveBeenCalledOnce()
      expect(fact!.published).toBe(true)
      expect(fact!.durable).toBe(failureAt === 'owner' ? true : undefined)
      expect(fact!.evidence).toMatchObject({ path: manager.getSessionFile(), origin: 'sdk-existing',
        header: { id: manager.getSessionId(), parentSession: path }, source: { path } })
      expect(fact!.evidence!.bytesDigest).toMatch(/^[a-f0-9]{64}$/)
      expect(SessionManager.open(fact!.path!).getSessionId()).toBe(manager.getSessionId())
      expect(fileSync).toHaveBeenCalledOnce(); expect(directorySync).toHaveBeenCalledOnce()
      if (failureAt === 'owner') {
        expect(committed).toHaveBeenCalledExactlyOnceWith(fact!.path)
        expect(fact!.durability).toBe('file-and-directory-synced')
        for (const key of ['source', 'target', 'stage', 'directory', 'temporary'] as const) expect(fact![key]).toBeUndefined()
        await expect(fact!.sourceClose).resolves.toBeUndefined()
        await expect(fact!.targetClose).resolves.toBeUndefined()
        await expect(fact!.directoryClose).resolves.toBeUndefined()
      } else {
        expect(committed).toHaveBeenCalledExactlyOnceWith(fact!.path)
        expect(fact!.durability).toBeUndefined()
      }
      if (failureAt === 'target-close') {
        expect(fact!.target).toBe(heldTarget)
        expect(fact!.target).toBeDefined()
        expect(fact!.targetClose).toBe(failedClose)
        await expect(fact!.targetClose).rejects.toBe(failure)
        expect(fact!.target!.close).toHaveBeenCalledOnce()
        expect(heldTarget!.fd).toBeGreaterThanOrEqual(0)
      }
    } finally { await realClose?.() }
  })

  it('records host-link evidence before the post-link owner fence and keeps the child isolated', async () => {
    const { manager, first, path } = source(true)
    let retired = false
    let fact: SessionPublicationFact | undefined
    const committed = vi.fn()
    await expect(publishSessionChild(manager, () => metadataBranch(manager, first), {
      assertCurrent() { if (retired) throw new Error('retired') }, beforeMutation() {},
      retain(value) { fact = value }, published() { retired = true }, committed
    })).rejects.toMatchObject({ message: expect.stringContaining('分支已创建'),
      cause: expect.objectContaining({ message: 'retired' }) })
    expect(fact!.evidence).toMatchObject({ origin: 'host-link', path: manager.getSessionFile(), source: { path } })
    expect(fact!.published).toBe(true)
    expect(fact!.durable).toBe(true)
    expect(fact!.durability).toBe('file-and-directory-synced')
    expect(SessionManager.open(fact!.path!).getSessionId()).toBe(manager.getSessionId())
    expect(committed).toHaveBeenCalledExactlyOnceWith(fact!.path)
    for (const key of ['source', 'target', 'stage', 'directory', 'temporary'] as const) expect(fact![key]).toBeUndefined()
    for (const close of [fact!.sourceClose, fact!.targetClose, fact!.stageClose, fact!.directoryClose]) {
      await expect(close).resolves.toBeUndefined()
    }
  })

  it('captures usage and private publication evidence before a later native owner rejection', async () => {
    const { manager, path } = source(false, true)
    const { host, facts, captureForkUsage } = bridge()
    const { intent, events } = hooks(manager)
    let evidence: Parameters<NonNullable<NativeP4SessionCoreHooks['published']>>[0] | undefined
    intent.published = actual => {
      evidence = actual
      vi.mocked(intent.assertCurrent).mockImplementation(() => { throw new Error('retired') })
    }
    await expect(host.copySession(path, intent)).rejects.toThrow('分支已创建')
    expect(evidence!.origin).toBe('sdk-existing')
    expect(captureForkUsage).toHaveBeenCalledWith(path, evidence!.path)
    expect(events).toEqual(['before', 'committed', 'target'])
    expect(captureForkUsage).toHaveBeenCalledOnce()
    expect(facts.size).toBe(1)
    const [fact] = [...facts]
    expect(fact).toMatchObject({ published: true, durable: true, path: evidence!.path,
      evidence: { durability: 'file-and-directory-synced', header: evidence!.header } })
    for (const key of ['source', 'target', 'stage', 'directory', 'temporary'] as const) expect(fact[key]).toBeUndefined()
    // The existing owner lost adoption; the source and child remain independently readable.
    expect(SessionManager.open(path).getSessionId()).toBe(intent.source.sessionId)
    expect(SessionManager.open(evidence!.path).getSessionId()).toBe(evidence!.header.id)
    expect(Reflect.get(host, 'sessionManagers').has(evidence!.path)).toBe(false)
  })

  it('keeps a collision intact and retains the original child fact', async () => {
    const { manager, first, path } = source(true)
    let fact: SessionPublicationFact | undefined
    let collisionInode: number | undefined
    await expect(publishSessionChild(manager, () => {
      metadataBranch(manager, first)
      expect(existsSync(manager.getSessionFile()!)).toBe(false)
      writeFileSync(manager.getSessionFile()!, 'collision\n', { flag: 'wx' })
      collisionInode = statSync(manager.getSessionFile()!).ino
      return manager
    }, { assertCurrent() {}, beforeMutation() {}, retain(value) { fact = value } })).rejects.toThrow('分支已创建')
    expect(fact!.child).toBe(manager)
    expect(readFileSync(fact!.path!, 'utf8')).toBe('collision\n')
    expect(statSync(fact!.path!).ino).toBe(collisionInode)
    expect(existsSync(path)).toBe(true)
    expect(fact!.published).toBeUndefined()
  })

  it.each([
    { change: 'owner', existing: false }, { change: 'parent', existing: false },
    { change: 'owner', existing: true }, { change: 'parent', existing: true }
  ])('retains the actual child when $change changes with SDK-existing=$existing', async ({ change, existing }) => {
    const { manager, first, path } = source(true)
    let fact: SessionPublicationFact | undefined
    let retired = false
    let inode: number | undefined
    const published = vi.fn(), committed = vi.fn()
    const operation = publishSessionChild(manager, () => {
      if (existing) {
        manager.createBranchedSession(first)
        inode = statSync(manager.getSessionFile()!).ino
      } else metadataBranch(manager, first)
      if (change === 'owner') retired = true
      else writeFileSync(path, readFileSync(path, 'utf8') + '\n')
      return manager
    }, { assertCurrent() { if (retired) throw new Error('retired') }, beforeMutation() {},
      retain(value) { fact = value }, published, committed })
    if (change === 'owner') await expect(operation).rejects.toThrow('分支已创建')
    else {
      await expect(operation).resolves.toMatchObject({ manager })
      expect(readFileSync(path, 'utf8').endsWith('\n\n')).toBe(true)
    }
    expect(fact!.child).toBe(manager)
    expect(fact!.path).toBe(manager.getSessionFile())
    const physicallyCommitted = existing || change === 'parent'
    expect(existsSync(fact!.path!)).toBe(physicallyCommitted)
    expect(existsSync(path)).toBe(true)
    expect(fact!.durable).toBe(physicallyCommitted ? true : undefined)
    if (physicallyCommitted) {
      expect(committed).toHaveBeenCalledExactlyOnceWith(fact!.path)
      expect(fact!.durability).toBe('file-and-directory-synced')
    } else {
      expect(committed).not.toHaveBeenCalled()
      expect(fact!.durability).toBeUndefined()
    }
    for (const key of ['source', 'target', 'stage', 'directory'] as const) expect(fact![key]).toBeUndefined()
    if (physicallyCommitted) {
      expect(published).toHaveBeenCalledOnce()
      expect(fact!.published).toBe(true)
      expect(fact!.evidence).toMatchObject({ origin: existing ? 'sdk-existing' : 'host-link', path: fact!.path,
        header: { id: manager.getSessionId(), parentSession: path } })
      if (existing) expect(statSync(fact!.path!).ino).toBe(inode)
      expect(SessionManager.open(fact!.path!).getEntries()).toEqual(manager.getEntries())
    } else {
      expect(published).not.toHaveBeenCalled()
      expect(fact!.published).toBeUndefined()
      expect(fact!.evidence).toBeUndefined()
      expect(fact!.stage).toBeUndefined()
      expect(fact!.temporary).toBeUndefined()
    }
  })

  it('rejects a bad source read before invoking SDK creation', async () => {
    const { manager } = source()
    vi.mocked(files.open).mockRejectedValue(Object.assign(new Error('denied'), { code: 'EACCES' }))
    const create = vi.fn(() => manager)
    await expect(publishSessionChild(manager, create, { assertCurrent() {}, beforeMutation() {}, retain() {} })).rejects.toThrow('denied')
    expect(create).not.toHaveBeenCalled()
  })

  it('holds the exact stage FD and close Promise after unknown close; no publication', async () => {
    const { manager, first } = source(true)
    const originalOpen = realOpen
    const failure = new Error('unknown close')
    let realClose: (() => Promise<void>) | undefined
    let heldStage: Awaited<ReturnType<typeof files.open>> | undefined
    let failedClose: Promise<void> | undefined
    vi.mocked(files.open).mockImplementation(async (...args: Parameters<typeof files.open>) => {
      const handle = await originalOpen(...args)
      if (String(args[0]).endsWith('.tmp')) {
        heldStage = handle
        realClose = handle.close.bind(handle)
        vi.spyOn(handle, 'close').mockImplementation(() => {
          failedClose = Promise.reject(failure)
          return failedClose
        })
      }
      return handle
    })
    let fact: SessionPublicationFact | undefined
    try {
      await expect(publishSessionChild(manager, () => metadataBranch(manager, first),
        { assertCurrent() {}, beforeMutation() {}, retain(value) { fact = value } })).rejects.toThrow('分支已创建')
      expect(fact!.stage).toBe(heldStage)
      expect(fact!.stage).toBeDefined()
      expect(fact!.stageClose).toBe(failedClose)
      await expect(fact!.stageClose).rejects.toBe(failure)
      expect(heldStage!.close).toHaveBeenCalledOnce()
      expect(heldStage!.fd).toBeGreaterThanOrEqual(0)
      expect(existsSync(fact!.temporary!)).toBe(true)
      expect(existsSync(fact!.path!)).toBe(false)
      expect(fact!.published).toBeUndefined()
    } finally {
      // Fixture cleanup only; the retained business close remains rejected.
      await realClose?.()
    }
  })
})
