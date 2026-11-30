import { randomUUID } from 'node:crypto'
import type { AgentBridge } from '../../../main/agent/agent-bridge'
import type { NativePreparedMessageRevert } from '../../../main/agent/message-revert'
import type { NativeDraftKey } from '../../../shared/desktop-protocol/native-drafts'
import { NATIVE_ATTACHMENT_LIMITS, isNativeAttachmentMimeType, nativeAttachmentExtension } from '../../../shared/desktop-protocol/native-attachments'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { NativeP4RevertArgs, NativeP4RevertOperation, NativeP4RevertPrepare, NativeP4RevertReceipt, NativeP4RevertRecover, NativeP4RevertTicket } from '../../../shared/desktop-protocol/native-p4-sessions'
import { validateNativeDraftSnapshot, type NativeDraftSnapshot, type NativeDraftStore } from '../conversation/draft-store'
import type { createNativeConversationService } from '../conversation/conversation'
import type { NativeP4SessionSelectionReceipt } from './session-source'
import type { NativeBusinessContext } from './types'

const settledCommits = new WeakSet<object>()
/** Metadata for an already settled commit may be routed to its original ticket
 * after display retirement, while the original connection still owns it. */
export function isSettledNativeRewindCommit(receipt: unknown): boolean {
  return !!receipt && typeof receipt === 'object' && settledCommits.has(receipt)
}

interface Ports {
  assertOwner(): void
  bridge: Pick<AgentBridge, 'captureNativeRewindIntent'>
  conversation: Pick<ReturnType<typeof createNativeConversationService>, 'withExternalMutation'>
  store: Pick<NativeDraftStore, 'checkRewindEmpty' | 'commitRewind' | 'rewindStatus' | 'recoverRewind'>
  selection(): NativeP4SessionSelectionReceipt | null
  captureDraft(target: NativeConversationTarget, key: NativeDraftKey, expected: number): () => void
  assertMedia(target: NativeConversationTarget, snapshot: NativeDraftSnapshot, guard: () => void): void
}
const same = (a: NativeDraftKey | NativeConversationTarget, b: NativeDraftKey | NativeConversationTarget) =>
  a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId
function rejected(): never { throw new Error('Native rewind source, draft or ticket unavailable') }

function snapshot(prepared: NativePreparedMessageRevert): NativeDraftSnapshot {
  if (prepared.images.length > NATIVE_ATTACHMENT_LIMITS.count || (!prepared.text.trim() && !prepared.images.length)
    || Buffer.from(prepared.text, 'utf8').toString('utf8') !== prepared.text) rejected()
  const attachments = prepared.images.map<NativeDraftSnapshot['attachments'][number]>((image, i) => {
    const { mimeType, data } = image
    if (!isNativeAttachmentMimeType(mimeType) || data.length > Math.ceil(NATIVE_ATTACHMENT_LIMITS.bytes / 3) * 4) rejected()
    const bytes = Buffer.from(data, 'base64')
    if (bytes.toString('base64') !== data) rejected()
    return { name: `image-${i + 1}.${nativeAttachmentExtension(mimeType)}`, mimeType, bytes }
  })
  const result = { text: prepared.text, attachments, references: [] }
  validateNativeDraftSnapshot(result)
  return result
}

/** One prepared ticket per connection. Store owns the crash-safe recovery and
 * never uses a ticket to replay an SDK mutation. */
export function createNativeSessionRewind(ports: Ports) {
  let prepared: { ticket: string; key: NativeDraftKey; args: NativeP4RevertPrepare; sourceGuard(): void;
    draftGuard(): void; bridge: ReturnType<AgentBridge['captureNativeRewindIntent']>;
    content: NativePreparedMessageRevert; snapshot: NativeDraftSnapshot } | undefined
  let retired = false
  return {
    retire() { retired = true; prepared = undefined },
    async assertNoRecovery(target: NativeConversationTarget, guard: () => void): Promise<void> {
      const { cwd, sessionPath, sessionId } = target
      if (!sessionPath || !sessionId) rejected()
      const status = await ports.store.rewindStatus({ cwd, sessionPath, sessionId, localDraftId: null }, guard)
      guard()
      if (status.phase === 'unknown') throw new Error('Resolve the retained rewind recovery before moving or deleting its session')
    },
    async execute(operation: NativeP4RevertOperation, raw: NativeP4RevertArgs, context: NativeBusinessContext,
      assertCurrent: () => void): Promise<NativeP4RevertReceipt> {
      assertCurrent()
      const target = context.target, selection = ports.selection()
      if (!target?.sessionId || target.sessionId.length > 200 || !target.sessionPath || !selection || selection.ownerId !== context.ownerId
        || !same(selection.target, target) || selection.target.selectionRevision !== target.selectionRevision
        || Buffer.byteLength(JSON.stringify(target), 'utf8') > 12 * 1024) rejected()
      const key = { cwd: target.cwd, sessionPath: target.sessionPath, sessionId: target.sessionId, localDraftId: null }
      // AgentService preserves this frozen producer object across idempotent
      // refreshes; assertCurrent also catches retirement before receipt refresh.
      const sourceGuard = () => { if (ports.selection() !== selection) rejected(); selection.assertCurrent() }
      const guard = () => { if (retired) rejected(); assertCurrent(); sourceGuard() }
      guard()
      if (operation === 'revert.status') {
        // Durable facts take precedence over a newer uncommitted ticket.
        const status = await ports.store.rewindStatus(key, guard)
        guard()
        const attempt = prepared
        if (status.phase === 'none' && attempt && same(attempt.key, key)) {
          let live = false
          try { attempt.sourceGuard(); attempt.draftGuard(); attempt.bridge.assertIdle(); live = true }
          catch { /* Lookup never spends the ticket, even when the writer is busy. */ }
          guard()
          if (live && prepared === attempt) return { ticket: attempt.ticket, phase: 'prepared' }
        }
        return status
      }
      if (operation === 'revert.recover') {
        const { ticket, expectedDraftRevision } = raw as NativeP4RevertRecover
        const draftGuard = ports.captureDraft(target, key, expectedDraftRevision)
        // Share send/resume/queue admission through the actual publication.
        // This lane takes no SDK writer lease, including for cold sessions.
        return ports.conversation.withExternalMutation(target, async lane => {
          const check = () => { lane(); guard(); draftGuard() }
          check()
          const outcome = await ports.store.recoverRewind(key, ticket, expectedDraftRevision, check)
          check()
          return outcome
        })
      }
      if (operation === 'revert.prepare') {
        const args = Object.freeze({ ...raw }) as NativeP4RevertPrepare
        prepared = undefined
        if (args.selectionEpoch !== selection.selectionEpoch || args.selectionIntent !== target.selectionRevision) rejected()
        const draftGuard = ports.captureDraft(target, key, args.expectedDraftRevision)
        const bridge = ports.bridge.captureNativeRewindIntent(target, context.ownerId, sourceGuard)
        return ports.conversation.withExternalMutation(target, async lane => {
          const check = () => { lane(); guard(); draftGuard() }
          check()
          const content = await bridge.prepareRevert(args.entryId, args.expectedLeafId, check)
          check()
          const payload = snapshot(content)
          await ports.store.checkRewindEmpty(key, args.expectedDraftRevision, check)
          ports.assertMedia(target, payload, check)
          check(); bridge.assertIdle()
          const ticket = randomUUID()
          prepared = { ticket, key, args, sourceGuard, draftGuard, bridge, content, snapshot: payload }
          return { phase: 'prepared', ticket }
        })
      }
      const { ticket } = raw as NativeP4RevertTicket
      const attempt = prepared
      if (!attempt || ticket !== attempt.ticket || !same(attempt.key, key)) rejected()
      // Cancellation also belongs to the original selection. Commit checks
      // it below, where failure still yields a definite pre-mutation receipt.
      if (operation === 'revert.cancel') attempt.sourceGuard()
      prepared = undefined // consume synchronously; all subsequent failures are terminal
      let receipt: NativeP4RevertReceipt = { ticket, phase: 'cancelled' }
      if (operation === 'revert.commit') {
        const { args, bridge, content, snapshot, draftGuard } = attempt
        try {
          receipt = await ports.conversation.withExternalMutation(target, lane => {
            const check = () => { lane(); guard(); attempt.sourceGuard(); draftGuard() }
            check(); bridge.assertIdle()
            ports.assertMedia(target, snapshot, check)
            return ports.store.commitRewind(key, ticket, args.expectedDraftRevision, snapshot, check, ports.assertOwner, async beforeAppend => {
              const result = await bridge.commitRevert(args.entryId, args.expectedLeafId, { cwd: key.cwd, prepared: content,
                beforeAppend: () => { ports.assertMedia(target, snapshot, check); beforeAppend() } }, check)
              return result?.leafId
            })
          })
        } catch {
          // Store handles all exceptions after its staged-publication boundary.
          receipt = { ticket, phase: 'pre-mutation-rejected' }
        }
        settledCommits.add(receipt)
      }
      return receipt
    }
  }
}
