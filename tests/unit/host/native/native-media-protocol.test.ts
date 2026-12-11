import { describe, expect, it } from 'vitest'
import { parseNativeAttachmentParams, validateNativeAttachmentIds } from '../../../../src/shared/desktop-protocol/native-attachments'
import { parseNativeTextReferenceParams, validateNativeTextReferenceIds } from '../../../../src/shared/desktop-protocol/native-text-references'
import { parseNativeConversationParams } from '../../../../src/shared/desktop-protocol/native-conversation'
import { parseNativeDraftParams } from '../../../../src/shared/desktop-protocol/native-drafts'

const target = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }
const ids = (prefix: string, count: number): string[] => Array.from({ length: count }, (_, index) =>
  `${prefix}-00000000-0000-4000-8000-${index.toString(16).padStart(12, '0')}`)
const attachmentIds = ids('attachment', 800)
const referenceIds = ids('reference', 800)

describe('native media protocol without per-draft software quotas', () => {
  it('accepts ordered ID lists beyond 32 items and the former 32 KiB parser budget', () => {
    expect(validateNativeAttachmentIds(attachmentIds)).toEqual(attachmentIds)
    expect(validateNativeTextReferenceIds(referenceIds)).toEqual(referenceIds)
    expect(parseNativeAttachmentParams('attachments.release', JSON.stringify({ target, ids: attachmentIds })).ids).toEqual(attachmentIds)
    expect(parseNativeTextReferenceParams('references.release', JSON.stringify({ target, ids: referenceIds })).ids).toEqual(referenceIds)
  })

  it('keeps ID format and uniqueness checks', () => {
    for (const [validate, list] of [[validateNativeAttachmentIds, attachmentIds], [validateNativeTextReferenceIds, referenceIds]] as const) {
      expect(() => validate([...list, list[0]])).toThrow()
      expect(() => validate(['invalid'])).toThrow()
      expect(() => validate(null)).toThrow()
    }
  })

  it('carries the same lists through send and draft-save parsers', () => {
    const send = { target, message: 'hello', kind: 'send', mode: 'build', attachmentIds, referenceIds }
    expect(parseNativeConversationParams('conversation.send', JSON.stringify(send)).attachmentIds).toEqual(attachmentIds)
    const save = { key: { cwd: target.cwd, sessionPath: null, sessionId: null,
      localDraftId: '00000000-0000-4000-8000-000000000001' }, expectedRevision: 0, text: 'hello', attachmentIds, referenceIds }
    expect(parseNativeDraftParams('drafts.save', JSON.stringify(save)).referenceIds).toEqual(referenceIds)
  })

  it('accepts clipboard byte-length metadata above 8 MiB without allocating image bytes', () => {
    const transfer = { nonce: 'a'.repeat(32), sequence: 1, mimeType: 'image/png', byteLength: 32 * 1024 * 1024, identity: '1:2' }
    expect(parseNativeAttachmentParams('attachments.importClipboard', JSON.stringify({ target, transfer })).transfer.byteLength).toBe(transfer.byteLength)
    for (const byteLength of [0, -1, 1.5, Number.MAX_SAFE_INTEGER + 1]) {
      expect(() => parseNativeAttachmentParams('attachments.importClipboard', JSON.stringify({ target, transfer: { ...transfer, byteLength } }))).toThrow()
    }
  })
})
