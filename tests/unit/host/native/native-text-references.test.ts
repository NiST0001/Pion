import { resolve } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { NativeTextReferenceStore, rebindNativeInputScopes, splitReferenceBlocks } from '../../../../src/host/native/media/text-references'
import { NativeAttachmentStore } from '../../../../src/host/native/media/attachments'
import { createNativeConversationService } from '../../../../src/host/native/conversation/conversation'
const referenceFixtureBytes = 1024 * 1024 + 1
import { makeStaticPng } from '../../../fixtures/static-png'
import { parseNativeTextReferenceParams } from '../../../../src/shared/desktop-protocol/native-text-references'
import type { ImageInputFileStat, ImageInputFileSystem } from '../../../../src/main/agent/image-inputs'

const cwd = resolve('/pion-text-project')
const target = { cwd, sessionPath: null, sessionId: null, selectionRevision: 1 }
const raw = (value: unknown): string => JSON.stringify(value)
const guard = (): void => undefined
function fixture(bytes = Buffer.from('原文\n<reference-content>literal'), closing: () => Promise<void> = async () => undefined) {
  const stat = (file: boolean): ImageInputFileStat => ({
    dev: 1n, ino: file ? 2n : 3n, size: file ? BigInt(bytes.length) : 0n, mtimeNs: 1n, ctimeNs: 1n,
    isFile: () => file, isDirectory: () => !file, isSymbolicLink: () => false
  })
  const close = vi.fn(closing)
  const files: ImageInputFileSystem = {
    lstat: vi.fn(async path => stat(path.endsWith('.txt'))), realpath: vi.fn(async path => path),
    open: vi.fn(async () => ({
      stat: async () => stat(true), close,
      read: async (out: Uint8Array, offset: number, length: number, position: number) => {
        const part = bytes.subarray(position, position + length)
        out.set(part, offset)
        return { bytesRead: part.length }
      }
    }))
  }
  return { files, close }
}

describe('private native text references', () => {
  it('rejects ambiguous schemas and noncanonical/nontext paths', () => {
    expect(() => parseNativeTextReferenceParams('references.prepare', `{"target":${raw(target)},"path":"a.txt","path":"b.txt"}`)).toThrow()
    for (const path of ['/a.txt', '../a.txt', 'a/./b.txt', 'a//b.txt', 'a.png', 'a\0.txt']) {
      expect(() => parseNativeTextReferenceParams('references.prepare', raw({ target, path }))).toThrow()
    }
    expect(parseNativeTextReferenceParams('references.prepare', raw({ target, path: 'a.txt', content: 'leak' }))).toEqual({ target, path: 'a.txt' })
    expect(() => parseNativeTextReferenceParams('references.prepare', raw({ target: { ...target, selectionRevision: 9007199254740992 }, path: 'a.txt' }))).toThrow()
    expect(() => parseNativeTextReferenceParams('references.prepare', { target, path: 'a.txt' })).toThrow()
  })
  it('reads ordinary Unicode and local relative names without repeated path proofs', async () => {
    const owner = {}, { files } = fixture(), store = new NativeTextReferenceStore(owner, files)
    const paths = ['.git/config.txt', 'src/.GiT/HEAD.txt', 'src/.GIT/a.md', 'a\u0085.txt', 'a\u202e.txt', 'a\ufffd.txt', 'a\\b.txt', 'https:x.txt']
    for (const path of paths) {
      await expect(store.prepare(owner, { target, path }, guard)).resolves.toHaveProperty('reference')
    }
    expect(files.lstat).not.toHaveBeenCalled()
    expect(files.realpath).toHaveBeenCalledTimes(paths.length)
    expect(files.open).toHaveBeenCalledTimes(paths.length)
    await store.shutdown()
  })
  it('restores replacement-decoded snapshots and NUL content without extra byte quotas', async () => {
    const owner = {}, bytes = Buffer.alloc(referenceFixtureBytes, 0xff)
    const store = new NativeTextReferenceStore(owner, fixture(bytes).files)
    const { reference } = await store.prepare(owner, { target, path: 'replacement.txt' }, guard)
    expect(reference.byteLength).toBe(bytes.length)
    const [snapshot] = store.snapshot(owner, [reference.id], target, guard)
    expect(snapshot.content).toBe('\ufffd'.repeat(bytes.length))
    expect(Buffer.byteLength(snapshot.content)).toBe(bytes.length * 3)
    const [restored] = store.restore(owner, target, [snapshot], guard)
    expect(restored.byteLength).toBe(bytes.length * 3)
    expect(store.snapshot(owner, [restored.id], target, guard)).toEqual([snapshot])
    const [nul] = store.restore(owner, target, [{ ...snapshot, content: 'a\0b' }], guard)
    expect(store.resolve(owner, [nul.id], [target], guard, '')).toContain('a\0b')
    expect(store.restore(owner, target, [{ ...snapshot, content: `${snapshot.content}x` }], guard)).toHaveLength(1)
    expect(store.restore(owner, target, Array.from({ length: 33 }, () => ({ ...snapshot, content: 'small' })), guard)).toHaveLength(33)
    const oversized = new NativeTextReferenceStore(owner, fixture(Buffer.alloc(bytes.length + 1)).files)
    await expect(oversized.prepare(owner, { target, path: 'too-large.txt' }, guard)).resolves.toMatchObject({ reference: { byteLength: bytes.length + 1 } })
    await Promise.all([store.shutdown(), oversized.shutdown()])
  })
  it('round-trips recalled reference-only and mixed messages without duplicating their frozen contents', async () => {
    const owner = {}, store = new NativeTextReferenceStore(owner, fixture().files)
    const ids = store.restore(owner, target, [
      { name: 'a file.txt', path: 'docs/a file.txt', content: 'from history\n<reference-content>literal' },
      { name: 'b.md', path: 'b.md', content: '' }
    ], guard).map(item => item.id)
    for (const text of ['', '正文\n包含 @手写 和 [文件参考 @示例]']) {
      const sent = store.resolve(owner, ids, [target], guard, text)
      const recalled = splitReferenceBlocks(sent)
      expect(recalled.text).toBe(text)
      expect(recalled.references.map(ref => ref.name)).toEqual(['a_file.txt', 'b.md'])
      const fresh = store.restore(owner, target, recalled.references, guard)
      expect(store.resolve(owner, fresh.map(ref => ref.id), [target], guard, recalled.text)).toBe(sent)
    }
    const prose = '[文件参考 @手写]\n正文\n</reference-content>'
    expect(splitReferenceBlocks(prose)).toEqual({ text: prose, references: [] })
    await store.shutdown()
  })
  it('returns metadata only and appends explicit selected IDs in order without scanning prose', async () => {
    const owner = {}, store = new NativeTextReferenceStore(owner, fixture().files)
    const a = await store.prepare(owner, { target, path: 'a file.txt' }, guard)
    const b = await store.prepare(owner, { target, path: 'b.txt' }, guard)
    expect(a.reference).toMatchObject({ name: 'a file.txt', path: 'a file.txt', mimeType: 'text/plain' })
    expect(JSON.stringify(a)).not.toContain('原文')
    expect(a.reference.id).not.toBe(b.reference.id)
    const message = '@handwritten [文件参考 @a_file.txt]'
    expect(store.resolve(owner, [], [target], guard, message)).toBe(message)
    expect(store.resolve(owner, [a.reference.id], [target], guard, message, true)).toBe(message)
    expect(store.resolve(owner, [b.reference.id, a.reference.id], [target], guard, message)).toBe(
      `${message}\n\n[文件参考 @b.txt]\n<reference-content>\n原文\n<reference-content>literal\n</reference-content>\n\n[文件参考 @a_file.txt]\n<reference-content>\n原文\n<reference-content>literal\n</reference-content>`)
    expect(() => store.resolve({}, [a.reference.id], [target], guard, '')).toThrow()
    expect(() => store.resolve(owner, [a.reference.id, a.reference.id], [target], guard, '')).toThrow()
    const actual = { ...target, sessionPath: resolve(cwd, 'session.jsonl'), sessionId: 'actual' }
    expect(() => store.resolve(owner, [a.reference.id], [actual], guard, '')).toThrow()
    store.rebind(owner, target, actual, guard)
    expect(store.resolve(owner, [a.reference.id], [actual], guard, '')).toContain('@a_file.txt')
    store.consume(owner, [a.reference.id], guard)
    expect(() => store.resolve(owner, [a.reference.id], [actual], guard, '')).toThrow()
    expect(store.resolve(owner, [b.reference.id], [actual], guard, '')).toContain('@b.txt')
    store.release(owner, { target: actual, ids: [b.reference.id] }, guard)
    await store.shutdown()
  })
  it.each([true, false])('first Send moves only its own media (includes media: %s)', async withMedia => {
    const owner = {}, { files } = fixture()
    const references = new NativeTextReferenceStore(owner, files), attachments = new NativeAttachmentStore(owner, files)
    const actual = { ...target, sessionPath: resolve(cwd, 'allocated.jsonl'), sessionId: 'allocated' }
    const image = { type: 'image' as const, mimeType: 'image/png', data: makeStaticPng().toString('base64') }
    const parked = { ...target, selectionRevision: 2 }
    const [photo] = attachments.importImages(owner, target, 'draft-photo', [image], guard)
    const [parkedPhoto] = attachments.importImages(owner, parked, 'parked-photo', [image], guard)
    const { reference } = await references.prepare(owner, { target, path: 'selected.txt' }, guard)
    const { reference: parkedReference } = await references.prepare(owner, { target: parked, path: 'parked.txt' }, guard)
    const state = { sessionId: actual.sessionId, sessionFile: actual.sessionPath,
      messageCount: 0, pendingMessageCount: 0, isStreaming: false, isCompacting: false,
      liveState: { backendId: 'backend', cwd, sessionPath: actual.sessionPath, revision: 1, events: [] } }
    const assertScope = (photoId: string, referenceId: string, scope: typeof target | typeof actual) => {
      const other = scope === actual ? target : actual
      expect(attachments.resolve(owner, [photoId], [scope], guard)).toEqual([image])
      expect(() => attachments.resolve(owner, [photoId], [other], guard)).toThrow()
      expect(references.resolve(owner, [referenceId], [scope], guard, '')).toContain('<reference-content>')
      expect(() => references.resolve(owner, [referenceId], [other], guard, '')).toThrow()
    }
    const service = createNativeConversationService({ assertCurrent: guard,
      invoke: async method => {
        if (method === 'project.trust.get') return { decision: 'trusted' }
        if (method === 'session.state') return state
        if (method === 'agent.send') assertScope(photo.id, reference.id, withMedia ? actual : target)
      },
      prepare: async () => state, validateTarget: async () => {},
      resolveAttachments: (ids, logical, allocated, check, checkOnly) => attachments.resolve(owner, ids, [logical, allocated], check, checkOnly),
      resolveReferences: (ids, logical, allocated, check, message, checkOnly) => references.resolve(owner, ids, [logical, allocated], check, message, checkOnly),
      preparedTarget: (logical, allocated, check, ids) => rebindNativeInputScopes(attachments, references, owner, logical, allocated, check, ids),
      attachmentsAccepted: (ids, allocated) => { attachments.release(owner, { target: allocated, ids }, guard) },
      consumeReferences: ids => references.consume(owner, ids, guard) })
    await service.request('conversation.select', raw({ target }))
    expect(await service.request('conversation.send', raw({ target, message: 'first message', kind: 'send', mode: 'build',
      ...(withMedia ? { attachmentIds: [photo.id], referenceIds: [reference.id] } : {}) }))).toMatchObject({ phase: 'accepted', target: actual })
    assertScope(parkedPhoto.id, parkedReference.id, parked)
    if (withMedia) {
      expect(() => attachments.resolve(owner, [photo.id], [actual], guard)).toThrow()
      expect(() => references.resolve(owner, [reference.id], [actual], guard, '')).toThrow()
    } else assertScope(photo.id, reference.id, target)
    await references.shutdown(); await attachments.shutdown()
  })
  it.each(['send', 'queue'] as const)('rolls back original null-draft photos when text rebind fails before %s', async kind => {
    const owner = {}, { files } = fixture()
    const references = new NativeTextReferenceStore(owner, files)
    const attachments = new NativeAttachmentStore(owner, files)
    const image = { type: 'image' as const, mimeType: 'image/png', data: makeStaticPng().toString('base64') }
    const [photo] = attachments.importImages(owner, target, 'draft-photo', [image], guard)
    const actual = { ...target, sessionPath: resolve(cwd, 'allocated.jsonl'), sessionId: 'allocated' }
    const [existingPhoto] = attachments.importImages(owner, actual, 'existing-photo', [image], guard)
    const selected = await references.prepare(owner, { target, path: 'selected.txt' }, guard)
    vi.spyOn(references, 'rebindWithRollback').mockImplementationOnce(() => { throw new Error('reference transaction failed') })
    const state = { sessionId: actual.sessionId, sessionFile: actual.sessionPath,
      messageCount: 0, pendingMessageCount: 0, isStreaming: false, isCompacting: false,
      liveState: { backendId: 'backend', cwd, sessionPath: actual.sessionPath, revision: 1, events: [] } }
    const invoke = vi.fn(async (method: string) => {
      if (method === 'project.trust.get') return { decision: 'trusted' }
      if (method === 'session.state') return state
      return undefined
    })
    const accepted = vi.fn(), consumed = vi.fn()
    const service = createNativeConversationService({ invoke, assertCurrent: guard,
      prepare: async () => state, validateTarget: async () => {},
      resolveReferences: (ids, logical, allocated, check, message, checkOnly) => references.resolve(owner, ids, [logical, allocated], check, message, checkOnly),
      resolveAttachments: (ids, logical, allocated, check, checkOnly) => attachments.resolve(owner, ids, [logical, allocated], check, checkOnly),
      preparedTarget: (logical, allocated, check, ids) => rebindNativeInputScopes(attachments, references, owner, logical, allocated, check, ids),
      attachmentsAccepted: accepted, consumeReferences: consumed })
    await service.request('conversation.select', raw({ target }))
    const reads = vi.mocked(files.open).mock.calls.length
    expect(await service.request('conversation.send', raw({ target, message: 'original draft', kind, mode: 'build',
      attachmentIds: [photo.id], referenceIds: [selected.reference.id] }))).toMatchObject({ phase: 'not-sent', target })
    expect(invoke.mock.calls.some(([method]) => method === 'agent.send' || method === 'agent.queue')).toBe(false)
    expect(accepted).not.toHaveBeenCalled(); expect(consumed).not.toHaveBeenCalled()
    expect(attachments.resolve(owner, [photo.id], [target], guard)).toEqual([image])
    expect(() => attachments.resolve(owner, [photo.id], [actual], guard)).toThrow()
    expect(attachments.resolve(owner, [existingPhoto.id], [actual], guard)).toEqual([image])
    expect(references.resolve(owner, [selected.reference.id], [target], guard, '')).toContain('@selected.txt')
    expect(files.open).toHaveBeenCalledTimes(reads)
    await references.shutdown(); await attachments.shutdown()
  })
  it('undoes both stores on a final guard failure without invoking guards or IO during rollback', async () => {
    const owner = {}, { files } = fixture()
    const references = new NativeTextReferenceStore(owner, files), attachments = new NativeAttachmentStore(owner, files)
    const selected = await references.prepare(owner, { target, path: 'selected.txt' }, guard)
    const image = { type: 'image' as const, mimeType: 'image/png', data: makeStaticPng().toString('base64') }
    const [photo] = attachments.importImages(owner, target, 'draft', [image], guard)
    const actual = { ...target, sessionPath: resolve(cwd, 'allocated.jsonl'), sessionId: 'allocated' }
    const [boundPhoto] = attachments.importImages(owner, actual, 'bound', [image], guard)
    const { reference: boundReference } = await references.prepare(owner, { target: actual, path: 'bound.txt' }, guard)
    let checks = 0
    const check = vi.fn(() => { if (++checks === 5) throw new Error('retired') })
    expect(() => rebindNativeInputScopes(attachments, references, owner, target, actual, check, {
      attachmentIds: [boundPhoto.id, photo.id], referenceIds: [selected.reference.id, boundReference.id]
    })).toThrow('retired')
    expect(check).toHaveBeenCalledTimes(5)
    expect(attachments.resolve(owner, [photo.id], [target], guard)).toEqual([image])
    expect(references.resolve(owner, [selected.reference.id], [target], guard, '')).toContain('@selected.txt')
    expect(attachments.resolve(owner, [boundPhoto.id], [actual], guard)).toEqual([image])
    expect(references.resolve(owner, [boundReference.id], [actual], guard, '')).toContain('@bound.txt')
    expect(files.open).toHaveBeenCalledTimes(2)
    await references.shutdown(); await attachments.shutdown()
  })
  it.each(['selected.txt', 'linked-parent/selected.txt'])('reads resolved %s while retaining the selected project-relative reference', async path => {
    const owner = {}, source = resolve('/ordinary-source/actual.txt'), selected = resolve(cwd, path)
    const { files, close } = fixture()
    files.realpath = vi.fn(async name => name === selected ? source : name)
    const store = new NativeTextReferenceStore(owner, files)
    const { reference } = await store.prepare(owner, { target, path }, guard)
    expect(reference).toMatchObject({ name: 'selected.txt', path })
    expect(vi.mocked(files.open).mock.calls[0][0]).toBe(source)
    expect(store.snapshot(owner, [reference.id], target, guard)[0]).toMatchObject({ path, content: '原文\n<reference-content>literal' })
    expect(close).toHaveBeenCalledOnce()
    await store.shutdown()
  })
  it('resolves the selected source once and closes its original FD', async () => {
    const owner = {}, { files, close } = fixture()
    let resolutions = 0
    files.realpath = vi.fn(async () => ++resolutions > 1 ? resolve(cwd, 'other.txt') : resolve(cwd, 'original.txt'))
    const store = new NativeTextReferenceStore(owner, files)
    await expect(store.prepare(owner, { target, path: 'selected.txt' }, guard)).resolves.toHaveProperty('reference')
    expect(resolutions).toBe(1)
    expect(close).toHaveBeenCalledOnce()
    await store.shutdown()
  })
  it.each([Buffer.from([0xc3, 0x28]), Buffer.from('a\0b'), Buffer.from([0xef, 0xbb, 0xbf, 0x61])])('decodes ordinary text like File.text and preserves it through draft restore (%j)', async bytes => {
    const owner = {}, { files } = fixture(bytes), store = new NativeTextReferenceStore(owner, files)
    const { reference } = await store.prepare(owner, { target, path: 'a.txt' }, guard)
    const snapshots = store.snapshot(owner, [reference.id], target, guard)
    expect(snapshots[0].content).toBe(await new Blob([Uint8Array.from(bytes)]).text())
    const restored = store.restore(owner, target, snapshots, guard)
    expect(store.snapshot(owner, [restored[0].id], target, guard)).toEqual(snapshots)
    await store.shutdown()
  })
  it('accepts inputs beyond the former cap without repeated path stamp proofs', async () => {
    for (const bytes of [Buffer.alloc(1024 * 1024 + 1)]) {
      const owner = {}, { files } = fixture(bytes)
      const store = new NativeTextReferenceStore(owner, files)
      await expect(store.prepare(owner, { target, path: 'a.txt' }, guard)).resolves.toHaveProperty('reference')
      await store.shutdown()
    }
    const owner = {}, { files, close } = fixture()
    const original = files.lstat
    let count = 0
    files.lstat = async path => {
      const stat = await original(path)
      return path.endsWith('.txt') && ++count > 1 ? { ...stat, ctimeNs: 2n } : stat
    }
    const store = new NativeTextReferenceStore(owner, files)
    await expect(store.prepare(owner, { target, path: 'a.txt' }, guard)).resolves.toHaveProperty('reference')
    expect(count).toBe(0)
    expect(close).toHaveBeenCalledOnce()
    await store.shutdown()
  })
  it('keeps real close pending and ends returned close errors locally', async () => {
    let finish!: () => void, entered!: () => void
    const gate = new Promise<void>(done => { finish = done })
    const ready = new Promise<void>(done => { entered = done })
    let active = true
    const owner = {}, { files, close } = fixture(undefined, async () => { entered(); await gate })
    const store = new NativeTextReferenceStore(owner, files)
    const preparing = store.prepare(owner, { target, path: 'a.txt' }, () => { if (!active) throw new Error('stale') })
    const rejection = expect(preparing).rejects.toThrow()
    await ready
    expect(store.hasPending(target)).toBe(true)
    expect(store.hasPending({ ...target, sessionPath: '/other.jsonl', sessionId: 'other' })).toBe(false)
    active = false
    finish()
    await rejection
    expect(close).toHaveBeenCalledOnce()
    await store.shutdown()
    const broken = new NativeTextReferenceStore(owner, fixture(undefined, async () => { throw new Error('unknown') }).files)
    await expect(broken.prepare(owner, { target, path: 'a.txt' }, guard)).rejects.toThrow('preparation rejected')
    expect(broken.hasPending(target)).toBe(false)
    await expect(broken.shutdown()).resolves.toBeUndefined()
  })
})
