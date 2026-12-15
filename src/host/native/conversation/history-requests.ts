import type { AgentDomainRequest } from '../../../shared/desktop-protocol/agent'
import type { ConnectionOwner } from '../../connection-owner'
import type { NativeJpegPreviewWorker } from '../media/jpeg-preview-worker'
import type { createNativeConversationService } from './conversation'
import type { NativeHistoryReader } from './history-reader'
import { scopedHistoryGuards } from './history-transfer'

type HistoryRequest = Extract<AgentDomainRequest, { method: 'session.history.page' | 'session.history.index' }>

interface HistoryAccess {
  readOnly: boolean
  owner: ConnectionOwner
  conversation: Pick<ReturnType<typeof createNativeConversationService>, 'assertSelected' | 'assertSelectionInstance'>
  documentClosed(): boolean
  assertCurrent(): void
  getHistoryReader(): NativeHistoryReader
  jpegPreview?: NativeJpegPreviewWorker
}

/** Keep the selection witness stable across pages, index reads and media continuations. */
export function createHistoryRequests({
  readOnly, owner, conversation, documentClosed, assertCurrent, getHistoryReader, jpegPreview
}: HistoryAccess) {
  const historyImageGuard = scopedHistoryGuards(() => {
    if (documentClosed()) throw new Error('Native history image view retired')
  })
  const selectedReader = (target: HistoryRequest['params']['target']) => {
    const guard = historyImageGuard(conversation.assertSelectionInstance(target))
    guard()
    return guard
  }

  return (request: HistoryRequest) => {
    assertCurrent()
    if (request.method === 'session.history.index') {
      const params = request.params
      const guard = !readOnly && (params.windowed || params.snapshotId !== undefined)
        ? selectedReader(params.target) : assertCurrent
      return getHistoryReader().index(params, guard)
    }

    const params = request.params
    const selectedHistory = !readOnly && (params.windowed || params.transfer)
    let assertSelected: (() => void) | undefined
    if (selectedHistory) {
      assertSelected = selectedReader(params.target)
    } else if (!readOnly && !documentClosed()) {
      try {
        assertSelected = historyImageGuard(conversation.assertSelected(params.target))
      } catch { /* The legacy non-selected projection is text-only. */ }
    }
    const reader = getHistoryReader()
    // A verified draft binding can become visible before Send settles.
    if (assertSelected && (params.windowed || params.transfer?.snapshotId === null)) reader.selectSdkSource(params.target)
    return reader.page(params, selectedHistory && assertSelected ? assertSelected : assertCurrent, assertSelected && {
      assertSelected, jpeg: jpegPreview && ((bytes, guard) => jpegPreview.encode(owner, bytes, guard))
    })
  }
}
