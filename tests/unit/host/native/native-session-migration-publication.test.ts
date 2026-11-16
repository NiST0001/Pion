import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import * as files from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { SessionManager } from '@earendil-works/pi-coding-agent'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { AppSettings } from '../../../../src/main/app-settings'
import type { NativeP4SessionCoreHooks } from '../../../../src/shared/desktop-protocol/native-p4-sessions'

// Only open is a fault-injection facade; all successful operations use real FDs,
// POSIX hard links, fsync and the SDK's isolated on-disk session format.
vi.mock('node:fs/promises', async importOriginal => {
  const actual = await importOriginal<typeof import('node:fs/promises')>()
  return { ...actual, open: vi.fn(actual.open) }
})
let realOpen: typeof files.open
const roots: string[] = []
const settings: AppSettings[] = []
const cleanupDescriptors: (() => Promise<void>)[] = []
beforeEach(async () => {
  realOpen = (await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')).open
  vi.mocked(files.open).mockReset().mockImplementation(realOpen)
})
afterEach(async () => {
  vi.restoreAllMocks()
  vi.mocked(files.open).mockReset()
  for (const close of cleanupDescriptors.splice(0)) await close()
  for (const store of settings.splice(0)) await store.shutdown()
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true })
})

async function syntheticTempSDKSession() {
  const root = mkdtempSync(join(tmpdir(), 'pion-native-migration-publication-'))
  roots.push(root)
  const cwd = join(root, 'source-project'), destination = join(root, 'target-project')
  const bucket = join(root, 'isolated-sdk', 'sessions', 'source')
  const targetDir = join(root, 'isolated-sdk', 'sessions', 'target')
  for (const dir of [cwd, destination, bucket]) mkdirSync(dir, { recursive: true })
  const manager = SessionManager.create(cwd, bucket)
  manager.appendMessage({ role: 'user', content: 'synthetic migration only', timestamp: 1234 })
  manager.appendMessage({ role: 'assistant', content: [{ type: 'text', text: 'retained reply' }],
    api: 'openai-responses', provider: 'openai', model: 'fixture', stopReason: 'stop', timestamp: 2345,
    usage: { input: 1, output: 1, cacheRead: 0, cacheWrite: 0, totalTokens: 2,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } } })
  const source = manager.getSessionFile()!, target = join(targetDir, basename(source))
  const original = readFileSync(source, 'utf8')
  const preference = { provider: 'fixture-provider', modelId: 'exact-fixture-model' }
  const preferences = new AppSettings(join(root, 'profile', 'pion-settings.json'))
  settings.push(preferences)
  await preferences.setSessionModel(source, preference)
  const captureSession = vi.fn(async (_path: string) => {})
  const backend = { key: 'original-source', cwd, sessionPath: source, historyMutation: false, busy: false }
  const removals = new Set<string>(), quarantine = new Set<string>(), unknown = new Set<object>()
  const stopped = vi.fn(async () => {})
  const host: AgentBridge = Object.create(AgentBridge.prototype)
  Object.assign(host, {
    getActiveBackend: () => backend, assertHistoryAvailable: vi.fn(),
    sessionDirFor: (path: string) => path === cwd ? bucket : targetDir,
    stopHistoryWriter: stopped, markSubagentBackendGone: vi.fn(),
    backendPool: new Map([[backend.key, backend]]), backendKeysBySessionPath: new Map([[source, backend.key]]),
    sessionRemovalPaths: removals, quarantinedSessionPaths: quarantine, nativeSessionFileUnknown: unknown,
    usageLedger: { captureSession }, sessionModelPreferences: preferences,
    sessionManagers: new Map(), sessionManagerSignatures: new Map(), unreadSessionPaths: new Set(),
    clearBackendToolPermissionRequests: vi.fn(), clearBackendExtensionUiRequests: vi.fn()
  })
  const hooks: NativeP4SessionCoreHooks = {
    source: { cwd, sessionPath: source, sessionId: manager.getSessionId(), selectionRevision: 1 },
    assertCurrent: vi.fn(), beforeMutation: vi.fn(), committed: vi.fn(),
    realTarget: vi.fn(), completed: vi.fn()
  }
  return { host, root, source, target, destination, cwd, original, preference, preferences,
    captureSession, backend, removals, quarantine, unknown, stopped, hooks }
}

describe.skipIf(process.platform === 'win32')('native migration publication on real POSIX files', () => {
  it('captures its stamp after the owned hard-link unlink, then migrates bytes, SDK identity and queued model preferences', async () => {
    const h = await syntheticTempSDKSession()
    let linked: ReturnType<typeof statSync> | undefined
    let linkedCtime: bigint | undefined
    h.hooks.committed = vi.fn(path => {
      expect(path).toBe(h.target)
      linked = statSync(h.target)
      linkedCtime = statSync(h.target, { bigint: true }).ctimeNs
      expect(linked.nlink).toBe(2)
      expect(existsSync(h.source)).toBe(true)
    })
    h.captureSession.mockImplementation(async path => {
      expect(existsSync(h.source)).toBe(true)
      expect(h.stopped).toHaveBeenCalledTimes(1)
      if (path === h.target) {
        const published = statSync(path)
        expect(published.ino).toBe(linked!.ino)
        expect(published.nlink).toBe(1)
        expect(statSync(path, { bigint: true }).ctimeNs).not.toBe(linkedCtime)
      }
    })
    await expect(h.host.migrateSessionToProject(h.destination, h.hooks)).resolves.toBe(h.target)
    expect(existsSync(h.source)).toBe(false)
    const lines = h.original.split('\n')
    const header = JSON.parse(lines[0])
    lines[0] = JSON.stringify({ ...header, cwd: h.destination })
    expect(readFileSync(h.target, 'utf8')).toBe(lines.join('\n'))
    expect(JSON.parse(readFileSync(h.target, 'utf8').split('\n')[0])).toMatchObject({ id: header.id, cwd: h.destination })
    expect(h.captureSession.mock.calls.map(([path]) => path)).toEqual([h.source, h.target])
    expect(h.preferences.getSessionModel(h.source)).toBeUndefined()
    expect(h.preferences.getSessionModel(h.target)).toEqual(h.preference)
    const reloaded = new AppSettings(join(h.root, 'profile', 'pion-settings.json'))
    settings.push(reloaded)
    await reloaded.load()
    expect(reloaded.getSessionModel(h.source)).toBeUndefined()
    expect(reloaded.getSessionModel(h.target)).toEqual(h.preference)
    expect(h.hooks.completed).toHaveBeenCalledTimes(1)
    expect(h.hooks.realTarget).toHaveBeenCalledWith({ cwd: h.destination, sessionPath: h.target, sessionId: header.id }, '', [])
    expect(h.removals.size).toBe(0)
    expect(h.unknown.size).toBe(0)
  })

  it('leaves a colliding destination and the complete original source untouched', async () => {
    const h = await syntheticTempSDKSession()
    mkdirSync(join(h.root, 'isolated-sdk', 'sessions', 'target'), { recursive: true })
    writeFileSync(h.target, 'pre-existing destination\n')
    await expect(h.host.migrateSessionToProject(h.destination, h.hooks)).rejects.toMatchObject({ code: 'EEXIST' })
    expect(readFileSync(h.source, 'utf8')).toBe(h.original)
    expect(readFileSync(h.target, 'utf8')).toBe('pre-existing destination\n')
    expect(h.captureSession.mock.calls.map(([path]) => path)).toEqual([h.source])
    expect(h.hooks.committed).not.toHaveBeenCalled()
    expect(h.hooks.completed).not.toHaveBeenCalled()
    expect(h.removals).toEqual(new Set([h.source, h.target]))
    expect(h.quarantine).toEqual(new Set([h.source, h.target]))
  })

  it.each(['edit', 'replace', 'symlink'] as const)('retains source and published partial facts after an external destination %s', async kind => {
    const h = await syntheticTempSDKSession()
    h.captureSession.mockImplementation(async path => {
      if (path !== h.target) return
      if (kind === 'edit') writeFileSync(path, readFileSync(path, 'utf8') + 'outside change\n')
      else if (kind === 'replace') {
        const replacement = join(h.root, 'replacement.jsonl')
        writeFileSync(replacement, readFileSync(path))
        renameSync(replacement, path)
      } else {
        const replacement = join(h.root, 'symlink-target.jsonl')
        renameSync(path, replacement)
        await files.symlink(replacement, path)
      }
    })
    await expect(h.host.migrateSessionToProject(h.destination, h.hooks)).rejects.toThrow('Native destination stamp retired')
    expect(readFileSync(h.source, 'utf8')).toBe(h.original)
    expect(existsSync(h.target)).toBe(true)
    expect(h.hooks.committed).toHaveBeenCalledWith(h.target)
    expect(h.hooks.completed).not.toHaveBeenCalled()
    expect(h.removals).toEqual(new Set([h.source, h.target]))
    expect(h.quarantine).toEqual(new Set([h.source, h.target]))
    expect(h.unknown.size).toBe(1)
    // The production journal owns the original FD; cleanup here closes it once.
    const resource = [...h.unknown][0] as { stage: Awaited<ReturnType<typeof files.open>> }
    cleanupDescriptors.push(() => resource.stage.close())
  })

  it('retains the actual destination FD and rejected close Promise without removing source or retrying close', async () => {
    const h = await syntheticTempSDKSession()
    const failure = new Error('synthetic destination close unknown')
    const rejected = Promise.reject<void>(failure)
    void rejected.catch(() => {})
    let held: Awaited<ReturnType<typeof files.open>> | undefined
    let close: (() => Promise<void>) | undefined
    vi.mocked(files.open).mockImplementation(async (...args) => {
      const handle = await realOpen(...args)
      if (String(args[0]) === h.target) {
        held = handle
        cleanupDescriptors.push(handle.close.bind(handle))
        close = vi.fn(() => rejected)
        handle.close = close
      }
      return handle
    })
    await expect(h.host.migrateSessionToProject(h.destination, h.hooks)).rejects.toBe(failure)
    expect(close).toHaveBeenCalledTimes(1)
    expect(readFileSync(h.source, 'utf8')).toBe(h.original)
    expect(existsSync(h.target)).toBe(true)
    expect(h.hooks.committed).toHaveBeenCalledWith(h.target)
    expect(h.hooks.completed).not.toHaveBeenCalled()
    const resource = [...h.unknown][0] as { stage: unknown; stageClose: Promise<void> }
    expect(resource.stage).toBe(held)
    expect(resource.stageClose).toBe(rejected)
    expect(h.removals).toEqual(new Set([h.source, h.target]))
    expect(h.quarantine).toEqual(new Set([h.source, h.target]))
    await expect(h.host.migrateSessionToProject(h.destination, h.hooks)).rejects.toThrow('Native session file pending')
    expect(close).toHaveBeenCalledTimes(1)
  })
})
