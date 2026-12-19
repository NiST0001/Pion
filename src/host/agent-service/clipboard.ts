import { AsyncLocalStorage } from 'node:async_hooks'
import type { AgentRequest } from '../../shared/desktop-protocol/agent'
import type { NativeClipboardAck } from '../../shared/desktop-protocol/native-clipboard'
import type { NativeCopyIntent } from '../../shared/desktop-protocol/native-conversation'
import type { AgentHostServices } from '../agent-host'
import type { ConnectionOwner } from '../connection-owner'
import type { NativeP4SessionSelectionReceipt } from '../native/business/session-source'
import type { NativeBusinessContext } from '../native/business/types'
import { NativeClipboardBroker } from '../native/system/clipboard'
import type { AgentEventSink } from './surface'

interface ClipboardPorts {
  readOnly: boolean
  owner: ConnectionOwner
  publish: AgentEventSink
  documentClosed(): boolean
  currentSelection(): NativeP4SessionSelectionReceipt | null
  viewEpoch(): number | undefined
}

/** Keep the original G1 request and the Bridge's private reply source joined for /copy only. */
export function createAgentClipboard({ readOnly, owner, publish, documentClosed, currentSelection, viewEpoch }: ClipboardPorts) {
  const document = Object.freeze({})
  let broker: NativeClipboardBroker | undefined
  let documentId: string | undefined
  let epoch: number | undefined
  let requestHighWater = 0
  const requests = new WeakSet<object>()
  const originalRequest = new AsyncLocalStorage<AgentRequest>()
  const privateCopyInvocation = new AsyncLocalStorage<{ request: AgentRequest; requestId: number; assertCurrent(): void }>()

  const writeClipboardText: AgentHostServices['writeClipboardText'] = (text, source) => {
    if (readOnly) throw new Error('Clipboard unavailable')
    const invocation = privateCopyInvocation.getStore()
    if (!invocation || !source || !broker || documentClosed()) throw new Error('Clipboard source unavailable')
    invocation.assertCurrent(); source.assertCurrent()
    return broker.requestCopy({ command: '/copy', owner, document,
      request: invocation.request, requestId: invocation.requestId,
      lastReplySource: source.lastReplySource, context: source.context,
      assertCurrent: () => { invocation.assertCurrent(); source.assertCurrent() } }, text)
  }

  function executeCopy<T>(intent: NativeCopyIntent | undefined, context: NativeBusinessContext, execute: () => T): T {
    const request = originalRequest.getStore()
    const receipt = currentSelection()
    if (readOnly || documentClosed() || !intent || !request || request.method !== 'conversation.send'
      || viewEpoch() !== intent.ownerEpoch || !receipt || receipt.selectionEpoch !== viewEpoch()
      || requests.has(request) || intent.requestId <= requestHighWater) throw new Error('Original clipboard request required')
    const check = () => {
      context.assertCurrent(); receipt.assertCurrent()
      if (documentClosed() || currentSelection() !== receipt || viewEpoch() !== intent.ownerEpoch
        || documentId !== intent.documentId || epoch !== intent.ownerEpoch) throw new Error('Clipboard document retired')
    }
    if (!broker) {
      receipt.assertCurrent()
      documentId = intent.documentId; epoch = viewEpoch()
      broker = new NativeClipboardBroker(owner, { ownerEpoch: receipt.selectionEpoch, documentId,
        document, publish: (channel, value) => publish(channel, value) })
    }
    check()
    requests.add(request); requestHighWater = intent.requestId
    return privateCopyInvocation.run(Object.freeze({ request, requestId: intent.requestId, assertCurrent: check }), execute)
  }

  return {
    writeClipboardText, executeCopy,
    withRequest<T>(request: AgentRequest, execute: () => T) { return originalRequest.run(request, execute) },
    acknowledge(ack: NativeClipboardAck) {
      if (readOnly || documentClosed() || !broker) throw new Error('Clipboard ACK unavailable')
      broker.acknowledgeParsed(owner, document, ack)
    },
    ownerClosed: () => broker?.ownerClosed(owner, document),
    retire: () => broker?.retire(),
    shutdown: () => broker?.shutdown()
  }
}
