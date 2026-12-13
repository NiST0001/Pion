import { once } from 'node:events'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { duplexPair, type Duplex } from 'node:stream'
import { afterEach, expect, it, vi } from 'vitest'
import { attachPolicyOwnerPipe, connectPermissionRuntimeChannel } from '../../../../src/host/policy-pipe'
import { encodeFrame, FrameDecoder } from '../../../../src/host/frame-codec'
import { ToolPermissionStore } from '../../../../src/main/tool-permissions'
import { QuestionSettingsStore } from '../../../../src/main/question-settings'
import type { PolicyExecutionRequest } from '../../../../src/shared/desktop-protocol/policy-runtime'
import { QUESTION_TIMEOUT_MAX_MS } from '../../../../src/shared/question-settings'

const roots: string[] = []
const streams: Duplex[] = []
afterEach(async () => {
  for (const stream of streams.splice(0)) stream.destroy()
  await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true })))
})
function pair() { const sockets = duplexPair(); streams.push(...sockets); return sockets }
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
const tick = () => new Promise<void>(resolve => setImmediate(resolve))
function send(stream: Duplex, text: string) { stream.write(encodeFrame(Buffer.from(text), 16 * 1024)) }
function peer(stream: Duplex) {
  const decoder = new FrameDecoder(16 * 1024)
  const values: unknown[] = [], waiters: Array<(value: any) => void> = []
  stream.on('data', (chunk: Buffer) => {
    let offset = 0
    while (offset < chunk.length) {
      const part = decoder.read(chunk.subarray(offset)); offset += part.bytesRead
      if (part.frame) {
        const value = JSON.parse(Buffer.from(part.frame).toString())
        const waiter = waiters.shift()
        if (waiter) waiter(value); else values.push(value)
      }
    }
  })
  return { next: () => values.length ? Promise.resolve(values.shift()) : new Promise<any>(resolve => waiters.push(resolve)) }
}
async function fixture(desktop?: Parameters<typeof connectPermissionRuntimeChannel>[1]) {
  const root = await mkdtemp(join(tmpdir(), 'pion-policy-pipe-')); roots.push(root)
  const store = new ToolPermissionStore(() => root)
  const questions = new QuestionSettingsStore(() => join(root, 'questions.json'))
  const input: PolicyExecutionRequest = { toolCallId: 'call', toolName: 'write', cwd: root, categories: ['write'] }
  const [ownerStream, clientStream] = pair()
  let current = true
  const authorize = vi.fn(async (_request: PolicyExecutionRequest) => () => { if (!current) throw new Error('stale approval') })
  const owner = attachPolicyOwnerPipe(ownerStream, { cwd: root, store, questions: () => questions.get(), authorize,
    assertCurrent: () => { if (!current) throw new Error('stale owner') } })
  const client = connectPermissionRuntimeChannel(clientStream, desktop)
  await Promise.all([owner.ready, client.ready])
  return { root, store, questions, input, ownerStream, clientStream, owner, client, authorize, retireOwner: () => { current = false } }
}

it('delivers full task and desktop payloads across FD3 frames without retiring permission requests', async () => {
  const title = '会话🪴'.repeat(310_000)
  const h = await fixture(async () => title)
  const snapshot = { runtimeId: 'rt', revision: 1, cwd: h.root, sessionPath: join(h.root, 's.jsonl'),
    sessionId: 's', leafId: 'l', tasks: [{ id: 1, title, status: 'pending' as const }] }
  const request = { name: 'tree' as const, argument: '', sessionId: 's', sessionPath: snapshot.sessionPath, leafId: 'l' }
  const [, result] = await Promise.all([h.client.channel.publishNativeTasks!(snapshot), h.owner.runDesktop(request)])
  expect(h.owner.readNativeTasks()).toEqual(snapshot)
  expect(result).toBe(title)
  await h.client.channel.getQuestionSettings()
})

it('keeps a partial desktop response unpublished and rejects its owner on disconnection', async () => {
  const h = await fixture(async () => '界'.repeat(400_000))
  const write = h.clientStream.write.bind(h.clientStream)
  const final = deferred<void>()
  let count = 0
  h.clientStream.write = ((chunk: Buffer, callback: (error?: Error | null) => void) => {
    if (++count === 1) return write(chunk, callback)
    final.resolve()
    callback(new Error('final frame write failed'))
    return false
  }) as typeof h.clientStream.write
  const result = h.owner.runDesktop({ name: 'tree', argument: '', sessionId: 's', sessionPath: '/s', leafId: 'leaf' })
  const rejected = expect(result).rejects.toThrow('retired')
  await final.promise
  h.ownerStream.destroy()
  await rejected
  expect(count).toBe(2)
})

it('multiplexes desktop actions with permission requests and retires the captured owner', async () => {
  const pending = deferred<string>()
  const handler = vi.fn(() => pending.promise)
  const h = await fixture(handler)
  const request = { name: 'reload' as const, argument: '', sessionId: 's', sessionPath: '/s', leafId: 'leaf' }
  const action = h.owner.runDesktop(request)
  await h.client.channel.getQuestionSettings()
  expect(handler).toHaveBeenCalledWith(request)
  pending.resolve('done')
  expect(await action).toBe('done')
  h.retireOwner()
  await expect(h.owner.runDesktop(request)).rejects.toThrow('stale owner')
  expect(handler).toHaveBeenCalledOnce()
})

it('keeps a single mode fact on the captured pipe, updates tree observations and clears replacement/retirement', async () => {
  const h = await fixture()
  const fact = { runtimeId: 'runtime', revision: 1, cwd: h.root, sessionPath: join(h.root, 'session.jsonl'), sessionId: 'id', mode: 'plan' as const }
  expect(h.owner.readNativeMode()).toBeUndefined()
  await h.client.channel.publishNativeMode!(fact)
  expect(h.owner.readNativeMode()).toEqual(fact)
  await expect(h.client.channel.publishNativeMode!(fact)).rejects.toThrow()
  await expect(h.client.channel.publishNativeMode!({ ...fact, cwd: '/other', revision: 2 })).rejects.toThrow()
  await h.client.channel.publishNativeMode!({ ...fact, revision: 2, mode: 'build' })
  expect(h.owner.readNativeMode()?.mode).toBe('build')
  await h.client.channel.publishNativeMode!(null)
  expect(h.owner.readNativeMode()).toBeUndefined()
  await h.client.channel.publishNativeMode!({ ...fact, runtimeId: 'replacement' })
  h.owner.retire()
  expect(h.owner.readNativeMode()).toBeUndefined()
  await h.owner.confirmProcessExit()
  await Promise.all([h.store.shutdown(), h.questions.shutdown()])
})

it('keeps full native task receipts on the actual connection and invalidates on retirement', async () => {
  const h = await fixture()
  expect(h.owner.readNativeTasks()).toBeUndefined()
  const snapshot = { runtimeId: 'runtime', revision: 1, cwd: h.root, sessionPath: join(h.root, 'session.jsonl'), sessionId: 'id', leafId: null, tasks: [] }
  await h.client.channel.publishNativeTasks!(snapshot)
  expect(h.owner.readNativeTasks()).toEqual(snapshot)
  await expect(h.client.channel.publishNativeTasks!(snapshot)).rejects.toThrow()
  const copy = h.owner.readNativeTasks()!
  copy.tasks.push({ id: 1, title: 'mutated copy', status: 'pending' })
  expect(h.owner.readNativeTasks()?.tasks).toEqual([])
  await h.client.channel.publishNativeTasks!(null)
  expect(h.owner.readNativeTasks()).toBeUndefined()
  await h.client.channel.publishNativeTasks!({ ...snapshot, runtimeId: 'replacement' })
  h.owner.retire()
  expect(h.owner.readNativeTasks()).toBeUndefined()
  await h.owner.confirmProcessExit()
  await Promise.all([h.store.shutdown(), h.questions.shutdown()])
})

it('uses the owner question store, publishes deny independently, and drains the real execution lease', async () => {
  const h = await fixture()
  await h.questions.set({ timeoutMinutes: 301 })
  expect(await h.client.channel.getQuestionSettings()).toEqual({ timeoutMinutes: 301 })
  const lease = await h.client.channel.beginExecution(h.input)
  let saved = false
  const deny = h.store.setPolicy(h.root, { write: 'deny' }).then(() => { saved = true })
  await expect(h.client.channel.beginExecution({ ...h.input, toolCallId: 'next' })).rejects.toThrow()
  await deny
  expect(saved).toBe(true)
  let drained = false
  const closing = h.store.shutdown().then(() => { drained = true })
  await tick()
  expect(drained).toBe(false)
  await h.client.channel.endExecution(lease.leaseId)
  await closing
  expect(h.store.getPolicySnapshot(h.root).rules.write).toBe('deny')
  await h.owner.confirmProcessExit()
  await Promise.all([h.store.shutdown(), h.questions.shutdown()])
})

it('keeps the lease after EOF and releases it only after trusted process-exit confirmation', async () => {
  const h = await fixture()
  await h.client.channel.beginExecution(h.input)
  const closed = once(h.ownerStream, 'close')
  h.clientStream.end()
  await closed
  await h.store.setPolicy(h.root, { write: 'deny' })
  let drained = false
  const closing = h.store.shutdown().then(() => { drained = true })
  await tick()
  expect(drained).toBe(false)
  await h.owner.confirmProcessExit()
  await closing
  expect(drained).toBe(true)
})

it('waits for actual authorization on process exit and rejects late approval', async () => {
  const h = await fixture()
  const gate = deferred<() => void>(), entered = deferred<void>()
  h.authorize.mockImplementationOnce(async () => { entered.resolve(); return gate.promise })
  const begin = h.client.channel.beginExecution(h.input).catch(error => error)
  await entered.promise
  let exited = false
  const exit = h.owner.confirmProcessExit().then(() => { exited = true })
  await tick(); expect(exited).toBe(false)
  gate.resolve(() => {})
  await exit
  expect(await begin).toBeInstanceOf(Error)
  expect((await h.store.getPolicy(h.root)).rules.write).toBe('allow')
})

it('rechecks captured owner and authorization at store admission after asynchronous approval', async () => {
  const h = await fixture()
  const gate = deferred<() => void>(), entered = deferred<void>()
  h.authorize.mockImplementationOnce(async () => { entered.resolve(); return gate.promise })
  const begin = h.client.channel.beginExecution(h.input)
  await entered.promise
  h.retireOwner(); gate.resolve(() => {})
  await expect(begin).rejects.toThrow()
  await h.owner.confirmProcessExit()
})

it('checks the authorization epoch inside the final store admission', async () => {
  const h = await fixture()
  let valid = true, checked = false
  const gate = deferred<() => void>(), entered = deferred<void>()
  h.authorize.mockImplementationOnce(async () => { entered.resolve(); return gate.promise })
  const begin = h.client.channel.beginExecution(h.input)
  await entered.promise
  valid = false
  gate.resolve(() => { checked = true; if (!valid) throw new Error('stale epoch') })
  await expect(begin).rejects.toThrow()
  expect(checked).toBe(true)
  await h.store.setPolicy(h.root, { write: 'deny' })
  await h.owner.confirmProcessExit()
})

it('rejects a late question result after owner retirement', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-policy-question-')); roots.push(root)
  const [server, clientStream] = pair(), gate = deferred<{ timeoutMinutes: number }>(), entered = deferred<void>()
  const owner = attachPolicyOwnerPipe(server, { cwd: root, store: new ToolPermissionStore(() => root),
    assertCurrent: () => {}, questions: async () => { entered.resolve(); return gate.promise } })
  const client = connectPermissionRuntimeChannel(clientStream)
  await Promise.all([owner.ready, client.ready])
  const result = client.channel.getQuestionSettings()
  await entered.promise; owner.retire(); gate.resolve({ timeoutMinutes: 4 })
  await expect(result).rejects.toThrow()
  await owner.confirmProcessExit()
})

it('holds response slots through the write callback and process exit waits without spinning', async () => {
  const h = await fixture()
  const original = h.ownerStream.write.bind(h.ownerStream)
  const entered = deferred<void>(), resume = deferred<void>()
  h.ownerStream.write = ((chunk: any, callback: (error?: Error | null) => void) => {
    entered.resolve()
    void resume.promise.then(() => original(chunk, callback))
    return false
  }) as typeof h.ownerStream.write
  const result = h.client.channel.getQuestionSettings().catch(error => error)
  await entered.promise
  let exited = false
  const exit = h.owner.confirmProcessExit().then(() => { exited = true })
  await tick(); expect(exited).toBe(false)
  resume.resolve(); await exit
  expect(await result).toEqual({ timeoutMinutes: 10 })
})

it('finishes process confirmation after an actual response write failure', async () => {
  const h = await fixture()
  const entered = deferred<void>(), resume = deferred<void>()
  h.ownerStream.write = ((_chunk: any, callback: (error?: Error | null) => void) => {
    entered.resolve(); void resume.promise.then(() => callback(new Error('write failed'))); return false
  }) as typeof h.ownerStream.write
  const result = h.client.channel.getQuestionSettings().catch(error => error)
  await entered.promise
  const exit = h.owner.confirmProcessExit()
  await tick(); resume.resolve(); await exit
  expect(await result).toBeInstanceOf(Error)
})

it.each([
  '{"kind":"policy-hello","version":2}',
  '{"kind":"policy-hello","version":1,"version":1}',
  '{"kind":"policy-hello","version":1,"owner":"forged"}',
  '{bad json'
])('rejects untrusted handshake %s', async text => {
  const root = await mkdtemp(join(tmpdir(), 'pion-policy-hello-')); roots.push(root)
  const [server, client] = pair()
  const authorize = vi.fn(async () => () => {})
  const owner = attachPolicyOwnerPipe(server, { cwd: root, store: new ToolPermissionStore(() => root),
    assertCurrent: () => {}, questions: async () => ({ timeoutMinutes: 10 }), authorize })
  const closed = once(server, 'close')
  send(client, text)
  await expect(owner.ready).rejects.toThrow()
  await closed
  expect(authorize).not.toHaveBeenCalled()
})

it.each(['oversize', 'utf8'] as const)('rejects %s before admitting a request', async kind => {
  const root = await mkdtemp(join(tmpdir(), 'pion-policy-frame-')); roots.push(root)
  const [server, client] = pair()
  const authorize = vi.fn(async () => () => {})
  const owner = attachPolicyOwnerPipe(server, { cwd: root, store: new ToolPermissionStore(() => root),
    assertCurrent: () => {}, questions: async () => ({ timeoutMinutes: 10 }), authorize })
  const closed = once(server, 'close')
  const header = Buffer.alloc(4)
  header.writeUInt32BE(1024 * 1024 + 1)
  client.write(kind === 'oversize' ? header : Buffer.from([0, 0, 0, 2, 0xc3, 0x28]))
  await expect(owner.ready).rejects.toThrow()
  await closed
  expect(authorize).not.toHaveBeenCalled()
  await owner.confirmProcessExit()
})

it('rejects invalid scope/schema before authorization and repeated identities close the pipe', async () => {
  const h = await fixture()
  await expect(h.client.channel.beginExecution({ ...h.input, cwd: join(h.root, 'other') })).rejects.toThrow()
  await expect(h.client.channel.beginExecution({ ...h.input, categories: ['write', 'write'] })).rejects.toThrow()
  expect(h.authorize).not.toHaveBeenCalled()
  await h.owner.confirmProcessExit()
  const [server, raw] = pair(), p = peer(raw)
  const owner = attachPolicyOwnerPipe(server, { cwd: h.root, store: h.store, assertCurrent: () => {}, questions: () => h.questions.get() })
  send(raw, JSON.stringify({ kind: 'policy-hello', version: 1 })); await p.next(); await owner.ready
  const request = JSON.stringify({ kind: 'request', id: 1, method: 'questions.get', params: null })
  send(raw, request); expect(await p.next()).toMatchObject({ id: 1, ok: true })
  const closed = once(server, 'close'); send(raw, request); await closed
})

it('rejects a lease receipt from another captured owner', async () => {
  const a = await fixture(), b = await fixture()
  const lease = await a.client.channel.beginExecution(a.input)
  await expect(b.client.channel.endExecution(lease.leaseId)).rejects.toThrow()
  let saved = false
  const deny = a.store.setPolicy(a.root, { write: 'deny' }).then(() => { saved = true })
  await tick(); expect(saved).toBe(false)
  await a.client.channel.endExecution(lease.leaseId); await deny
  await Promise.all([a.owner.confirmProcessExit(), b.owner.confirmProcessExit()])
})

it.each([
  '{"kind":"policy-ready","version":2}',
  '{"kind":"policy-ready","version":1,"version":1}',
  '{"kind":"policy-ready","version":1,"owner":"forged"}'
])('client rejects forged ready: %s', async text => {
  const [server, clientStream] = pair(), p = peer(server)
  const client = connectPermissionRuntimeChannel(clientStream)
  await p.next(); send(server, text)
  await expect(client.ready).rejects.toThrow()
})

it.each([
  { method: 'questions', value: { timeoutMinutes: Math.floor(QUESTION_TIMEOUT_MAX_MS / 60_000) + 1 } },
  { method: 'begin', value: { leaseId: 'lease', forged: true } },
  { method: 'end', value: { forged: true } }
] as const)('client retires on invalid $method response value', async ({ method, value }) => {
  const [server, clientStream] = pair(), p = peer(server)
  const client = connectPermissionRuntimeChannel(clientStream)
  await p.next(); send(server, JSON.stringify({ kind: 'policy-ready', version: 1 })); await client.ready
  const result = method === 'questions' ? client.channel.getQuestionSettings()
    : method === 'begin' ? client.channel.beginExecution({ toolCallId: 'x', toolName: 'write', cwd: '/x', categories: ['write'] })
      : client.channel.endExecution('lease')
  const request = await p.next()
  send(server, JSON.stringify({ kind: 'response', id: request.id, ok: true, value }))
  await expect(result).rejects.toThrow()
  await expect(client.channel.getQuestionSettings()).rejects.toThrow()
})

it('client rejects unknown and malformed response identities', async () => {
  const [server, clientStream] = pair(), p = peer(server)
  const client = connectPermissionRuntimeChannel(clientStream)
  await p.next(); send(server, JSON.stringify({ kind: 'policy-ready', version: 1 })); await client.ready
  const result = client.channel.getQuestionSettings()
  await p.next(); send(server, JSON.stringify({ kind: 'response', id: 999, ok: true, value: { timeoutMinutes: 1 } }))
  await expect(result).rejects.toThrow()
})
