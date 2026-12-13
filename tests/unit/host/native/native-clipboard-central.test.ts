import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { serveAgentPipe } from '../../../../src/host/agent-pipe'
import type { openAgentService } from '../../../../src/host/agent-service'
import { ConnectionOwner } from '../../../../src/host/connection-owner'
import { NativeClipboardBroker } from '../../../../src/host/native/system/clipboard'
import { AGENT_HELLO, parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { parseNativeConversationParams } from '../../../../src/shared/desktop-protocol/native-conversation'
import type { NativeClipboardApply } from '../../../../src/shared/desktop-protocol/native-clipboard'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

const documentId = '00000000-0000-4000-8000-000000000001'
const target = { cwd: '/fixture', sessionPath: null, sessionId: null, selectionRevision: 1 }
const intent = { ownerEpoch: 9, documentId, requestId: 23 }
const send = { target, message: '  /copy  ', kind: 'send', mode: 'build', clipboard: intent }
const paths = { userData: '/unused-profile', sdkAgentDir: '/unused-sdk', nodeExecutable: '/unused-node', runtimeEntry: '/unused-entry' }

it('limits clipboard intent to exact explicit copy Send and strict UUID/safe-integer fields', () => {
  expect(parseNativeConversationParams('conversation.send', JSON.stringify(send))).toEqual(send)
  for (const patch of [{ message: 'hello' }, { message: '/COPY' }, { message: '/copy extra' }, { kind: 'queue' },
    { clipboard: { ...intent, requestId: 0 } },
    { clipboard: { ...intent, documentId: '00000000-0000-1000-8000-000000000001' } }]) {
    expect(() => parseNativeConversationParams('conversation.send', JSON.stringify({ ...send, ...patch }))).toThrow()
  }
  expect(parseNativeConversationParams('conversation.send', JSON.stringify({
    ...send, clipboard: { ...intent, extra: true }, target: { ...target, backendId: 'foreign' }
  }))).toEqual(send)
  expect(parseNativeConversationParams('conversation.select', JSON.stringify({ target, clipboard: intent }))).toEqual({ target })
})

function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(done => { resolve = done })
  return { promise, resolve }
}

async function connected() {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const owner = new ConnectionOwner(), document = Object.freeze({})
  let event!: NativeClipboardApply
  const broker = new NativeClipboardBroker(owner, { ownerEpoch: 9, documentId, document,
    publish: (_channel, value) => { event = value } })
  const entered = deferred()
  const shutdownEntered = deferred()
  const source = { command: '/copy' as const, owner, document, request: {}, requestId: 23,
    lastReplySource: {}, context: {}, assertCurrent: () => owner.assertCurrent() }
  let copying: Promise<void> | undefined
  const service = {
    request: vi.fn(async (request: { method: string; params: unknown }) => {
      if (request.method === 'conversation.send') {
        copying = broker.requestCopy(source, 'actual complete fixture text')
        entered.resolve()
        await copying
        return { phase: 'not-sent' }
      }
      if (request.method === 'clipboard.ack') {
        broker.acknowledge(owner, document, JSON.stringify(request.params))
        return { acknowledged: true }
      }
      throw new Error('Unexpected fixture request')
    }),
    retire: () => { broker.retire(); owner.retire() },
    shutdown: async () => { shutdownEntered.resolve(); await broker.shutdown(); await owner.drain() },
    notifyNativeDocumentClosed: vi.fn(() => broker.ownerClosed(owner, document))
  }
  const open = vi.fn<typeof openAgentService>().mockResolvedValue(service as never)
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  await peer.text(AGENT_HELLO); await peer.next(); await peer.next()
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'] }); await peer.next()
  await peer.send({ kind: 'request', id: 1, method: 'conversation.send', params: send })
  await entered.promise
  return { input, peer, server, broker, service, shutdownEntered, event }
}

it('continues reading genuine clipboard ACK after shutdown intent and rejects other closing RPCs', async () => {
  const f = await connected()
  await f.peer.send({ kind: 'shutdown' }); await f.shutdownEntered.promise
  expect(f.broker.pendingCount).toBe(1)
  expect(f.service.notifyNativeDocumentClosed).not.toHaveBeenCalled()
  await f.peer.send({ kind: 'request', id: 2, method: 'control.status', params: null })
  expect(await f.peer.next()).toMatchObject({ id: 2, ok: false, error: 'operation-stopping' })
  const { text: _text, ...receipt } = f.event
  const request = { kind: 'request', id: 3, method: 'clipboard.ack', params: { ...receipt, outcome: 'interface-submitted' } }
  expect(parseAgentRequest(JSON.stringify(request)).method).toBe('clipboard.ack')
  await f.peer.send(request)
  const frames = [await f.peer.next(), await f.peer.next()]
  expect(frames).toContainEqual({ kind: 'response', id: 3, ok: true, value: { acknowledged: true } })
  expect(frames).toContainEqual({ kind: 'stopped' })
  await f.server
  expect(f.broker.outcome).toBe('interface-submitted')
})

it('actual pipe close releases pending clipboard as unknown, preserving failure classification', async () => {
  const f = await connected()
  f.input.end()
  await expect(f.server).rejects.toThrow()
  expect(f.service.notifyNativeDocumentClosed).toHaveBeenCalled()
  expect(f.broker.outcome).toBe('unknown-owner-closed')
  expect(f.broker.pendingCount).toBe(0)
})
