import { mkdtemp, rm, stat } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { createNativeDraftService, type NativeDraftServicePorts } from '../../../../src/host/native/conversation/draft-service'
import { NativeAttachmentStore } from '../../../../src/host/native/media/attachments'
import { NativeTextReferenceStore } from '../../../../src/host/native/media/text-references'
import { NativeDraftStore, type NativeDraftSnapshot } from '../../../../src/host/native/conversation/draft-store'
import type { NativeConversationTarget } from '../../../../src/shared/desktop-protocol/native-conversation'
import { parseNativeDraftListParams, type NativeDraftKey, type NativeDraftListPage, type NativeDraftWriteReceipt } from '../../../../src/shared/desktop-protocol/native-drafts'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import { makeStaticPng } from '../../../fixtures/static-png'

const a: NativeConversationTarget = { cwd: '/project', sessionPath: '/sessions/a.jsonl', sessionId: 'a', selectionRevision: 1 }
const b: NativeConversationTarget = { ...a, sessionPath: '/sessions/b.jsonl', sessionId: 'b', selectionRevision: 2 }
const key = (t = a): NativeDraftKey => ({ cwd: t.cwd, sessionPath: t.sessionPath, sessionId: t.sessionId, localDraftId: t.sessionPath ? null : '11111111-1111-4111-8111-111111111111' })
const raw = (value: unknown): string => JSON.stringify(value)
const save = (t = a, k = key(t), expectedRevision = 0) => raw({ target: t, key: k, expectedRevision, text: 'saved', attachmentIds: [], referenceIds: [] })
function fixture(snapshot: NativeDraftSnapshot | null = null) {
  let alive = true
  const owner = { assertCurrent() { if (!alive) throw new Error('retired') } }
  let active: NativeConversationTarget | null = null
  const attachments = new NativeAttachmentStore(owner)
  const textReferences = new NativeTextReferenceStore(owner)
  const store: NativeDraftServicePorts['store'] = {
    load: vi.fn(async (k, g) => { g(); return { key: k, revision: 0, present: snapshot !== null, snapshot } }),
    save: vi.fn(async (p, resolve, g) => { g(); resolve(p, g); return { key: p.key, revision: 1, present: true } }),
    clear: vi.fn(async (p, g) => { g(); return { key: p.key, revision: 1, present: false } }),
    discardLocal: vi.fn(async (p, g) => { g(); return { key: p.key, revision: p.expectedRevision + 1, present: false } }),
    list: vi.fn(async g => { g(); return [{ key: key(), revision: 0, present: false }] }),
    hasPending: () => false
  }
  const service = createNativeDraftService({ store, attachments, textReferences, owner,
    selectedTarget: () => active,
    canonicalTarget: t => active && t.selectionRevision === active.selectionRevision ? active : t,
    assertSelected: t => {
      const captured = active
      if (!captured || raw(captured) !== raw(t)) throw new Error('selection')
      return () => { if (active !== captured) throw new Error('stale selection') }
    }
  })
  return { service, store, attachments, textReferences, owner,
    choose(t: NativeConversationTarget, record = true) { if (raw(active) !== raw(t)) active = t; if (record) service.selected(t) },
    bind(t: NativeConversationTarget) { active = t },
    retireOwner() { alive = false }
  }
}

describe('native draft owner-bound composition', () => {
  it('discards a cold local key while preserving a different selected draft receipt and actual pending', async () => {
    const f = fixture()
    const local = { ...a, sessionPath: null, sessionId: null }
    const cold = key(local)
    f.choose(a)
    await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    vi.mocked(f.store.list).mockResolvedValueOnce([{ key: cold, revision: 4, present: true }])
    await f.service.execute('drafts.list', 'null')
    let finish!: () => void
    vi.mocked(f.store.discardLocal).mockImplementationOnce((params, guard) => new Promise(resolve => {
      guard()
      expect(params).toEqual({ key: cold, expectedRevision: 4 })
      finish = () => { guard(); resolve({ key: cold, revision: 5, present: false }) }
    }))
    const pending = f.service.execute('drafts.discardLocal', raw({ key: cold, expectedRevision: 4 }))
    expect(f.service.hasPending()).toBe(true)
    const rewind = f.service.captureRewindSource(a, key(), 0)
    expect(rewind).not.toThrow()
    await expect(f.service.execute('drafts.discardLocal', raw({ key: cold, expectedRevision: 4 }))).rejects.toThrow()
    await expect(f.service.execute('drafts.save', save())).resolves.toMatchObject({ key: key(), present: true })
    finish()
    await expect(pending).resolves.toEqual({ key: cold, revision: 5, present: false })
    expect(f.service.hasPending()).toBe(false)
    expect(f.store.clear).not.toHaveBeenCalled()
    f.choose({ ...local, selectionRevision: 3 })
    await expect(f.service.execute('drafts.load', raw({ key: cold, target: { ...local, selectionRevision: 3 } }))).rejects.toThrow()
    expect(f.store.load).toHaveBeenCalledTimes(1)
    await expect(f.service.execute('drafts.discardLocal', raw({ key: key(), expectedRevision: 1 }))).rejects.toThrow()
  })
  it('holds rewind only for work on its exact draft and retires the old revision after save', async () => {
    const f = fixture()
    f.choose(a)
    await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    const check = f.service.captureRewindSource(a, key(), 0)
    const writing = f.service.execute('drafts.save', save())
    expect(check).toThrow()
    await writing
    expect(check).toThrow()
    expect(f.service.captureRewindSource(a, key(), 1)).not.toThrow()
  })
  it('needs discard provenance and leaves zero-CAS absence and latest CAS to the real Store', async () => {
    const f = fixture()
    const root = await mkdtemp(join(tmpdir(), 'pion-draft-service-'))
    const store = new NativeDraftStore(root)
    vi.mocked(f.store.discardLocal).mockImplementation((params, guard) => store.discardLocal(params, guard))
    vi.mocked(f.store.list).mockImplementation(guard => store.list(guard))
    const cold = key({ ...a, sessionPath: null, sessionId: null })
    const blank = { ...cold, localDraftId: '22222222-2222-4222-8222-222222222222' }
    const discard = (k: NativeDraftKey, expectedRevision: number) => f.service.execute('drafts.discardLocal', raw({ key: k, expectedRevision }))
    const seed = (cas: number) => store.save({ key: cold, expectedRevision: cas, text: 'saved', attachmentIds: [], referenceIds: [] },
      () => ({ attachments: [], references: [] }), () => {})
    try {
      await expect(discard(blank, 0)).resolves.toEqual({ key: blank, revision: 0, present: false })
      await expect(stat(join(root, 'native-drafts'))).rejects.toMatchObject({ code: 'ENOENT' })
      await seed(0)
      await expect(discard(cold, 1)).rejects.toThrow('Native draft source rejected')
      expect(f.store.discardLocal).toHaveBeenCalledTimes(1)
      await expect(discard(cold, 0)).rejects.toThrow()
      expect(f.store.discardLocal).toHaveBeenCalledTimes(2)
      await f.service.execute('drafts.list', 'null')
      await seed(1)
      await expect(discard(cold, 1)).rejects.toThrow() // Listed CAS is stale; the Store sees revision 2.
      expect(f.store.discardLocal).toHaveBeenCalledTimes(3)
      await expect(discard(cold, 2)).rejects.toThrow('Native draft source rejected')
      await f.service.execute('drafts.list', 'null')
      await expect(discard(cold, 2)).resolves.toEqual({ key: cold, revision: 3, present: false })
    } finally {
      await store.shutdown()
      await rm(root, { recursive: true, force: true })
    }
  })

  it.each(['drafts.load', 'drafts.bind'] as const)('accepts exact hidden discard evidence from successful %s', async method => {
    const f = fixture()
    const local = { ...a, sessionPath: null, sessionId: null }
    const k = key(local)
    const load = raw({ target: local, key: k })
    const discard = (key: NativeDraftKey, expectedRevision: number) => f.service.execute('drafts.discardLocal', raw({ key, expectedRevision }))
    f.choose(local)
    if (method === 'drafts.bind') {
      vi.mocked(f.store.load).mockRejectedValueOnce(new Error('load failed'))
      await expect(f.service.execute('drafts.load', load)).rejects.toThrow()
      await expect(discard(k, 3)).rejects.toThrow()
    }
    vi.mocked(f.store.load).mockResolvedValueOnce({ key: k, revision: 3, present: false, snapshot: null })
    await f.service.execute(method, load)
    f.choose(b)
    await expect(discard({ ...k, cwd: '/other' }, 3)).rejects.toThrow()
    await expect(discard(k, 4)).rejects.toThrow()
    expect(f.store.discardLocal).not.toHaveBeenCalled()
    vi.mocked(f.store.discardLocal).mockResolvedValueOnce({ key: k, revision: 3, present: false })
    await expect(discard(k, 3)).resolves.toEqual({ key: k, revision: 3, present: false })
  })

  it('pages full long-path metadata and admits discard only after that page has returned', async () => {
    const f = fixture()
    const rows: NativeDraftWriteReceipt[] = Array.from({ length: 160 }, (_, i) => ({
      key: { ...key(), cwd: `/${'界'.repeat(1300)}/${i}`, sessionPath: `/${'路'.repeat(1300)}/${i}` }, revision: i, present: true
    }))
    rows[rows.length - 1].key = key({ ...a, sessionPath: null, sessionId: null })
    vi.mocked(f.store.list).mockResolvedValueOnce(rows)
    let page = await f.service.execute('drafts.list', 'null') as NativeDraftListPage
    expect(page.drafts.length).toBeGreaterThan(0)
    expect(page.drafts.length).toBeLessThan(rows.length)
    const captured = rows.map(r => ({ ...r, key: { ...r.key } }))
    const cold = captured[captured.length - 1]
    const discard = raw({ key: cold.key, expectedRevision: cold.revision })
    await expect(f.service.execute('drafts.discardLocal', discard)).rejects.toThrow()
    expect(f.store.discardLocal).not.toHaveBeenCalled()
    // Later Store changes leave the old in-process display snapshot intact.
    rows[rows.length - 1].revision += 1
    rows[rows.length - 1].key.cwd = '/changed'
    const collected: NativeDraftWriteReceipt[] = []
    while (true) {
      expect(() => nativeDisplayPayload({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true, value: page })).not.toThrow()
      collected.push(...page.drafts)
      if (page.nextCursor === null) break
      page = await f.service.execute('drafts.list', raw({ cursor: page.nextCursor })) as NativeDraftListPage
    }
    expect(collected).toEqual(captured)
    expect(f.store.list).toHaveBeenCalledTimes(1)
    const other = fixture()
    await expect(other.service.execute('drafts.discardLocal', discard)).rejects.toThrow()
    await expect(f.service.execute('drafts.discardLocal', discard)).resolves.toEqual({ key: cold.key, revision: cold.revision + 1, present: false })
  })

  it('uses only the cursor token and retires old cursors on a fresh list or owner', async () => {
    for (const params of [{}, { cursor: null }, { cursor: '1' }]) {
      expect(() => parseNativeDraftListParams(raw(params))).toThrow()
    }
    const f = fixture()
    const rows: NativeDraftWriteReceipt[] = Array.from({ length: 300 }, (_, i) => ({
      key: { ...key(), cwd: `/${'x'.repeat(3900)}/${i}` }, revision: 0, present: true
    }))
    vi.mocked(f.store.list).mockResolvedValue(rows)
    const first = await f.service.execute('drafts.list', 'null') as NativeDraftListPage
    expect(first.nextCursor).not.toBeNull()
    const other = fixture()
    await expect(other.service.execute('drafts.list', raw({ cursor: first.nextCursor }))).rejects.toThrow()
    await f.service.execute('drafts.list', 'null')
    await expect(f.service.execute('drafts.list', raw({ cursor: first.nextCursor }))).rejects.toThrow()
    const fresh = await f.service.execute('drafts.list', 'null') as NativeDraftListPage
    f.retireOwner()
    await expect(f.service.execute('drafts.list', raw({ cursor: fresh.nextCursor }))).rejects.toThrow()
  })

  it('a superseding list retires publication while the original actual Store work still drains', async () => {
    const f = fixture()
    let resolve!: (rows: NativeDraftWriteReceipt[]) => void
    vi.mocked(f.store.list).mockImplementationOnce(() => new Promise(done => { resolve = done }))
    const old = f.service.execute('drafts.list', 'null')
    await f.service.execute('drafts.list', 'null')
    expect(f.service.hasPending()).toBe(true)
    const rejected = expect(old).rejects.toThrow()
    resolve([])
    await rejected
    expect(f.service.hasPending()).toBe(false)
  })
  it('metadata and peer targets grant no source; successful load retains hidden save authority', async () => {
    const f = fixture()
    f.choose(a, false)
    await f.service.execute('drafts.list', 'null')
    await expect(f.service.execute('drafts.load', raw({ target: a, key: key() }))).rejects.toThrow()
    await expect(f.service.execute('drafts.save', save())).rejects.toThrow()
    f.service.selected(a)
    await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    f.choose(b)
    await expect(f.service.execute('drafts.save', save())).resolves.toMatchObject({ revision: 1, present: true, target: a })
    await expect(f.service.execute('drafts.clear', raw({ target: b, key: key(), expectedRevision: 1 }))).rejects.toThrow()
  })

  it('equivalent select preserves a loaded receipt; A-B-A retires its old incarnation', async () => {
    const f = fixture()
    f.choose(a)
    await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    f.choose(a)
    f.choose(b)
    f.choose({ ...a, selectionRevision: 3 })
    await expect(f.service.execute('drafts.save', save())).rejects.toThrow()
    const fresh = { ...a, selectionRevision: 3 }
    await f.service.execute('drafts.load', raw({ target: fresh, key: key() }))
    await expect(f.service.execute('drafts.save', save(fresh))).resolves.toMatchObject({ revision: 1 })
  })

  it('recovers a failed initial local load using metadata only and keeps write authority ungranted until success', async () => {
    const f = fixture({ text: 'disk draft', attachments: [], references: [] })
    const local = { ...a, sessionPath: null, sessionId: null }
    const localKey = key(local)
    const request = raw({ target: local, key: localKey })
    f.choose(local)
    const images = vi.spyOn(f.attachments, 'restore'), refs = vi.spyOn(f.textReferences, 'restore')
    await expect(f.service.execute('drafts.bind', request)).rejects.toThrow()
    vi.mocked(f.store.load).mockRejectedValueOnce(new Error('settled load failure'))
    await expect(f.service.execute('drafts.load', request)).rejects.toThrow('settled load failure')
    await expect(f.service.execute('drafts.save', save(local, localKey))).rejects.toThrow()
    const other = { ...localKey, localDraftId: '22222222-2222-4222-8222-222222222222' }
    await expect(f.service.execute('drafts.bind', raw({ target: local, key: other }))).rejects.toThrow()
    await expect(f.service.execute('drafts.bind', request)).resolves.toEqual({ key: localKey, revision: 0, present: true, target: local })
    expect(images).not.toHaveBeenCalled()
    expect(refs).not.toHaveBeenCalled()
    await expect(f.service.execute('drafts.save', save(local, localKey))).resolves.toMatchObject({ present: true })
  })

  it('binds fresh selection metadata without restoring IDs or replacing current memory', async () => {
    const f = fixture({ text: 'disk', attachments: [{ name: 'a.png', mimeType: 'image/png', bytes: makeStaticPng() }],
      references: [{ name: 'a.txt', path: 'a.txt', content: 'private' }] })
    f.choose(a)
    const loaded = await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    if (!('attachments' in loaded)) throw new Error('load shape')
    const images = vi.spyOn(f.attachments, 'restore'), refs = vi.spyOn(f.textReferences, 'restore')
    f.choose(b)
    // Hidden saves keep their original source even though the UI revision advanced.
    await expect(f.service.execute('drafts.save', save({ ...a, selectionRevision: 2 }))).rejects.toThrow()
    const fresh = { ...a, selectionRevision: 3 }
    f.choose(fresh)
    await expect(f.service.execute('drafts.bind', raw({ target: a, key: key() }))).rejects.toThrow()
    const bound = await f.service.execute('drafts.bind', raw({ target: fresh, key: key() }))
    expect(bound).toEqual({ key: key(), revision: 0, present: true, target: fresh })
    expect(images).not.toHaveBeenCalled(); expect(refs).not.toHaveBeenCalled()
    await expect(f.service.execute('drafts.save', raw({ target: fresh, key: key(), expectedRevision: 0, text: 'current edited text',
      attachmentIds: loaded.attachments.map(v => v.id), referenceIds: loaded.references.map(v => v.id) }))).resolves.toMatchObject({ revision: 1 })
    f.choose({ ...b, selectionRevision: 4 })
    await expect(f.service.execute('drafts.bind', raw({ target: fresh, key: key() }))).rejects.toThrow()
  })

  it.each([true, false])('reconciles a retired post-rename write only against its exact private snapshot (matches=%s)', async matches => {
    const f = fixture()
    f.choose(a)
    await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    const fresh = { ...a, selectionRevision: 3 }
    vi.mocked(f.store.save).mockImplementation(async (p, resolve, guard) => {
      resolve(p, guard)
      // Model the positive rename followed by the original source guard retiring.
      f.choose(b); f.choose(fresh)
      vi.mocked(f.store.load).mockImplementation(async (k, g) => {
        g(); return { key: k, revision: 1, present: true, snapshot: { text: matches ? 'saved' : 'other newer content', attachments: [], references: [] } }
      })
      guard()
      throw new Error('unreachable')
    })
    await expect(f.service.execute('drafts.save', save())).rejects.toThrow()
    const binding = f.service.execute('drafts.bind', raw({ target: fresh, key: key() }))
    if (matches) {
      await expect(binding).resolves.toEqual({ key: key(), revision: 1, present: true, target: fresh })
      await expect(f.service.execute('drafts.save', save(fresh, key(), 0))).rejects.toThrow()
    } else await expect(binding).rejects.toThrow()
    expect(f.store.save).toHaveBeenCalledOnce() // bind performs no write/replay
  })

  it('keeps distinct hidden local keys writable until their own key is freshly bound', async () => {
    const f = fixture(), localA = { ...a, sessionPath: null, sessionId: null }
    const localB = { ...localA, selectionRevision: 2 }
    const keyA = key(localA), keyB = { ...key(localB), localDraftId: '22222222-2222-4222-8222-222222222222' }
    f.choose(localA)
    await f.service.execute('drafts.load', raw({ target: localA, key: keyA }))
    f.choose(localB)
    await f.service.execute('drafts.load', raw({ target: localB, key: keyB }))
    await expect(f.service.execute('drafts.save', save(localA, keyA))).resolves.toMatchObject({ revision: 1 })
    vi.mocked(f.store.load).mockImplementation(async (k, g) => { g(); return { key: k, revision: 1, present: true,
      snapshot: { text: 'saved', attachments: [], references: [] } } })
    const fresh = { ...localA, selectionRevision: 3 }
    f.choose(fresh)
    await f.service.execute('drafts.bind', raw({ target: fresh, key: keyA }))
    await expect(f.service.execute('drafts.save', save(localA, keyA, 1))).rejects.toThrow()
    await expect(f.service.execute('drafts.save', save(localB, keyB))).resolves.toMatchObject({ revision: 1 })
  })

  it('requires private prior admission for local bind and validates existing identity without minting IDs', async () => {
    const f = fixture(), local = { ...a, sessionPath: null, sessionId: null }
    f.choose(local)
    await expect(f.service.execute('drafts.bind', raw({ target: local, key: key(local) }))).rejects.toThrow()
    await f.service.execute('drafts.load', raw({ target: local, key: key(local) }))
    f.choose(b)
    const freshLocal = { ...local, selectionRevision: 3 }
    f.choose(freshLocal)
    await expect(f.service.execute('drafts.bind', raw({ target: freshLocal, key: key(local) }))).resolves.toMatchObject({ revision: 0 })
    const fresh = { ...a, selectionRevision: 4 }
    f.choose(fresh)
    await expect(f.service.execute('drafts.bind', raw({ target: fresh, key: key() }))).resolves.toMatchObject({ revision: 0 })
    expect(f.store.save).not.toHaveBeenCalled()
  })

  it('only acceptedSend permits clearing a loaded local key through its allocated target', async () => {
    const f = fixture()
    const local = { ...a, sessionPath: null, sessionId: null }
    const localKey = key(local)
    f.choose(local)
    await f.service.execute('drafts.load', raw({ target: local, key: localKey }))
    f.bind(a)
    const clear = raw({ target: a, key: localKey, expectedRevision: 0 })
    await expect(f.service.execute('drafts.clear', clear)).rejects.toThrow()
    f.service.acceptedSend(local, a)
    await expect(f.service.execute('drafts.clear', raw({ target: a, key: localKey, expectedRevision: 9 }))).rejects.toThrow()
    await expect(f.service.execute('drafts.clear', clear)).resolves.toMatchObject({ key: localKey, present: false })
  })

  it.each(['existing', 'local'] as const)('inherits only accepted %s Send clear authority through the fresh actual selection', async kind => {
    const f = fixture()
    const original = kind === 'local' ? { ...a, sessionPath: null, sessionId: null } : a
    const originalKey = key(original)
    const actual = { ...a, selectionRevision: 3 }
    f.choose(original)
    await f.service.execute('drafts.load', raw({ target: original, key: originalKey }))
    f.bind(a)
    f.service.acceptedSend(original, a)
    f.choose(actual)
    await expect(f.service.execute('drafts.save', save(original, originalKey))).rejects.toThrow()
    await expect(f.service.execute('drafts.clear', raw({ target: a, key: originalKey, expectedRevision: 0 }))).rejects.toThrow()
    await expect(f.service.execute('drafts.clear', raw({ target: actual, key: originalKey, expectedRevision: 9 }))).rejects.toThrow()
    await expect(f.service.execute('drafts.clear', raw({ target: actual, key: originalKey, expectedRevision: 0 })))
      .resolves.toMatchObject({ key: originalKey, revision: 1, present: false, target: actual })
    // The cached Entity now loads the SDK session key, rather than retaining
    // the allocated local key or reviving its retired save capability.
    vi.mocked(f.store.load).mockImplementation(async (k, guard) => { guard(); return { key: k, revision: 1, present: false, snapshot: null } })
    await expect(f.service.execute('drafts.load', raw({ target: actual, key: key(actual) })))
      .resolves.toMatchObject({ key: key(actual), revision: 1 })
    await expect(f.service.execute('drafts.save', save(actual, key(actual), 1))).resolves.toMatchObject({ present: true })
    await expect(f.service.execute('drafts.clear', raw({ target: actual, key: originalKey, expectedRevision: 0 }))).rejects.toThrow()
    await expect(f.service.execute('drafts.save', save(original, originalKey, 1))).rejects.toThrow()
  })

  it.each(['same allocation', 'A-B-A'] as const)('fences a clear already in flight across %s', async order => {
    const f = fixture()
    const local = { ...a, sessionPath: null, sessionId: null }
    const originalKey = key(local)
    const fresh = { ...a, selectionRevision: 3 }
    const request = (target: NativeConversationTarget) => raw({ target, key: originalKey, expectedRevision: 7 })
    f.choose(local)
    vi.mocked(f.store.load).mockResolvedValueOnce({ key: originalKey, revision: 7, present: true,
      snapshot: { text: 'already sent', attachments: [], references: [] } })
    await f.service.execute('drafts.load', raw({ target: local, key: originalKey }))
    f.bind(a)
    f.service.acceptedSend(local, a)
    let release!: () => void
    const gate = new Promise<void>(resolve => { release = resolve })
    vi.mocked(f.store.clear).mockImplementationOnce(async (params, guard) => {
      guard()
      expect(params).toEqual({ key: originalKey, expectedRevision: 7 })
      await gate
      guard()
      return { key: originalKey, revision: 8, present: false }
    })
    const pending = f.service.execute('drafts.clear', request(a))
    expect(f.service.hasPending()).toBe(true)
    if (order === 'A-B-A') f.choose(b)
    f.choose(fresh)
    await expect(f.service.execute('drafts.clear', request(a))).rejects.toThrow()
    await expect(f.service.execute('drafts.clear', request(fresh))).rejects.toThrow()
    await expect(f.service.execute('drafts.discardLocal', raw({ key: originalKey, expectedRevision: 7 }))).rejects.toThrow()
    expect(f.store.clear).toHaveBeenCalledOnce()
    release()
    if (order === 'same allocation') {
      await expect(pending).resolves.toEqual({ key: originalKey, revision: 8, present: false, target: a })
    } else {
      await expect(pending).rejects.toThrow()
    }
    expect(f.service.hasPending()).toBe(false)
  })

  it('retires non-Send ABA clears and revokes accepted inheritance across another actual scope', async () => {
    const f = fixture()
    f.choose(a)
    await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    f.choose(b)
    const fresh = { ...a, selectionRevision: 3 }
    f.choose(fresh)
    await expect(f.service.execute('drafts.clear', raw({ target: a, key: key(), expectedRevision: 0 }))).rejects.toThrow()
    await expect(f.service.execute('drafts.clear', raw({ target: fresh, key: key(), expectedRevision: 0 }))).rejects.toThrow()
    await f.service.execute('drafts.load', raw({ target: fresh, key: key() }))
    f.service.acceptedSend(fresh, fresh)
    f.choose({ ...b, selectionRevision: 4 })
    const returned = { ...a, selectionRevision: 5 }
    f.choose(returned)
    await expect(f.service.execute('drafts.clear', raw({ target: returned, key: key(), expectedRevision: 0 }))).rejects.toThrow()
    expect(f.store.clear).not.toHaveBeenCalled()
  })

  it('rejects accepted old clear after the same key is freshly loaded and written', async () => {
    const f = fixture()
    f.choose(a)
    await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    f.service.acceptedSend(a, a)
    const fresh = { ...a, selectionRevision: 3 }
    f.choose(fresh)
    await f.service.execute('drafts.load', raw({ target: fresh, key: key() }))
    await f.service.execute('drafts.save', save(fresh))
    await expect(f.service.execute('drafts.clear', raw({ target: fresh, key: key(), expectedRevision: 0 }))).rejects.toThrow()
    await expect(f.service.execute('drafts.clear', raw({ target: a, key: key(), expectedRevision: 1 }))).rejects.toThrow()
    expect(f.store.clear).not.toHaveBeenCalled()
  })

  it('rejects an in-flight accepted clear when a fresh same-key load replaces its receipt', async () => {
    const f = fixture()
    f.choose(a)
    await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    f.service.acceptedSend(a, a)
    const fresh = { ...a, selectionRevision: 3 }
    f.choose(fresh)
    let release!: () => void
    const gate = new Promise<void>(resolve => { release = resolve })
    vi.mocked(f.store.clear).mockImplementation(async (p, guard) => {
      await gate; guard()
      return { key: p.key, revision: 1, present: false }
    })
    const clearing = f.service.execute('drafts.clear', raw({ target: fresh, key: key(), expectedRevision: 0 }))
    await f.service.execute('drafts.load', raw({ target: fresh, key: key() }))
    release()
    await expect(clearing).rejects.toThrow()
  })

  it('returns only metadata and fresh IDs, and resolves snapshots through the original hidden scope', async () => {
    const snapshot: NativeDraftSnapshot = { text: 'draft', attachments: [{ name: 'a.png', mimeType: 'image/png', bytes: makeStaticPng() }],
      references: [{ name: 'a.txt', path: 'a.txt', content: 'private content' }] }
    const f = fixture(snapshot)
    f.choose(a)
    const result = await f.service.execute('drafts.load', raw({ target: a, key: key() }))
    expect(raw(result)).not.toContain('private content')
    expect(raw(result)).not.toContain('"bytes"')
    expect(raw(result)).not.toContain('"snapshot"')
    if (!('attachments' in result)) throw new Error('load shape')
    const imageId = result.attachments[0].id, refId = result.references[0].id
    f.choose(b)
    await f.service.execute('drafts.save', raw({ target: a, key: key(), expectedRevision: 0, text: 'draft', attachmentIds: [imageId], referenceIds: [refId] }))
    expect(f.store.save).toHaveBeenCalledOnce()
  })

  it('restores text beyond the retired character and byte limits without clipping', async () => {
    for (const text of ['x'.repeat(12_001), '界'.repeat(17_000)]) {
      const f = fixture({ text, attachments: [], references: [] })
      f.choose(a)
      await expect(f.service.execute('drafts.load', raw({ target: a, key: key() }))).resolves.toMatchObject({ text })
    }
  })

  it('rolls back restored images on reference failure and keeps large editable text private', async () => {
    const snapshot: NativeDraftSnapshot = { text: 'ok', attachments: [{ name: 'a.png', mimeType: 'image/png', bytes: makeStaticPng() }], references: [] }
    const f = fixture(snapshot)
    f.choose(a)
    const release = vi.spyOn(f.attachments, 'release')
    vi.spyOn(f.textReferences, 'restore').mockImplementation(() => { throw new Error('reference restore') })
    await expect(f.service.execute('drafts.load', raw({ target: a, key: key() }))).rejects.toThrow('reference restore')
    expect(release).toHaveBeenCalledOnce()
    const { ids: released } = release.mock.calls[0][1] as { ids: string[] }
    expect(() => f.attachments.snapshot(f.owner, released, a, () => {})).toThrow()
    const large = fixture({ ...snapshot, text: 'x'.repeat(64 * 1024 + 1) })
    large.choose(a)
    const restore = vi.spyOn(large.attachments, 'restore')
    await expect(large.service.execute('drafts.load', raw({ target: a, key: key() }))).resolves.toMatchObject({ text: 'x'.repeat(64 * 1024 + 1) })
    expect(restore).toHaveBeenCalledOnce()
  })

  it('keeps actual pending through retirement and rejects stale asynchronous loads', async () => {
    const f = fixture()
    f.choose(a)
    let release!: () => void
    const gate = new Promise<void>(resolve => { release = resolve })
    vi.mocked(f.store.load).mockImplementation(async (k, guard) => { await gate; guard(); return { key: k, revision: 0, present: false, snapshot: null } })
    const loading = f.service.execute('drafts.load', raw({ target: a, key: key() }))
    f.choose(b)
    expect(f.service.hasPending()).toBe(true)
    const closed = f.service.shutdown()
    expect(f.service.hasPending()).toBe(true)
    release()
    await expect(loading).rejects.toThrow()
    await closed
    expect(f.service.hasPending()).toBe(false)
  })
})
