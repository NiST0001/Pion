import * as fs from 'node:fs/promises'
import type { FileHandle } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { NativeDraftStore, validateNativeDraftSnapshot, type NativeDraftFileSystem } from '../../../../src/host/native/conversation/draft-store'
import { NativeAttachmentStore } from '../../../../src/host/native/media/attachments'
import { NativeTextReferenceStore } from '../../../../src/host/native/media/text-references'
import { parseNativeDraftParams, type NativeDraftKey } from '../../../../src/shared/desktop-protocol/native-drafts'
import { makeStaticPng } from '../../../fixtures/static-png'
import { NATIVE_ATTACHMENT_IMAGE_TYPES } from '../../../../src/shared/desktop-protocol/native-attachments'
const referenceFixtureBytes = 1024 * 1024 + 1

let root: string
beforeEach(async () => { root = await fs.mkdtemp(join(tmpdir(), 'pion-drafts-')) })
afterEach(async () => { await fs.rm(root, { recursive: true, force: true }) })
const key: NativeDraftKey = { cwd: '/project', sessionPath: null, sessionId: null, localDraftId: '11111111-1111-4111-8111-111111111111' }
const guard = (): void => undefined
const raw = (value: unknown): string => JSON.stringify(value)
const save = (expectedRevision = 0, text = 'draft') => ({ key, expectedRevision, text, attachmentIds: [], referenceIds: [] })
const empty = () => ({ attachments: [], references: [] })
const metadata = (): string => join(root, 'native-drafts', 'journal.json')

function gated() {
  let release!: () => void
  const wait = new Promise<void>(resolve => { release = resolve })
  let entered!: () => void
  const started = new Promise<void>(resolve => { entered = resolve })
  return { release, wait, entered, started }
}

describe('private native draft journal', () => {
  it('journals every desktop image input MIME without preview decoding', async () => {
    const owner = {}, scope = { cwd: key.cwd, sessionPath: null, sessionId: null, selectionRevision: 1 }
    const originals = Object.entries(NATIVE_ATTACHMENT_IMAGE_TYPES).map(([extension, mimeType]) => ({
      name: `original.${extension}`, mimeType, bytes: Uint8Array.from(Buffer.from(`private ${extension} bytes\0metadata`))
    }))
    const attachments = new NativeAttachmentStore(owner)
    const receipts = attachments.restore(owner, scope, originals, guard)
    const store = new NativeDraftStore(root)
    await store.save({ key, expectedRevision: 0, text: '', attachmentIds: receipts.map(r => r.id), referenceIds: [] },
      p => ({ attachments: attachments.snapshot(owner, p.attachmentIds, scope, guard), references: [] }), guard)
    await store.shutdown()
    const reopened = new NativeDraftStore(root)
    expect((await reopened.load(key, guard)).snapshot?.attachments).toEqual(originals)
    await Promise.all([reopened.shutdown(), attachments.shutdown()])
  })
  it('saves and reloads text beyond the retired 12000-character and 48000-byte limits', async () => {
    const text = '界'.repeat(17_000)
    const store = new NativeDraftStore(root)
    await store.save(save(0, text), empty, guard)
    await store.shutdown()
    const next = new NativeDraftStore(root)
    expect((await next.load(key, guard)).snapshot?.text).toBe(text)
    await next.shutdown()
  })

  it('parses complete reassembled text and validates NUL at the journal boundary', () => {
    expect(() => parseNativeDraftParams('drafts.save', raw(save(0, 'x'.repeat(256 * 1024))))).not.toThrow()
    expect(() => parseNativeDraftParams('drafts.save', raw(save(0, 'x'.repeat(2 * 1024 * 1024))))).not.toThrow()
    expect(parseNativeDraftParams('drafts.save', raw(save(0, 'a\0b'))).text).toBe('a\0b')
    expect(() => validateNativeDraftSnapshot({ text: 'a\0b', attachments: [], references: [] })).toThrow()
  })

  it('reads missing data without writes, restores stable UUIDs and keeps CAS tombstones across restart', async () => {
    const store = new NativeDraftStore(root)
    expect((await store.load(key, guard)).snapshot).toBeNull()
    await expect(fs.readFile(metadata())).rejects.toMatchObject({ code: 'ENOENT' })
    await store.save(save(), empty, guard)
    await store.shutdown()
    const next = new NativeDraftStore(root)
    expect(await next.list(guard)).toEqual([{ key, revision: 1, present: true }])
    expect((await next.load(key, guard)).snapshot?.text).toBe('draft')
    await next.clear({ key, expectedRevision: 1 }, guard)
    await next.shutdown()
    const third = new NativeDraftStore(root)
    expect(await third.load(key, guard)).toEqual({ key, revision: 2, present: false, snapshot: null })
    await expect(third.save(save(), empty, guard)).rejects.toThrow()
    await third.save(save(2, 'new'), empty, guard)
    await third.shutdown()
  })

  it('cold discards only an exact local key and CAS; untouched blank drafts create no journal', async () => {
    const store = new NativeDraftStore(root)
    const peer = { ...key, cwd: '/other-worktree' } // Same UUID, distinct key.
    const discard = (expectedRevision: number, target = key) => ({ key: target, expectedRevision })
    expect(await store.discardLocal(discard(0), guard)).toEqual({ key, revision: 0, present: false })
    await expect(fs.stat(join(root, 'native-drafts'))).rejects.toMatchObject({ code: 'ENOENT' })
    await store.save(save(), empty, guard)
    await store.save({ ...save(), key: peer }, empty, guard)
    await store.save(save(1, 'newer'), empty, guard)
    await store.shutdown()

    const cold = new NativeDraftStore(root)
    await expect(cold.discardLocal(discard(1), guard)).rejects.toThrow()
    expect(await cold.discardLocal(discard(2), guard)).toEqual({ key, revision: 3, present: false })
    const published = await fs.readFile(metadata(), 'utf8')
    expect(await cold.discardLocal(discard(3), guard)).toEqual({ key, revision: 3, present: false })
    expect(await fs.readFile(metadata(), 'utf8')).toBe(published)
    await cold.shutdown()
    const reopened = new NativeDraftStore(root)
    expect(await reopened.list(guard)).toEqual([{ key: peer, revision: 1, present: true }])
    expect((await reopened.load(peer, guard)).snapshot?.text).toBe('draft')
    await reopened.shutdown()
  })

  it('persists original image/reference snapshots, restores fresh IDs and never reopens source files', async () => {
    const owner = {}, scope = { cwd: key.cwd, sessionPath: null, sessionId: null, selectionRevision: 7 }
    const attachments = new NativeAttachmentStore(owner)
    const references = new NativeTextReferenceStore(owner)
    const image = attachments.restore(owner, scope, [{ name: 'original.png', mimeType: 'image/png', bytes: makeStaticPng() }], guard)[0]
    const ref = references.restore(owner, scope, [{ name: 'gone.txt', path: 'gone.txt', content: 'frozen private reference' }], guard)[0]
    const store = new NativeDraftStore(root)
    await store.save({ key, expectedRevision: 0, text: 'with inputs', attachmentIds: [image.id], referenceIds: [ref.id] }, p => ({
      attachments: attachments.snapshot(owner, p.attachmentIds, scope, guard),
      references: references.snapshot(owner, p.referenceIds, scope, guard)
    }), guard)
    await store.shutdown()
    const next = new NativeDraftStore(root)
    const loaded = (await next.load(key, guard)).snapshot!
    expect(Buffer.from(loaded.attachments[0].bytes)).toEqual(makeStaticPng())
    expect(loaded.references[0].content).toBe('frozen private reference')
    const newOwner = {}, newAttachments = new NativeAttachmentStore(newOwner), newRefs = new NativeTextReferenceStore(newOwner)
    expect(newAttachments.restore(newOwner, scope, loaded.attachments, guard)[0].id).not.toBe(image.id)
    expect(newRefs.restore(newOwner, scope, loaded.references, guard)[0].id).not.toBe(ref.id)
    for (const file of await fs.readdir(join(root, 'native-drafts'))) {
      expect((await fs.stat(join(root, 'native-drafts', file))).mode & 0o777).toBe(0o600)
    }
    expect(await fs.readFile(metadata(), 'utf8')).not.toContain('frozen private reference')
    await Promise.all([next.shutdown(), attachments.shutdown(), references.shutdown(), newAttachments.shutdown(), newRefs.shutdown()])
  })

  it('preserves a leading BOM in an already decoded private reference snapshot', async () => {
    const content = '\ufeffkept after File.text decoding'
    const store = new NativeDraftStore(root)
    const params = { ...save(), referenceIds: ['reference-00000000-0000-4000-8000-000000000000'] }
    await store.save(params, () => ({ attachments: [], references: [{ name: 'source.txt', path: 'source.txt', content }] }), guard)
    await store.shutdown()
    const reopened = new NativeDraftStore(root)
    expect((await reopened.load(key, guard)).snapshot?.references[0].content).toBe(content)
    await reopened.shutdown()
  })

  it('round-trips replacement-decoded references with NUL through blobs, journal and fresh IDs', async () => {
    const source = Buffer.alloc(referenceFixtureBytes, 0xff)
    source[0] = 0
    await fs.writeFile(join(root, 'source.txt'), source)
    const owner = {}, draftKey = { ...key, cwd: root }
    const scope = { cwd: root, sessionPath: null, sessionId: null, selectionRevision: 1 }
    const refs = new NativeTextReferenceStore(owner)
    const { reference } = await refs.prepare(owner, { target: scope, path: 'source.txt' }, guard)
    const snapshots = refs.snapshot(owner, [reference.id], scope, guard)
    const expected = `\0${'\ufffd'.repeat(source.length - 1)}`
    expect(snapshots[0].content).toBe(expected)
    expect(Buffer.byteLength(expected)).toBeGreaterThan(referenceFixtureBytes)
    const store = new NativeDraftStore(root)
    await store.save({ key: draftKey, expectedRevision: 0, text: '', attachmentIds: [], referenceIds: [reference.id] },
      () => ({ attachments: [], references: snapshots }), guard)
    await Promise.all([store.shutdown(), refs.shutdown()])
    const reopened = new NativeDraftStore(root)
    const loaded = (await reopened.load(draftKey, guard)).snapshot!
    expect(loaded.references).toEqual(snapshots)
    const restored = new NativeTextReferenceStore(owner)
    const [receipt] = restored.restore(owner, scope, loaded.references, guard)
    expect(receipt.byteLength).toBe(Buffer.byteLength(expected))
    expect(restored.resolve(owner, [receipt.id], [scope], guard, '')).toContain(expected)
    expect(await fs.readFile(join(root, 'source.txt'))).toEqual(source)
    await Promise.all([reopened.shutdown(), restored.shutdown()])
  })

  it('retains reference content beyond former byte and combined media quotas while validating labels', () => {
    const reference = { name: 'source.txt', path: 'source.txt', content: '\ufffd'.repeat(referenceFixtureBytes) }
    const snapshot = { text: '', attachments: [], references: [reference] }
    expect(Buffer.byteLength(reference.content)).toBe(referenceFixtureBytes * 3)
    expect(() => validateNativeDraftSnapshot(snapshot)).not.toThrow()
    expect(() => validateNativeDraftSnapshot({ ...snapshot, references: [{ ...reference, content: 'a\0b' }] })).not.toThrow()
    expect(() => validateNativeDraftSnapshot({ ...snapshot, references: [{ ...reference, content: `${reference.content}x` }] })).not.toThrow()
    expect(() => validateNativeDraftSnapshot({ ...snapshot, references: Array.from({ length: 40 }, () => reference) })).not.toThrow()
    expect(() => validateNativeDraftSnapshot({ ...snapshot, text: 'a\0b' })).toThrow()
    for (const field of ['name', 'path'] as const) {
      expect(() => validateNativeDraftSnapshot({ ...snapshot, references: [{ ...reference, [field]: 'a\0.txt' }] })).toThrow()
    }
  })

  it('saves and cold-reloads original media beyond former item, blob and combined quotas', async () => {
    // Arbitrary private bytes exercise persistence only; no image codec or SDK.
    const image = { name: '图'.repeat(513) + '.png', mimeType: 'image/png' as const, bytes: new Uint8Array(8 * 1024 * 1024 + 1).fill(37) }
    const reference = { name: 'source.txt', path: 'folder/'.repeat(160) + 'source.txt', content: 'x'.repeat(3 * 1024 * 1024 + 1) }
    const attachments = [image, ...Array.from({ length: 39 }, (_, i) => ({ ...image, name: `small-${i}.png`, bytes: Uint8Array.of(i) }))]
    const references = Array.from({ length: 40 }, (_, i) => ({ ...reference, name: `source-${i}.txt`, content: i < 6 ? reference.content : 'small' }))
    const store = new NativeDraftStore(root)
    const ids = (prefix: string) => Array.from({ length: 40 }, (_, i) => `${prefix}-00000000-0000-4000-8000-${String(i).padStart(12, '0')}`)
    await store.save({ key, expectedRevision: 0, text: 'original draft', attachmentIds: ids('attachment'), referenceIds: ids('reference') },
      () => ({ attachments, references }), guard)
    await store.shutdown()
    const next = new NativeDraftStore(root)
    const loaded = (await next.load(key, guard)).snapshot!
    expect(loaded.text).toBe('original draft')
    expect(loaded.attachments).toHaveLength(40)
    expect(Buffer.from(loaded.attachments[0].bytes).equals(Buffer.from(image.bytes))).toBe(true)
    expect(loaded.references).toEqual(references)
    await next.shutdown()
  })

  it('retains corrupt initial metadata and rejects subsequent overwrites', async () => {
    await fs.mkdir(join(root, 'native-drafts'))
    await fs.writeFile(metadata(), '{broken')
    const store = new NativeDraftStore(root)
    await expect(store.load(key, guard)).rejects.toThrow()
    await expect(store.save(save(), empty, guard)).rejects.toThrow()
    expect(await fs.readFile(metadata(), 'utf8')).toBe('{broken')
    await store.shutdown()
  })

  it('retries a settled journal read failure and recovers after corrupt metadata is repaired', async () => {
    const seed = new NativeDraftStore(root)
    await seed.save(save(), empty, guard)
    await seed.shutdown()
    const original = await fs.readFile(metadata())
    let rejectRead = true
    const files: NativeDraftFileSystem = { ...fs, open: (async (...args: Parameters<typeof fs.open>) => {
      if (args[0] === metadata() && rejectRead) throw new Error('temporary read failure')
      return fs.open(...args)
    }) as typeof fs.open }
    const reader = new NativeDraftStore(root, files)
    await expect(reader.load(key, guard)).rejects.toThrow('temporary read failure')
    rejectRead = false
    await fs.writeFile(metadata(), '{broken')
    await expect(reader.load(key, guard)).rejects.toThrow()
    await expect(reader.save(save(1, 'overwrite'), empty, guard)).rejects.toThrow()
    expect(await fs.readFile(metadata(), 'utf8')).toBe('{broken')
    await fs.writeFile(metadata(), original)
    expect((await reader.load(key, guard)).snapshot?.text).toBe('draft')
    await reader.save(save(1, 'recovered'), empty, guard)
    await reader.shutdown()
  })

  it('isolates a bad blob to its draft and protects it until a successful explicit read', async () => {
    const owner = {}, scope = { cwd: key.cwd, sessionPath: null, sessionId: null, selectionRevision: 1 }
    const attachments = new NativeAttachmentStore(owner)
    const image = attachments.restore(owner, scope, [{ name: 'original.png', mimeType: 'image/png', bytes: makeStaticPng() }], guard)[0]
    const store = new NativeDraftStore(root)
    await store.save({ key, expectedRevision: 0, text: 'with image', attachmentIds: [image.id], referenceIds: [] },
      p => ({ attachments: attachments.snapshot(owner, p.attachmentIds, scope, guard), references: [] }), guard)
    const journal = await fs.readFile(metadata(), 'utf8')
    const blob = JSON.parse(journal).records[0].snapshot.attachments[0].blob.file as string
    const path = join(root, 'native-drafts', blob)
    const original = await fs.readFile(path)
    await fs.writeFile(path, 'damaged')
    await expect(store.load(key, guard)).rejects.toThrow()
    await expect(store.save(save(1, 'overwrite bad source'), empty, guard)).rejects.toThrow()
    await expect(store.clear({ key, expectedRevision: 1 }, guard)).rejects.toThrow()
    expect(await fs.readFile(metadata(), 'utf8')).toBe(journal)
    const other = { ...key, localDraftId: '22222222-2222-4222-8222-222222222222' }
    await store.save({ key: other, expectedRevision: 0, text: 'healthy', attachmentIds: [], referenceIds: [] }, empty, guard)
    expect((await store.load(other, guard)).snapshot?.text).toBe('healthy')
    expect(await fs.readFile(path, 'utf8')).toBe('damaged')
    await fs.writeFile(path, original)
    expect((await store.load(key, guard)).snapshot?.text).toBe('with image')
    await store.save(save(1, 'explicit recovery'), empty, guard)
    await Promise.all([store.shutdown(), attachments.shutdown()])
  })

  it('serializes concurrent CAS writes and refuses old selection/new-input load publication', async () => {
    const store = new NativeDraftStore(root)
    const first = store.save(save(), empty, guard)
    const second = store.save(save(), empty, guard)
    await first
    await expect(second).rejects.toThrow()
    let current = true
    const gate = gated()
    const files: NativeDraftFileSystem = { ...fs, open: (async (...args: Parameters<typeof fs.open>) => {
      const handle = await fs.open(...args)
      if (args[0] === metadata()) { gate.entered(); await gate.wait }
      return handle
    }) as typeof fs.open }
    const reader = new NativeDraftStore(root, files)
    const loading = reader.load(key, () => { if (!current) throw new Error('new draft input') })
    await gate.started
    current = false
    gate.release()
    await expect(loading).rejects.toThrow('new draft input')
    await reader.shutdown()
    expect((await store.load(key, guard)).snapshot?.text).toBe('draft')
    await store.shutdown()
  })

  it('re-reads the actual revision after a settled rename error without locking the store', async () => {
    let after = false
    const rename = vi.fn<typeof fs.rename>().mockImplementation(async (from, to) => {
      if (after) await fs.rename(from, to)
      throw new Error('rename failed')
    })
    const store = new NativeDraftStore(root, { ...fs, rename })
    await expect(store.save(save(), empty, guard)).rejects.toThrow('rename failed')
    expect((await store.load(key, guard)).revision).toBe(0)
    after = true
    await expect(store.save(save(), empty, guard)).rejects.toThrow('rename failed')
    expect((await store.load(key, guard)).revision).toBe(1)
    rename.mockImplementation(fs.rename)
    await expect(store.save(save(1), empty, guard)).resolves.toMatchObject({ revision: 2 })
    await store.shutdown()
  })

  it('checks owner before rename and retains positive publication even when the owner retires afterwards', async () => {
    const seed = new NativeDraftStore(root)
    await seed.save(save(), empty, guard)
    await seed.shutdown()
    let live = true
    let retireAfterRename = false
    const files: NativeDraftFileSystem = { ...fs, rename: async (from, to) => {
      await fs.rename(from, to)
      if (retireAfterRename) live = false
    } }
    const store = new NativeDraftStore(root, files)
    retireAfterRename = true
    await expect(store.save(save(1, 'published'), empty, () => { if (!live) throw new Error('owner retired') })).rejects.toThrow('owner retired')
    // New owner sees the positive disk/cache fact, and old CAS is rejected.
    expect((await store.load(key, guard)).snapshot?.text).toBe('published')
    await expect(store.save(save(1, 'old'), empty, guard)).rejects.toThrow()
    await store.shutdown()
  })

  it('keeps the previous journal when owner retires during staging before rename', async () => {
    const seed = new NativeDraftStore(root)
    await seed.save(save(), empty, guard)
    await seed.shutdown()
    const source = await fs.readFile(metadata(), 'utf8')
    let live = true
    const files: NativeDraftFileSystem = { ...fs, open: (async (...args: Parameters<typeof fs.open>) => {
      const handle = await fs.open(...args)
      if (typeof args[0] === 'string' && args[0].includes('.journal-')) {
        const sync = handle.sync.bind(handle)
        handle.sync = async () => { await sync(); live = false }
      }
      return handle
    }) as typeof fs.open }
    const store = new NativeDraftStore(root, files)
    await expect(store.save(save(1, 'retired'), empty, () => { if (!live) throw new Error('retired') })).rejects.toThrow('retired')
    expect(await fs.readFile(metadata(), 'utf8')).toBe(source)
    expect((await store.load(key, guard)).snapshot?.text).toBe('draft')
    await store.shutdown()
  })

  it('holds original close Promise/handle through shutdown and quarantines an unknown close', async () => {
    const gate = gated()
    let owned: FileHandle | undefined
    const files: NativeDraftFileSystem = { ...fs, open: (async (...args: Parameters<typeof fs.open>) => {
      const handle = await fs.open(...args)
      if (typeof args[0] === 'string' && args[0].includes('.journal-')) {
        owned = handle
        const close = handle.close.bind(handle)
        handle.close = async () => { gate.entered(); await gate.wait; await close(); throw new Error('unknown close') }
      }
      return handle
    }) as typeof fs.open }
    const store = new NativeDraftStore(root, files)
    const saving = store.save(save(), empty, guard)
    await gate.started
    expect(owned).toBeDefined()
    expect(store.hasPending()).toBe(true)
    let stopped = false
    const shutdown = store.shutdown().finally(() => { stopped = true })
    // Attach observers before releasing the actual failing close.
    const saveResult = expect(saving).rejects.toThrow('unknown close')
    const closeResult = expect(shutdown).rejects.toThrow('unknown close')
    expect(stopped).toBe(false)
    gate.release()
    await Promise.all([saveResult, closeResult])
    expect(store.hasPending()).toBe(true)
    await expect(fs.readFile(metadata())).rejects.toMatchObject({ code: 'ENOENT' })
    expect((await fs.readdir(join(root, 'native-drafts'))).some(f => f.includes('.journal-'))).toBe(true)
  })

  it('retains a missing rewind receipt across restarts and recovers only the matching backup into an empty CAS', async () => {
    const session = { ...key, sessionPath: '/sessions/one.jsonl', sessionId: 'one', localDraftId: null }
    const ticket = '22222222-2222-4222-8222-222222222222'
    const otherTicket = '33333333-3333-4333-8333-333333333333'
    const payload = { text: 'rewound text', references: [], attachments: [{ name: 'image.png', mimeType: 'image/png' as const, bytes: makeStaticPng() }] }
    let invocations = 0
    const missing = async () => { invocations++; return undefined }
    const store = new NativeDraftStore(root)
    // No positive receipt and no observed beforeAppend signal.
    const unknown = { ticket, phase: 'unknown', recoveryAvailable: true }
    expect(await store.commitRewind(session, ticket, 0, payload, guard, guard, missing)).toEqual(unknown)
    await store.shutdown()
    const next = new NativeDraftStore(root)
    const manifest = await fs.readFile(metadata(), 'utf8')
    expect(await next.rewindStatus(session, guard)).toEqual(unknown)
    expect((await next.load(session, guard)).snapshot).toBeNull()
    await expect(next.recoverRewind(session, otherTicket, 0, guard)).rejects.toThrow()
    await expect(next.recoverRewind(session, ticket, 1, guard)).rejects.toThrow()
    await expect(next.recoverRewind({ ...session, sessionId: 'other' }, ticket, 0, guard)).rejects.toThrow()
    await expect(next.commitRewind(session, otherTicket, 0, payload, guard, guard, missing)).rejects.toThrow()
    expect(await fs.readFile(metadata(), 'utf8')).toBe(manifest)
    await next.save({ key: session, expectedRevision: 0, text: 'keep me', attachmentIds: [], referenceIds: [] }, empty, guard)
    await expect(next.recoverRewind(session, ticket, 1, guard)).rejects.toThrow()
    expect((await next.load(session, guard)).snapshot?.text).toBe('keep me')
    await next.clear({ key: session, expectedRevision: 1 }, guard)
    expect(await next.rewindStatus(session, guard)).toEqual(unknown)
    const recovered = { ticket, phase: 'recovered', draft: { key: session, revision: 3, present: true } }
    expect(await next.recoverRewind(session, ticket, 2, guard)).toEqual(recovered)
    await expect(next.recoverRewind(session, ticket, 3, guard)).rejects.toThrow()
    await next.shutdown()
    const reopened = new NativeDraftStore(root)
    expect(await reopened.rewindStatus(session, guard)).toEqual(recovered)
    const loaded = await reopened.load(session, guard)
    expect(loaded.snapshot?.text).toBe(payload.text)
    expect(Buffer.from(loaded.snapshot!.attachments[0].bytes)).toEqual(makeStaticPng())
    expect(invocations).toBe(1)
    await reopened.shutdown()
  })

  it('reports a verified rewind as accepted after restart and fails closed if the observed manifest cannot be read', async () => {
    const session = { ...key, sessionPath: '/sessions/one.jsonl', sessionId: 'one', localDraftId: null }
    const ticket = '22222222-2222-4222-8222-222222222222'
    const store = new NativeDraftStore(root)
    const accepted = { ticket, phase: 'accepted', leafId: 'leaf', draft: { key: session, revision: 1, present: true } }
    expect(await store.commitRewind(session, ticket, 0, { ...empty(), text: 'rewound' }, guard, guard, async beforeAppend => {
      beforeAppend()
      return 'leaf'
    })).toEqual(accepted)
    await store.shutdown()
    const next = new NativeDraftStore(root)
    expect(await next.rewindStatus(session, guard)).toEqual(accepted)
    await expect(next.recoverRewind(session, ticket, 1, guard)).rejects.toThrow()
    await next.shutdown()
    const manifest = await fs.readFile(metadata(), 'utf8')
    const unreadable = new NativeDraftStore(root, { ...fs, open: (async (...args: Parameters<typeof fs.open>) => {
      if (args[0] === metadata()) throw Object.assign(new Error('Manifest unavailable'), { code: 'ENOENT' })
      return fs.open(...args)
    }) as typeof fs.open })
    await expect(unreadable.rewindStatus(session, guard)).rejects.toThrow('Manifest unavailable')
    await expect(unreadable.save(save(), empty, guard)).rejects.toThrow('Manifest unavailable')
    expect(await fs.readFile(metadata(), 'utf8')).toBe(manifest)
    await unreadable.shutdown()
  })

  it('drops selection epochs and untrusted snapshot fields from durable draft parameters', () => {
    expect(() => parseNativeDraftParams('drafts.save', raw(save()))).not.toThrow()
    expect(parseNativeDraftParams('drafts.load', raw({ key: { ...key, selectionRevision: 8 } }))).toEqual({ key })
    expect(parseNativeDraftParams('drafts.save', raw({ key, expectedRevision: 0, text: '', attachmentIds: [], referenceIds: [], bytes: 'private' }))).not.toHaveProperty('bytes')
  })
})
