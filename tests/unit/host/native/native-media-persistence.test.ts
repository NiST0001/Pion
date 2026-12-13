import { describe, expect, it, vi } from 'vitest'
import { projectNativeQueueEdit } from '../../../../src/shared/desktop-protocol/native-queue'
import { NATIVE_ATTACHMENT_PREVIEW_LIMITS, parseNativeAttachmentPreviewParams } from '../../../../src/shared/desktop-protocol/native-attachment-preview'
import { createNativeSessionRewind } from '../../../../src/host/native/business/session-rewind'

const id = (i: number) => `attachment-00000000-0000-4000-8000-${String(i).padStart(12, '0')}`

describe('media persistence quota removal', () => {
  it('projects every retained queue attachment with original metadata and unique IDs', () => {
    const attachments = Array.from({ length: 40 }, (_, i) => ({ id: id(i), mimeType: 'image/png',
      byteLength: 32 * 1024 * 1024, width: 8192, height: 8192 }))
    expect(projectNativeQueueEdit({ text: 'original', attachments })).toEqual({ text: 'original', attachments })
    expect(() => projectNativeQueueEdit({ text: '', attachments: [attachments[0], attachments[0]] })).toThrow()
    expect(() => projectNativeQueueEdit({ text: '', attachments: [{ ...attachments[0], byteLength: 1.5 }] })).toThrow()
  })

  it('parses preview requests using the actual G1 frame', () => {
    const target = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }
    const legal = JSON.stringify({ target, id: id(0) }) + ' '.repeat(40 * 1024)
    expect(parseNativeAttachmentPreviewParams(legal)).toEqual({ target, id: id(0) })
    expect(() => parseNativeAttachmentPreviewParams(legal + ' '.repeat(1024 * 1024))).toThrow()
    expect(NATIVE_ATTACHMENT_PREVIEW_LIMITS.sourceBytes).toBe(0xffff_ffff)
  })

  it('prepares rewind media above old item and byte quotas without canonicalizing producer base64', async () => {
    type Ports = Parameters<typeof createNativeSessionRewind>[0]
    const guard = () => {}
    const target = { cwd: '/project', sessionPath: '/sessions/current.jsonl', sessionId: 'session', selectionRevision: 1 }
    const selection = { connection: {}, selection: {}, ownerId: 1, target, selectionEpoch: 1, assertCurrent: guard }
    const bytes = Buffer.alloc(8 * 1024 * 1024 + 1, 42)
    const images = [{ type: 'image' as const, mimeType: 'image/png' as const, data: bytes.toString('base64') + '\n' },
      ...Array.from({ length: 39 }, () => ({ type: 'image' as const, mimeType: 'image/png' as const, data: 'Kg==' }))]
    const content = { text: 'original draft', images, digest: 'digest', parentId: 'parent' }
    const commitRewind = vi.fn<Ports['store']['commitRewind']>(async (_key, ticket) => ({ phase: 'pre-mutation-rejected', ticket }))
    const ports: Ports = {
      assertOwner: guard,
      bridge: { captureNativeRewindIntent: () => ({ assertIdle: guard,
        prepareRevert: async () => content, commitRevert: async () => { throw new Error('unexpected commit') } }) },
      conversation: { withExternalMutation: async (_target, operation) => operation(guard) },
      store: { checkRewindEmpty: async () => {}, rewindStatus: async () => ({ phase: 'none' }),
        commitRewind, recoverRewind: async () => { throw new Error('unexpected recovery') } },
      selection: () => selection, captureDraft: () => guard, assertMedia: guard
    }
    const context = { ownerId: 1, target, intentRevision: 1, assertCurrent: guard }
    const rewind = createNativeSessionRewind(ports)
    const result = await rewind.execute('revert.prepare', {
      entryId: 'user-entry', expectedLeafId: 'leaf', expectedDraftRevision: 0, selectionEpoch: 1, selectionIntent: 1
    }, context, guard)
    expect(result.phase).toBe('prepared')
    if (result.phase !== 'prepared') throw new Error('missing ticket')
    await rewind.execute('revert.commit', { ticket: result.ticket }, context, guard)
    const snapshot = commitRewind.mock.calls[0][3]
    expect(snapshot.text).toBe(content.text)
    expect(snapshot.attachments).toHaveLength(40)
    expect(Buffer.from(snapshot.attachments[0].bytes).equals(bytes)).toBe(true)
    expect(snapshot.attachments[39].bytes).toEqual(Buffer.from([42]))
  })
})
