import * as fs from 'node:fs/promises'
import type { FileHandle } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { NativeDraftStore, type NativeDraftFileSystem } from '../../../../src/host/native/conversation/draft-store'
import { NativeAttachmentStore } from '../../../../src/host/native/media/attachments'
import { NativeTextReferenceStore } from '../../../../src/host/native/media/text-references'
import { parseNativeDraftParams, type NativeDraftKey } from '../../../../src/shared/desktop-protocol/native-drafts'
import { makeStaticPng } from '../../../fixtures/static-png'

let root: string
beforeEach(async () => { root = await fs.mkdtemp(join(tmpdir(), 'pion-drafts-')) })
afterEach(async () => { await fs.rm(root, { recursive: true, force: true }) })
const key: NativeDraftKey = { cwd: '/project', sessionPath: null, sessionId: null, localDraftId: '11111111-1111-4111-8111-111111111111' }
const guard = (): void => undefined
const raw = (value: unknown): string => JSON.stringify(value)
const save = (expectedRevision = 0, text = 'draft'): string => raw({ key, expectedRevision, text, attachmentIds: [], referenceIds: [] })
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
  it('reads missing data without writes, restores stable UUIDs and keeps CAS tombstones across restart', async () => {
    const store = new NativeDraftStore(root)
    expect((await store.load(key, guard)).snapshot).toBeNull()
    await expect(fs.readFile(metadata())).rejects.toMatchObject({ code: 'ENOENT' })
    await store.save(save(), empty, guard)
    await store.shutdown()
    const next = new NativeDraftStore(root)
    expect(await next.list(guard)).toEqual([{ key, revision: 1, present: true }])
    expect((await next.load(key, guard)).snapshot?.text).toBe('draft')
    await next.clear(raw({ key, expectedRevision: 1 }), guard)
    await next.shutdown()
    const third = new NativeDraftStore(root)
    expect(await third.load(key, guard)).toEqual({ key, revision: 2, present: false, snapshot: null })
    await expect(third.save(save(), empty, guard)).rejects.toThrow()
    await third.save(save(2, 'new'), empty, guard)
    await third.shutdown()
  })

  it('persists original image/reference snapshots, restores fresh IDs and never reopens source files', async () => {
    const owner = {}, scope = { cwd: key.cwd, sessionPath: null, sessionId: null, selectionRevision: 7 }
    const attachments = new NativeAttachmentStore(owner)
    const references = new NativeTextReferenceStore(owner)
    const image = attachments.restore(owner, scope, [{ name: 'original.png', mimeType: 'image/png', bytes: makeStaticPng() }], guard)[0]
    const ref = references.restore(owner, scope, [{ name: 'gone.txt', path: 'gone.txt', content: 'frozen private reference' }], guard)[0]
    const store = new NativeDraftStore(root)
    await store.save(raw({ key, expectedRevision: 0, text: 'with inputs', attachmentIds: [image.id], referenceIds: [ref.id] }), p => ({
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

  it('retains corrupt initial metadata and rejects subsequent overwrites', async () => {
    await fs.mkdir(join(root, 'native-drafts'))
    await fs.writeFile(metadata(), '{broken')
    const store = new NativeDraftStore(root)
    await expect(store.load(key, guard)).rejects.toThrow()
    await expect(store.save(save(), empty, guard)).rejects.toThrow()
    expect(await fs.readFile(metadata(), 'utf8')).toBe('{broken')
    await store.shutdown()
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

  it('rejects selection epochs as durable keys and rejects untrusted snapshot payloads on G1', () => {
    expect(() => parseNativeDraftParams('drafts.save', save())).not.toThrow()
    expect(() => parseNativeDraftParams('drafts.load', raw({ key: { ...key, selectionRevision: 8 } }))).toThrow()
    expect(() => parseNativeDraftParams('drafts.save', raw({ key, expectedRevision: 0, text: '', attachmentIds: [], referenceIds: [], bytes: 'private' }))).toThrow()
  })
})
