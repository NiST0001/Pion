import { createHash, randomUUID } from 'node:crypto'
import { describe, expect, it, vi } from 'vitest'
import { ConnectionOwner } from '../../../../src/host/connection-owner'
import { AgentEventNotDispatchedError } from '../../../../src/shared/desktop-protocol/agent'
import { NativeClipboardBroker, type NativeClipboardCopySource } from '../../../../src/host/native/system/clipboard'
import {
  parseNativeClipboardAck, parseNativeClipboardApply,
  type NativeClipboardApply
} from '../../../../src/shared/desktop-protocol/native-clipboard'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'

const tick = async () => { for (let i = 0; i < 6; i++) await Promise.resolve() }
function harness(publish?: (value: NativeClipboardApply) => void) {
  const owner = new ConnectionOwner(), document = {}, events: NativeClipboardApply[] = []
  const producer = vi.fn((_channel: string, event: NativeClipboardApply) => { events.push(event); publish?.(event) })
  const broker = new NativeClipboardBroker(owner, { ownerEpoch: 7, documentId: randomUUID(), document, publish: producer })
  const source = (requestId = 1): NativeClipboardCopySource => ({ command: '/copy', owner, document,
    request: {}, requestId, lastReplySource: {}, context: {}, assertCurrent: vi.fn() })
  const ack = (event = events[0], outcome: 'interface-submitted' | 'not-dispatched' = 'interface-submitted') => {
    const { text: _text, ...receipt } = event
    return JSON.stringify({ ...receipt, outcome })
  }
  return { owner, document, events, producer, broker, source, ack }
}
describe('private explicit native clipboard broker (no system clipboard access)', () => {
  it('does nothing on construction/status and waits for exact dedicated ACK', async () => {
    const h = harness(); expect(h.producer).not.toHaveBeenCalled()
    const work = h.broker.requestCopy(h.source(), '完整助手正文\n')
    expect(h.broker.pendingCount).toBe(1); expect(h.owner.pendingCount).toBe(1)
    const event = parseNativeClipboardApply(JSON.stringify(h.events[0]))
    expect(event.textSha256).toBe(createHash('sha256').update(event.text).digest('hex'))
    expect(h.producer).toHaveBeenCalledWith('pion:native-clipboard', event)
    h.broker.acknowledge(h.owner, h.document, h.ack()); await work
    expect(h.broker.outcome).toBe('interface-submitted'); expect(h.broker.pendingCount).toBe(0)
    expect(() => h.broker.acknowledge(h.owner, h.document, h.ack())).toThrow()
  })
  it('rejects source, context and invalid UTF16 before publication', () => {
    const h = harness()
    for (const source of [
      { ...h.source(), command: '/other' }, { ...h.source(), owner: new ConnectionOwner() },
      { ...h.source(), document: {} }, { ...h.source(), lastReplySource: null },
      { ...h.source(), context: null }, { ...h.source(), assertCurrent: () => { throw new Error('source changed') } }
    ]) expect(() => h.broker.requestCopy(source as NativeClipboardCopySource, 'x')).toThrow()
    for (const text of ['', '\ud800']) {
      expect(() => h.broker.requestCopy(h.source(), text)).toThrow()
    }
    expect(h.producer).not.toHaveBeenCalled(); expect(h.owner.pendingCount).toBe(0)
  })
  it('preserves complete large NUL and Unicode text through local display projection', async () => {
    const h = harness(), text = '\u0000界😀'.repeat(262_145)
    const work = h.broker.requestCopy(h.source(), text)
    const envelope = { kind: 'event', channel: 'pion:native-clipboard', args: [h.events[0]] }
    const projected = nativeDisplayPayload(envelope)
    expect(projected).toEqual(envelope)
    expect(parseNativeClipboardApply(JSON.stringify(h.events[0])).text).toBe(text)
    expect(Buffer.byteLength(JSON.stringify(projected))).toBeGreaterThan(1024 * 1024)
    h.broker.acknowledge(h.owner, h.document, h.ack()); await work
  })
  it('rejects fake owner/document/epoch/context/hash and duplicate-key ACKs, retaining original pending', async () => {
    const h = harness(), work = h.broker.requestCopy(h.source(), 'x')
    expect(() => h.broker.acknowledge(new ConnectionOwner(), h.document, h.ack())).toThrow()
    expect(() => h.broker.acknowledge(h.owner, {}, h.ack())).toThrow()
    const original = JSON.parse(h.ack()) as Record<string, unknown>
    for (const changed of [{ ownerEpoch: 8 }, { documentId: randomUUID() }, { requestId: 2 },
      { id: randomUUID() }, { contextDigest: '1'.repeat(64) }, { textSha256: '1'.repeat(64) },
      { textBytes: 2 }, { outcome: 'copied' }]) {
      expect(() => h.broker.acknowledge(h.owner, h.document, JSON.stringify({ ...original, ...changed }))).toThrow()
    }
    expect(() => parseNativeClipboardAck(h.ack().replace('"version":1', '"version":1,"version":1'))).toThrow()
    expect(h.broker.pendingCount).toBe(1)
    h.broker.acknowledge(h.owner, h.document, h.ack()); await work
  })
  it('cancellation/retirement waits for genuine submitted ACK without erasing that fact', async () => {
    const h = harness(), work = h.broker.requestCopy(h.source(), 'x')
    h.broker.cancelCurrent(); h.broker.retire()
    let drained = false
    const drain = h.broker.shutdown().then(() => { drained = true })
    await tick(); expect(drained).toBe(false); expect(h.broker.pendingCount).toBe(1)
    expect(() => h.broker.requestCopy(h.source(2), 'y')).toThrow()
    h.broker.acknowledge(h.owner, h.document, h.ack()); await work; await drain
    expect(h.broker.outcome).toBe('interface-submitted'); expect(h.producer).toHaveBeenCalledTimes(1)
  })
  it('settles a proven publication refusal locally and accepts the next explicit request', async () => {
    const h = harness(() => { throw new AgentEventNotDispatchedError() })
    await expect(h.broker.requestCopy(h.source(), 'first')).rejects.toThrow('not dispatched')
    await tick()
    expect(h.broker.outcome).toBe('not-dispatched')
    expect(h.broker.pendingCount).toBe(0)
    expect(h.owner.pendingCount).toBe(0)
    expect(() => h.owner.assertCurrent()).not.toThrow()
    expect(() => h.broker.acknowledge(h.owner, h.document, h.ack())).toThrow()

    h.producer.mockImplementation((_channel, event) => { h.events.push(event) })
    const next = h.broker.requestCopy(h.source(2), 'second')
    expect(h.broker.pendingCount).toBe(1)
    h.broker.acknowledge(h.owner, h.document, h.ack(h.events[1]))
    await next
    expect(h.broker.outcome).toBe('interface-submitted')
    expect(h.producer).toHaveBeenCalledTimes(2)
  })
  it('retains the original ACK identity while allowing an explicit next copy', async () => {
    const h = harness(() => { throw new Error('write may already have happened') })
    let settled = false
    const work = h.broker.requestCopy(h.source(), 'first').finally(() => { settled = true })
    await tick()
    expect(settled).toBe(false)
    expect(h.broker.pendingCount).toBe(1)
    expect(h.owner.pendingCount).toBe(1)
    expect(h.broker.outcome).toBeUndefined()
    const original = JSON.parse(h.ack())
    expect(() => h.broker.acknowledge(h.owner, h.document, JSON.stringify({ ...original, requestId: 2 }))).toThrow()
    const next = h.broker.requestCopy(h.source(2), 'second')
    expect(h.broker.pendingCount).toBe(2)
    h.broker.acknowledge(h.owner, h.document, h.ack())
    await work
    expect(h.broker.outcome).toBe('interface-submitted')
    expect(h.owner.pendingCount).toBe(1)
    expect(() => h.owner.assertCurrent()).not.toThrow()
    h.broker.acknowledge(h.owner, h.document, h.ack(h.events[1]))
    await next
    expect(h.producer).toHaveBeenCalledTimes(2)
  })
  it('actual owner closure settles UNKNOWN without replay; producer throw alone stays pending', async () => {
    const h = harness(() => { throw new Error('frame may already have been written') })
    const work = h.broker.requestCopy(h.source(), 'x')
    const rejected = expect(work).rejects.toThrow('unknown')
    h.broker.retire(); await tick(); expect(h.broker.pendingCount).toBe(1)
    expect(() => h.broker.ownerClosed(h.owner, {})).toThrow()
    h.broker.ownerClosed(h.owner, h.document); await rejected; await h.broker.shutdown()
    expect(h.broker.outcome).toBe('unknown-owner-closed')
    expect(() => h.broker.acknowledge(h.owner, h.document, h.ack())).toThrow()
    expect(h.producer).toHaveBeenCalledTimes(1)
  })
  it('keeps ConnectionOwner drain pending until actual receipt after retirement', async () => {
    const h = harness(), work = h.broker.requestCopy(h.source(), 'x')
    const rejected = expect(work).rejects.toThrow('retired')
    let drained = false
    const drain = h.owner.drain().then(() => { drained = true })
    await tick(); expect(drained).toBe(false)
    h.broker.acknowledge(h.owner, h.document, h.ack()); await rejected; await drain
    expect(h.broker.outcome).toBe('interface-submitted')
  })
  it('accepts original not-dispatched receipt and rejects request identity reuse', async () => {
    const h = harness(), source = h.source(), work = h.broker.requestCopy(source, 'x')
    const rejected = expect(work).rejects.toThrow('not dispatched')
    h.broker.acknowledge(h.owner, h.document, h.ack(undefined, 'not-dispatched')); await rejected
    expect(h.broker.outcome).toBe('not-dispatched')
    expect(() => h.broker.requestCopy(source, 'x')).toThrow()
    expect(() => h.broker.requestCopy({ ...source, requestId: 2 }, 'x')).toThrow()
    expect(h.producer).toHaveBeenCalledTimes(1)
  })
  it('handles synchronous ACK re-entry, source retirement, and competing requests safely', async () => {
    const h = harness(), source = h.source()
    source.assertCurrent = () => h.broker.retire()
    expect(() => h.broker.requestCopy(source, 'x')).toThrow()
    expect(h.producer).not.toHaveBeenCalled()
    const k = harness(), first = k.broker.requestCopy(k.source(), 'x')
    const second = k.broker.requestCopy(k.source(2), 'y')
    k.broker.acknowledge(k.owner, k.document, k.ack(k.events[1])); await second
    expect(k.broker.pendingCount).toBe(1)
    k.broker.acknowledge(k.owner, k.document, k.ack()); await first
    const reentrant = harness(event => reentrant.broker.acknowledge(reentrant.owner, reentrant.document, reentrant.ack(event)))
    await reentrant.broker.requestCopy(reentrant.source(), 'z')
    expect(reentrant.broker.pendingCount).toBe(0)
  })
})
