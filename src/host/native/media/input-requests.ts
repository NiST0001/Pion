import { checkDirectories, directoryProof } from '../../../main/usage-ledger-store'
import type { AgentDomainRequest } from '../../../shared/desktop-protocol/agent'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { NativeTextReferencePreview } from '../../../shared/desktop-protocol/native-text-references'
import { restoreDraftMedia } from '../conversation/draft-service'
import type { NativeHistoryReader } from '../conversation/history-reader'
import type { NativeAttachmentPreviewService } from './attachment-preview'
import type { NativeAttachmentStore } from './attachments'
import type { NativeReferenceService } from './references'
import type { NativeTextReferenceStore } from './text-references'

type InputRequest = Extract<AgentDomainRequest, { method: `attachments.${string}` | `references.${string}` }>

interface InputMedia {
  owner: object
  attachments: NativeAttachmentStore
  attachmentPreview: NativeAttachmentPreviewService
  references: NativeReferenceService
  textReferences: NativeTextReferenceStore
  userData: string
  clipboardWindow?: string
  getHistoryReader(): Pick<NativeHistoryReader, 'recall'>
  documentClosed(): boolean
  assertSelection(target: NativeConversationTarget): void
  canonicalTarget(target: NativeConversationTarget): NativeConversationTarget
}

/** Text and image receipts follow the same draft → saved-session handoff. */
export function createInputMediaRequests({
  owner, attachments, attachmentPreview, references, textReferences, userData, clipboardWindow,
  documentClosed, assertSelection, canonicalTarget, getHistoryReader
}: InputMedia) {
  return async (request: InputRequest) => {
    const { target } = request.params
    const guard = () => {
      if (request.method === 'attachments.importClipboard' && documentClosed()) throw new Error('Clipboard document closed')
      assertSelection(target)
    }

    switch (request.method) {
      case 'references.list': {
        const value = await references.list(owner, request.params, guard)
        guard()
        return value
      }
      case 'references.preview': {
        guard()
        const { id } = request.params
        const [{ content }] = textReferences.snapshot(owner, [id], canonicalTarget(target), guard)
        return { id, text: content, truncated: false } satisfies NativeTextReferencePreview
      }
      case 'attachments.recall': {
        guard()
        const { entryId, target } = request.params
        const snapshot = await getHistoryReader().recall(target, entryId, guard)
        const media = restoreDraftMedia({ owner, attachments, textReferences }, target, snapshot, guard)
        return { target, entryId, text: snapshot.text, ...media }
      }
      case 'attachments.preview': {
        guard()
        const value = await attachmentPreview.preview(owner, request.params, guard)
        guard()
        return value
      }
    }

    const canonical = canonicalTarget(target)
    const input = { ...request.params, target: canonical }
    if (request.method === 'references.release' || request.method === 'attachments.release') {
      const store = request.method === 'references.release' ? textReferences : attachments
      const value = store.release(owner, input, guard)
      guard()
      return { ...value, target }
    }

    const importClipboard = async () => {
      if (clipboardWindow === undefined) throw new Error('Clipboard image import unavailable')
      const directories = await directoryProof(userData)
      guard()
      return attachments.importClipboard(owner, input, userData, clipboardWindow, guard, () => checkDirectories(directories))
    }
    const value = await (request.method === 'references.prepare' ? textReferences.prepare(owner, input, guard)
      : request.method === 'attachments.prepare' ? attachments.prepare(owner, input, guard) : importClipboard())

    // A Send can bind the selection during the read. Move only the new receipt.
    if (canonical.sessionPath === null) {
      const actual = canonicalTarget(target)
      if (actual.sessionPath !== null) {
        if ('reference' in value) textReferences.rebindWithRollback(owner, canonical, actual, guard, [value.reference.id])
        else attachments.rebindWithRollback(owner, canonical, actual, guard, [value.attachment.id])
      }
    }
    guard()
    return { ...value, target }
  }
}
