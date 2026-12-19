import * as fs from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { describe, expect, it } from 'vitest'
import { NativeAttachmentStore } from '../../../../src/host/native/media/attachments'
import { NativeAttachmentPreviewService } from '../../../../src/host/native/media/attachment-preview'
import { NativeDraftStore } from '../../../../src/host/native/conversation/draft-store'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { makeStaticPng } from '../../../fixtures/static-png'

const target = { cwd: resolve(tmpdir(), '剪贴板 project'), sessionPath: null, sessionId: null, selectionRevision: 1 }
const key = { cwd: target.cwd, sessionPath: null, sessionId: null, localDraftId: '11111111-1111-4111-8111-111111111111' }
const window = 'a'.repeat(32), nonce = 'b'.repeat(32)
const guard = () => {}
const owned = async () => {}
// Bounded structural JPEG fixture (the native send path preserves the original).
const jpeg = Buffer.from('ffd8ffc0000b080001000101011100ffda0008010100003f0011ff0022ffd9', 'hex')

async function fixture(run: (root: string, directory: string, path: string) => Promise<void>) {
  const root = await fs.realpath(await fs.mkdtemp(join(tmpdir(), 'pion-clipboard-test-')))
  try {
    const directory = join(root, `.pion-clipboard-${window}`)
    await fs.mkdir(directory, { mode: 0o700 })
    await run(root, directory, join(directory, nonce))
  } finally { await fs.rm(root, { recursive: true, force: true }) }
}
function wire(transfer: unknown) {
  return JSON.stringify({ kind: 'request', id: 1, method: 'attachments.importClipboard', params: { target, transfer } })
}
async function transferFor(path: string, mimeType: string) {
  const { dev, ino, size } = await fs.lstat(path, { bigint: true })
  return { nonce, sequence: 1, mimeType, byteLength: Number(size), identity: `${dev}:${ino}` }
}

describe('private clipboard handoff', () => {
  it('accepts transfer metadata only', () => {
    const transfer = { nonce, sequence: 1, mimeType: 'image/png', byteLength: 128, identity: '1:2' }
    expect(parseAgentRequest(wire(transfer)).method).toBe('attachments.importClipboard')
    expect(parseAgentRequest(wire({ ...transfer, byteLength: 8 * 1024 * 1024 + 1 })).method).toBe('attachments.importClipboard')
    for (const candidate of [{ ...transfer, nonce: '../image.png' }, { ...transfer, nonce: 'a'.repeat(31) + '\n' },
      { ...transfer, mimeType: 'image/gif' }, { ...transfer, byteLength: 0 },
      { ...transfer, sequence: 0 }, { ...transfer, identity: '../bad' }]) {
      expect(() => parseAgentRequest(wire(candidate))).toThrow()
    }
  })

  it('preserves PNG/JPEG through private preview, draft reopen, and ordinary send inputs', async () => {
    for (const [mime, bytes] of [['image/png', makeStaticPng()], ['image/jpeg', jpeg]] as const) {
      await fixture(async (root, _, path) => {
        await fs.writeFile(path, bytes, { flag: 'wx', mode: 0o400 })
        const transfer = await transferFor(path, mime)
        const owner = {}, store = new NativeAttachmentStore(owner)
        const params = { target, transfer }
        const receipt = await store.importClipboard(owner, params, root, window, guard, owned)
        expect(Object.keys(receipt.attachment).sort()).toEqual(['byteLength', 'height', 'id', 'mimeType', 'name', 'width'])
        expect(receipt.attachment).toMatchObject({ byteLength: bytes.length, mimeType: mime })
        expect(() => store.importClipboard(owner, params, root, window, guard, owned)).toThrow()
        expect(() => store.resolve({}, [receipt.attachment.id], [target], guard)).toThrow()
        await fs.unlink(path) // Guardian-side cleanup; subsequent consumers use the private snapshot.
        const thumbnail = makeStaticPng(2, 1)
        const preview = new NativeAttachmentPreviewService(owner,
          (scope, id, check) => store.snapshot(owner, [id], scope, check)[0], undefined, {
            async encode(client, source, check) {
              check()
              expect(client).toBe(owner)
              expect(Buffer.from(source)).toEqual(bytes)
              return thumbnail
            },
            retire() {}, async shutdown() {}
          })
        const id = receipt.attachment.id
        await expect(preview.preview(owner, { target, id }, guard)).resolves.toEqual({ target, id,
          thumbnail: { mimeType: 'image/png', width: 2, height: 1, data: thumbnail.toString('base64') } })
        await preview.shutdown()
        const draft = new NativeDraftStore(root)
        await draft.save({ key, expectedRevision: 0, text: '', attachmentIds: [receipt.attachment.id], referenceIds: [] },
          p => ({ attachments: store.snapshot(owner, p.attachmentIds, target, guard), references: [] }), guard)
        await Promise.all([draft.shutdown(), store.shutdown()])
        const reopened = new NativeDraftStore(root), nextOwner = {}, next = new NativeAttachmentStore(nextOwner)
        const snapshots = (await reopened.load(key, guard)).snapshot!.attachments
        const [restored] = next.restore(nextOwner, target, snapshots, guard)
        expect(restored.id).not.toBe(receipt.attachment.id)
        expect(next.resolve(nextOwner, [restored.id], [target], guard)).toEqual([{ type: 'image', mimeType: mime, data: bytes.toString('base64') }])
        await Promise.all([reopened.shutdown(), next.shutdown()])
      })
    }
  })

  it('reads through the original window namespace and leaves file cleanup to its owner', async () => {
    await fixture(async (root, directory, path) => {
      const bytes = makeStaticPng(), external = join(root, 'untouched.png')
      await fs.writeFile(external, bytes, { flag: 'wx', mode: 0o400 })
      const owner = {}, store = new NativeAttachmentStore(owner)
      const run = (transfer: unknown, namespace = window, selection = guard, profile = owned) =>
        store.importClipboard(owner, { target, transfer }, root, namespace, selection, profile)
      await fs.link(external, path)
      const linked = await transferFor(path, 'image/png')
      await expect(run(linked)).resolves.toMatchObject({ attachment: { byteLength: bytes.length } })
      await fs.unlink(path)
      if (process.platform !== 'win32') { // Windows symlink creation can require a privileged account.
        await fs.symlink(external, path)
        await expect(run({ ...linked, sequence: 2 })).resolves.toMatchObject({ attachment: { byteLength: bytes.length } })
        await fs.unlink(path)
      }
      await fs.writeFile(path, bytes, { flag: 'wx', mode: 0o400 })
      const transfer = await transferFor(path, 'image/png')
      await expect(run({ ...transfer, sequence: 3 }, 'c'.repeat(32))).rejects.toThrow()
      await expect(run({ ...transfer, sequence: 4 }, window, guard, async () => { throw new Error('profile retired') })).rejects.toThrow()
      expect(() => run({ ...transfer, sequence: 4 })).toThrow()
      let current = true
      await expect(run({ ...transfer, sequence: 6 }, window, () => { if (!current) throw new Error('stale') }, async () => { current = false })).rejects.toThrow()
      expect(await fs.readdir(directory)).toEqual([nonce]) // Node never unlinks a transfer or an alias.
      expect(await fs.readFile(external)).toEqual(bytes)
      await store.shutdown()
    })
  })
})
