import { createHash, randomUUID } from 'node:crypto'
import { ConnectionOwner } from '../../connection-owner'
import { AgentEventNotDispatchedError } from '../../../shared/desktop-protocol/agent'
import {
  NATIVE_CLIPBOARD_CHANNEL, nativeClipboardTextBytes, parseNativeClipboardAck,
  parseNativeClipboardApply, sameNativeClipboardReceipt,
  type NativeClipboardApply, type NativeClipboardReceipt
} from '../../../shared/desktop-protocol/native-clipboard'

/** Host-only source captured by the explicit /copy command. These object
 * identities never come from extension events or RPC parameters. assertCurrent
 * must check the actual last-reply source, selection, command and backend NOW. */
export interface NativeClipboardCopySource {
  command: '/copy'
  owner: ConnectionOwner
  document: object
  request: object
  requestId: number
  lastReplySource: object
  context: object
  assertCurrent(): void
}
export interface NativeClipboardOptions {
  ownerEpoch: number
  documentId: string
  document: object
  /** Dedicated private producer, wired directly to the native G1 owner pipe.
   * No EventSink/SDK extension event is a source for this channel. */
  publish(channel: typeof NATIVE_CLIPBOARD_CHANNEL, value: NativeClipboardApply): void
}
export type NativeClipboardOutcome = 'interface-submitted' | 'not-dispatched' | 'unknown-owner-closed'
interface Pending {
  source: NativeClipboardCopySource
  receipt: NativeClipboardReceipt
  promise: Promise<void>
  resolve(): void
  reject(error: Error): void
  cancelled: boolean
}
const fail = (): never => { throw new Error('Native clipboard operation rejected') }
const hash = (text: string): string => createHash('sha256').update(text, 'utf8').digest('hex')

/** No OS access, timers, subprocesses, persistence or retries. A request is held
 * until its real UI ACK or the actual document/pipe closure boundary. Retirement
 * only fences new producers; a late genuine submitted ACK remains a fact. */
export class NativeClipboardBroker {
  private retired = false
  private readonly pending = new Map<string, Pending>()
  private readonly usedRequests = new WeakSet<object>()
  private highWater = 0
  private lastOutcome?: NativeClipboardOutcome
  private readonly options: NativeClipboardOptions
  constructor(private readonly owner: ConnectionOwner, options: NativeClipboardOptions) {
    this.options = Object.freeze({ ...options })
    // Reuse the strict receipt validator without admitting or publishing work.
    parseNativeClipboardApply(JSON.stringify({ version: 1, id: randomUUID(), ownerEpoch: options.ownerEpoch,
      documentId: options.documentId, requestId: 1, contextDigest: '0'.repeat(64), textBytes: 1,
      textSha256: hash('x'), text: 'x' }))
    if (!options.document || typeof options.document !== 'object' || typeof options.publish !== 'function') fail()
  }
  get pendingCount(): number { return this.pending.size }
  get outcome(): NativeClipboardOutcome | undefined { return this.lastOutcome }

  /** Call only from the Bridge's injected async clipboard port under the private
   * current /copy source. The complete actual assistant string is required. */
  requestCopy(source: NativeClipboardCopySource, text: string): Promise<void> {
    const bytes = nativeClipboardTextBytes(text)
    if (this.retired || source.command !== '/copy' || source.owner !== this.owner
      || source.document !== this.options.document || !source.request || typeof source.request !== 'object'
      || !source.lastReplySource || typeof source.lastReplySource !== 'object'
      || !source.context || typeof source.context !== 'object' || typeof source.assertCurrent !== 'function'
      || !Number.isSafeInteger(source.requestId) || source.requestId <= this.highWater
      || this.usedRequests.has(source.request)) fail()
    this.owner.assertCurrent(); source.assertCurrent(); this.owner.assertCurrent()
    if (this.retired || this.usedRequests.has(source.request) || source.requestId <= this.highWater) fail()
    // Capture the source fields against caller mutation; keep private identity
    // references alive through the original operation's actual settlement.
    source = Object.freeze({ ...source })
    const receipt: NativeClipboardReceipt = Object.freeze({ version: 1, id: randomUUID(), ownerEpoch: this.options.ownerEpoch,
      documentId: this.options.documentId, requestId: source.requestId, textBytes: bytes, textSha256: hash(text),
      contextDigest: hash(JSON.stringify([randomUUID(), this.options.ownerEpoch, this.options.documentId,
        source.requestId, bytes, hash(text)])) })
    const event = Object.freeze({ ...receipt, text })
    let resolve!: () => void, reject!: (error: Error) => void
    const promise = new Promise<void>((ok, no) => { resolve = ok; reject = no })
    const pending: Pending = { source, receipt, promise, resolve, reject, cancelled: false }
    this.pending.set(receipt.id, pending); this.lastOutcome = undefined
    this.usedRequests.add(source.request); this.highWater = source.requestId
    // Register with the actual ConnectionOwner before arbitrary publisher code.
    // owner.run fences outward publication on retirement, retaining the original
    // promise in its pending set until a real terminal receipt is observed.
    const owned = this.owner.run(() => promise)
    try {
      this.owner.assertCurrent(); source.assertCurrent()
      if (this.retired || pending.cancelled) throw new Error('Native clipboard dispatch retired')
    } catch {
      this.finish(pending, 'not-dispatched')
      return owned
    }
    try { this.options.publish(NATIVE_CLIPBOARD_CHANNEL, event) }
    catch (error) {
      if (error instanceof AgentEventNotDispatchedError) this.finish(pending, 'not-dispatched')
      // Other publisher errors may follow a real write; keep the original ACK owner.
    }
    return owned
  }

  /** Dedicated clipboard.ack typed main RPC only. The caller supplies privately
   * captured connection/document objects, never values registered by the peer.
   * Do not assert active selection here: a genuine OS-interface fact survives
   * producer retirement. The exact original receipt still has to match. */
  acknowledge(owner: ConnectionOwner, document: object, raw: unknown): void {
    const ack = parseNativeClipboardAck(raw)
    const pending = this.pending.get(ack.id)
    if (!pending) return fail()
    if (owner !== this.owner || document !== this.options.document
      || !sameNativeClipboardReceipt(pending.receipt, ack)) return fail()
    this.finish(pending, ack.outcome)
  }
  private finish(pending: Pending, outcome: NativeClipboardOutcome): void {
    if (this.pending.get(pending.receipt.id) !== pending) return
    this.pending.delete(pending.receipt.id); this.lastOutcome = outcome
    if (outcome === 'interface-submitted') pending.resolve()
    else pending.reject(new Error(outcome === 'not-dispatched'
      ? 'Native clipboard was not dispatched' : 'Native clipboard outcome unknown after actual owner closure'))
  }
  /** Intent only. No timeout/cancellation may release an already published item. */
  cancelCurrent(): void { for (const pending of this.pending.values()) pending.cancelled = true }
  retire(): void { this.retired = true; this.cancelCurrent() }
  /** Composition calls only after the actual document is destroyed or the
   * original native main pipe has closed. This local client boundary releases
   * Node waiting with UNKNOWN, never with success and never with auto replay. */
  ownerClosed(owner: ConnectionOwner, document: object): void {
    if (owner !== this.owner || document !== this.options.document) fail()
    this.retire()
    for (const pending of this.pending.values()) this.finish(pending, 'unknown-owner-closed')
  }
  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending.values()].map(pending => pending.promise))
  }
}
