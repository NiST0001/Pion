import { afterEach, describe, expect, it, vi } from 'vitest'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import type { SessionManager } from '@earendil-works/pi-coding-agent'
import { isSessionPublishedEvidence, publishSessionChild, type SessionPublicationFact } from '../../../src/main/agent/session-publication'
import { createNativeP4SessionSource } from '../../../src/host/native/business/session-source'
import type { NativeP4SessionCoreHooks } from '../../../src/shared/desktop-protocol/native-p4-sessions'

const faults = vi.hoisted(() => ({ directory: '', failDirectory: false }))
vi.mock('node:fs/promises', async importOriginal => {
  const fs = await importOriginal<typeof import('node:fs/promises')>()
  return { ...fs, open: vi.fn(async (...args: Parameters<typeof fs.open>) => {
    const handle = await fs.open(...args)
    if (String(args[0]) === faults.directory && faults.failDirectory) {
      vi.spyOn(handle, 'sync').mockRejectedValue(new Error('directory sync failed'))
    }
    return handle
  }) }
})
const roots: string[] = []
afterEach(async () => {
  faults.failDirectory = false; faults.directory = ''
  await Promise.all(roots.splice(0).map(path => rm(path, { recursive: true, force: true })))
})
async function fixture() {
  const cwd = await mkdtemp(join(tmpdir(), 'pion-publication-')); roots.push(cwd)
  const sourcePath = join(cwd, 'source.jsonl'), childPath = join(cwd, 'branch_child.jsonl')
  const sourceHeader = { type: 'session', version: 3, id: 'source', cwd, timestamp: '2026-01-01T00:00:00Z' }
  const childHeader = { ...sourceHeader, id: 'child', parentSession: sourcePath }
  const manager = (path: string, header: typeof sourceHeader) => ({
    getHeader: () => header, getSessionFile: () => path, getSessionId: () => header.id,
    getCwd: () => cwd, getEntries: () => [], getLeafId: () => null
  }) as unknown as SessionManager
  await writeFile(sourcePath, JSON.stringify(sourceHeader) + '\n')
  return { cwd, sourcePath, childPath, childHeader,
    source: manager(sourcePath, sourceHeader), child: manager(childPath, childHeader) }
}
const mutationArgs = { selectionEpoch: 1, selectionIntent: 1, confirmed: true as const }
async function nativeFixture(mutate: (hooks: NativeP4SessionCoreHooks) => Promise<void>) {
  const f = await fixture(), connection = {}, selection = {}
  const target = { cwd: f.cwd, sessionPath: f.sourcePath, sessionId: 'source', selectionRevision: 1 }
  const receipt = { connection, selection, selectionEpoch: 1, ownerId: 7, target, assertCurrent() {} }
  const source = createNativeP4SessionSource({ connection, currentSelection: () => receipt,
    conversation: { assertSelected: () => () => {}, withExternalMutation: async (_target, work) => work(() => {}) },
    bridge: { captureNativeSessionIntent: () => ({ forkPoints: async () => ({ points: [], leafId: null }),
      rename: async () => {}, mutate: async (_operation, _args, hooks) => mutate(hooks) }) }
  })
  return { ...f, native: source, context: { target, ownerId: 7, intentRevision: 1, assertCurrent() {} } }
}

describe('private session publication facts', () => {
  it('commits only after positive sync, path verification and every close', async () => {
    const f = await fixture()
    let fact!: SessionPublicationFact
    const committed = vi.fn(() => {
      expect(fact.source).toBeUndefined(); expect(fact.target).toBeUndefined()
      expect(fact.stage).toBeUndefined(); expect(fact.directory).toBeUndefined()
    })
    await publishSessionChild(f.source, () => f.child, { assertCurrent() {}, beforeMutation() {},
      retain: value => { fact = value }, committed })
    expect(committed).toHaveBeenCalledWith(f.childPath)
    expect(fact.evidence?.durability).toBe(process.platform === 'win32'
      ? 'file-synced-path-verified' : 'file-and-directory-synced')
    expect(fact.durable).toBe(process.platform !== 'win32')
  })

  it('keeps the actual published header/path/digest after owner retirement without completing or exposing them', async () => {
    let run!: (hooks: NativeP4SessionCoreHooks) => Promise<void>
    const f = await nativeFixture(hooks => run(hooks))
    let fact!: SessionPublicationFact
    run = async hooks => { await publishSessionChild(f.source, () => f.child, {
      assertCurrent: hooks.assertCurrent, beforeMutation: hooks.beforeMutation, retain: value => { fact = value },
      published: evidence => {
        f.native.retire(); hooks.published!(evidence)
        expect(f.native.facts()).toMatchObject([{ phase: 'unknown', publicationPhase: 'published', createdPath: f.childPath }])
      }, committed: path => {
        hooks.committed(path)
        // Mirror Bridge's private fact callback; this grants no UI adoption.
        hooks.realTarget({ cwd: f.cwd, sessionPath: path, sessionId: f.childHeader.id }, 'private draft', [])
      }
    }) }
    const result = await f.native.capture('copy', mutationArgs, f.context, () => {}).invoke()
    expect(result).toEqual({ phase: 'accepted', partial: true })
    expect(f.native.facts()).toMatchObject([{ phase: 'accepted', createdPath: f.childPath,
      publicationPhase: 'published', completed: false,
      publication: { header: f.childHeader, source: { path: f.sourcePath, cwd: f.cwd, sessionId: 'source', leafId: null } } }])
    expect(fact.published).toBe(true); expect(fact.durable).toBe(process.platform !== 'win32')
    expect(fact.durability).toBe(process.platform === 'win32' ? 'file-synced-path-verified' : 'file-and-directory-synced')
    for (const key of ['source', 'target', 'stage', 'directory', 'temporary'] as const) expect(fact[key]).toBeUndefined()
    for (const close of [fact.sourceClose, fact.targetClose, fact.stageClose]) await expect(close).resolves.toBeUndefined()
    if (process.platform !== 'win32') await expect(fact.directoryClose).resolves.toBeUndefined()
    const journal = f.native.facts()[0]
    expect(isSessionPublishedEvidence(journal.publication)).toBe(true)
    expect(journal.retainedEffect).toMatchObject({ text: 'private draft', images: [] })
    const assertRootCurrent = vi.fn(() => { throw new Error('Root retired') }), adopt = vi.fn()
    expect(() => f.native.takeEffect({ effectId: journal.retainedEffect!.effectId,
      target: { ...journal.retainedEffect!.target, selectionRevision: 2 },
      selectionEpoch: 1, selectionIntent: 1, draftRevision: 0 }, assertRootCurrent, adopt))
      .toThrow('Native session effect unavailable or target changed')
    expect(assertRootCurrent).not.toHaveBeenCalled(); expect(adopt).not.toHaveBeenCalled()
    expect(JSON.stringify(result)).not.toContain(f.childPath)
    expect(JSON.stringify(result)).not.toContain('private draft')
    expect(result).not.toHaveProperty('effect'); expect(result).not.toHaveProperty('header'); expect(result).not.toHaveProperty('images')
    expect(await readFile(f.childPath, 'utf8')).toBe(JSON.stringify(f.childHeader) + '\n')
    await expect(f.native.shutdown()).resolves.toBeUndefined()
  })

  it('rejects a genuine helper receipt from a different captured source', async () => {
    const other = await fixture()
    let run!: (hooks: NativeP4SessionCoreHooks) => Promise<void>
    const f = await nativeFixture(hooks => run(hooks))
    run = async hooks => { await publishSessionChild(other.source, () => other.child, {
      assertCurrent: hooks.assertCurrent, beforeMutation: hooks.beforeMutation, retain() {},
      published: evidence => hooks.published!(evidence), committed: hooks.committed
    }) }
    expect(await f.native.capture('copy', mutationArgs, f.context, () => {}).invoke()).toEqual({ phase: 'unknown' })
    expect(f.native.facts()[0].createdPath).toBeNull()
    expect(f.native.facts()[0].publication).toBeUndefined()
    await expect(f.native.shutdown()).resolves.toBeUndefined()
  })

  it('rejects JSON-shaped evidence even when its claimed source matches', async () => {
    let run!: (hooks: NativeP4SessionCoreHooks) => Promise<void>
    const f = await nativeFixture(hooks => run(hooks))
    run = async hooks => { hooks.beforeMutation(); hooks.published!({ path: f.childPath, header: f.childHeader,
      source: { path: f.sourcePath, sessionId: 'source', bytesDigest: 'fake', stamp: 'fake' }, bytesDigest: 'fake', origin: 'host-link' }) }
    expect(await f.native.capture('copy', mutationArgs, f.context, () => {}).invoke()).toEqual({ phase: 'unknown' })
    expect(f.native.facts()).toMatchObject([{ createdPath: null }])
    expect(f.native.facts()[0].publication).toBeUndefined()
    await expect(f.native.shutdown()).resolves.toBeUndefined()
  })

  it.skipIf(process.platform === 'win32')('preserves created success and warns after a POSIX directory-sync error', async () => {
    const f = await fixture(); faults.directory = f.cwd; faults.failDirectory = true
    let fact!: SessionPublicationFact
    const committed = vi.fn(), published = vi.fn()
    await expect(publishSessionChild(f.source, () => f.child, { assertCurrent() {}, beforeMutation() {},
      retain: value => { fact = value }, committed, published })).resolves.toMatchObject({ path: f.childPath })
    expect(published).toHaveBeenCalledOnce(); expect(committed).toHaveBeenCalledOnce()
    expect(fact.warning).toContain('directory sync failed')
    expect(fact).toMatchObject({ published: true, evidence: { path: f.childPath } })
    expect(fact.durability).toBeUndefined()
    expect(await readFile(f.childPath, 'utf8')).toBe(JSON.stringify(f.childHeader) + '\n')
  })

  it('keeps an existing unverified collision untouched and emits no success receipt', async () => {
    const f = await fixture(); await writeFile(f.childPath, 'existing unrelated content\n')
    let fact!: SessionPublicationFact
    const published = vi.fn(), committed = vi.fn()
    await expect(publishSessionChild(f.source, () => f.child, { assertCurrent() {}, beforeMutation() {},
      retain: value => { fact = value }, published, committed })).rejects.toThrow('分支已创建')
    expect(await readFile(f.childPath, 'utf8')).toBe('existing unrelated content\n')
    expect(published).not.toHaveBeenCalled(); expect(committed).not.toHaveBeenCalled()
    expect(fact.evidence).toBeUndefined()
  })

  it('selects the Windows boundary before mutation and gates POSIX directory sync without fallback', async () => {
    const code = await readFile(new URL('../../../src/main/agent/session-publication.ts', import.meta.url), 'utf8')
    expect(code.indexOf("const directorySync = process.platform !== 'win32'")).toBeLessThan(code.indexOf('options.beforeMutation()'))
    expect(code).toContain('if (directorySync) {\n      fact.directory = await open(')
    expect(code).toContain("fact.durability = directorySync ? 'file-and-directory-synced' : 'file-synced-path-verified'")
    expect(code).not.toContain("throw new Error('Session publication directory sync unsupported')")
    expect(code.indexOf("await close('source')")).toBeLessThan(code.indexOf('fact.durability ='))
  })
})
