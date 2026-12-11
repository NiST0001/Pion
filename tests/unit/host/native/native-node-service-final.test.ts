import { EventEmitter } from 'node:events'
import { gzipSync } from 'node:zlib'
import type * as fs from 'node:fs/promises'
import { beforeEach, expect, it, vi } from 'vitest'

const state = vi.hoisted(() => ({ files: new Map<string, string>(), afterCommit: undefined as (() => void) | undefined,
  writes: [] as Array<{ file: string; value: any }>, sdk: vi.fn() }))
vi.mock('node:fs', () => ({ readFileSync: (file: string) => {
  if (!state.files.has(file)) throw Object.assign(new Error('absent'), { code: 'ENOENT' })
  return state.files.get(file)
} }))
vi.mock('node:fs/promises', () => ({
  readFile: vi.fn(async (file: string) => {
    if (!state.files.has(file)) throw Object.assign(new Error('absent'), { code: 'ENOENT' })
    return state.files.get(file)!
  }),
  mkdir: vi.fn(async () => {}), chmod: vi.fn(async () => {}), rm: vi.fn(async () => {}), mkdtemp: vi.fn(),
  writeFile: vi.fn(async (file: string, value: string) => { state.files.set(file, value) }),
  rename: vi.fn(async (from: string, to: string) => { state.files.set(to, state.files.get(from)!); state.files.delete(from) })
}))
vi.mock('../../../../src/main/atomic-json-file', () => ({
  settleJsonQueue: (pending: Promise<unknown>) => pending.then(() => {}, () => {}),
  writeAtomicJson: async (file: string, value: unknown, guard: () => void) => {
    guard(); state.writes.push({ file, value }); state.files.set(file, JSON.stringify(value, null, 2) + '\n'); state.afterCommit?.()
  }
}))
vi.mock('@earendil-works/pi-coding-agent', () => ({
  ModelRuntime: { create: state.sdk }, SettingsManager: {}, CredentialSynchronizationError: class extends Error {}
}))
vi.mock('../../../../src/main/agent/session-discovery', () => ({ SessionDiscovery: class {} }))
vi.mock('../../../../src/host/native/media/attachment-preview-codec', () => ({
  decodeNativePreviewPng: async () => ({ width: 1, height: 1, rgba: Uint8Array.of(1, 2, 3, 255) }),
  scaleNativePreview: (value: unknown) => value, encodeNativePreviewPng: async () => Uint8Array.of(1)
}))
import { NativeDisplaySettingsStore } from '../../../../src/host/native/system/display-settings'
import { projectRendererDisplay } from '../../../../src/shared/native-display-settings'
import { defaultDockLayout } from '../../../../src/shared/native-layout-migration'
import { createNativeQueueService, type NativeQueueDependencies } from '../../../../src/host/native/conversation/queue'
import { NativeRemoteResourceService } from '../../../../src/host/native/media/remote-resources'
import { ProviderConfigStore } from '../../../../src/main/provider-config'
import { ProviderAuthService } from '../../../../src/main/provider-auth'
import { parseDisabledProviders } from '../../../../src/main/provider-visibility'

beforeEach(() => { state.files.clear(); state.writes.length = 0; state.afterCommit = undefined; vi.clearAllMocks() })
const tick = async () => { for (let i = 0; i < 12; i++) await Promise.resolve() }
const file = '/mock/display.json'
const document = () => projectRendererDisplay({ version: 1, origin: 'mock', entries: [] }).display
const params = (runId: string) => JSON.stringify({ target: { cwd: '/mock', sessionPath: '/mock/session.jsonl', sessionId: 'session', selectionRevision: 1 },
  queue: { backendId: 'backend', revision: 1, runId } })

it('reads complete display JSON with ordinary readFile, preserves unknown fields and recovers after a bad source', async () => {
  state.files.set(file, JSON.stringify({ ...document(), future: 'x'.repeat(13 * 1024 * 1024) }))
  const io = { readFile: vi.fn(async () => state.files.get(file)!) } as unknown as typeof fs
  const store = new NativeDisplaySettingsStore(file, io)
  await store.read('{}', () => {})
  const previous = await store.collections('{"kind":"snapshot"}', () => {})
  state.files.set(file, '{bad')
  await expect(store.read('{}', () => {})).rejects.toThrow()
  expect(await store.collections('{"kind":"snapshot"}', () => {})).toEqual(previous)
  state.files.set(file, JSON.stringify({ ...document(), future: { kept: true } }))
  await store.read('{}', () => {})
  await store.patchPreferences({ showCost: false }, () => {})
  expect(state.writes[0].value.future).toEqual({ kept: true })
  expect(io.readFile).toHaveBeenCalledWith(file, 'utf8')
  await store.shutdown()
})

it('keeps exact source CAS and published preference success after owner retirement', async () => {
  state.files.set(file, JSON.stringify(document()))
  const io = { readFile: vi.fn(async () => state.files.get(file)!) } as unknown as typeof fs
  const store = new NativeDisplaySettingsStore(file, io)
  let active = true
  state.afterCommit = () => { active = false }
  await expect(store.patchPreferences({ showCost: false }, () => { if (!active) throw new Error('retired') }))
    .resolves.toMatchObject({ preferences: { showCost: false } })
  active = true; state.afterCommit = undefined
  await store.read('{}', () => {})
  const old = await store.collections('{"kind":"snapshot"}', () => {}) as any
  state.files.set(file, JSON.stringify({ ...document(), external: true }))
  const next = { layout: defaultDockLayout(), visibility: { projects: true, chat: true, review: true, terminal: true, gitCommitTree: true } }
  await expect(store.setLayout({ expected: { layout: old.display.layout, visibility: old.display.visibility }, next }, async () => {}, () => {}))
    .rejects.toThrow('Display file changed')
  expect(state.writes).toHaveLength(1)
})

it('holds actual queue flights by run and leaves later explicit actions available after a settled unknown edit', async () => {
  let release!: (value: unknown) => void
  const invoke = vi.fn<NativeQueueDependencies['invoke']>().mockImplementationOnce(() => new Promise(resolve => { release = resolve })).mockResolvedValue(undefined)
  const service = createNativeQueueService({ invoke, assertCurrent: () => {}, captureSendSelection: () => () => {}, retainEdit: vi.fn() })
  const first = service.request('queue.remove', params('first')); await tick()
  expect(await service.request('queue.remove', params('first'))).toMatchObject({ errorCode: 'operation-pending' })
  expect(await service.request('queue.send', params('second'))).toMatchObject({ phase: 'accepted' })
  expect(service.operationPending).toBe(true)
  release(undefined); await first
  invoke.mockRejectedValueOnce(new Error('returned unknown'))
  expect(await service.request('queue.edit', params('first'))).toMatchObject({ phase: 'unknown' })
  expect(await service.request('queue.remove', params('first'))).toMatchObject({ phase: 'removed' })
  expect(await service.request('queue.send', params('first'))).toMatchObject({ phase: 'accepted' })
  expect(invoke.mock.calls.filter(([method]) => method === 'queue.edit')).toHaveLength(1)
  await service.drain()
})

it('retains recovered edit payload with the original run and target identity', async () => {
  const edit = { runId: 'original', text: 'exact\0text', images: [] }
  const invoke = vi.fn<NativeQueueDependencies['invoke']>().mockRejectedValueOnce(new Error('unknown')).mockResolvedValue(edit)
  const retainEdit = vi.fn<NativeQueueDependencies['retainEdit']>().mockImplementation(async value => ({ text: value.text, attachments: [] }))
  const service = createNativeQueueService({ invoke, retainEdit, assertCurrent: () => {}, captureSendSelection: () => () => {} })
  await service.request('queue.edit', params('original'))
  expect(await service.request('queue.edit', params('original'))).toMatchObject({ runId: 'original', phase: 'edited', payload: { text: edit.text } })
  expect(retainEdit.mock.calls[0][0]).toBe(edit)
  expect(retainEdit.mock.calls[0][1]).toEqual(JSON.parse(params('original')).target)
})

function client() {
  const requests: Array<{ req: any; socket: any; response: (res: any) => void; url: URL; options: any }> = []
  const request = vi.fn((url: URL, options: unknown, response: (res: any) => void) => {
    const req = Object.assign(new EventEmitter(), { end: vi.fn(), destroy: vi.fn() })
    const socket = Object.assign(new EventEmitter(), { destroy: vi.fn(), remoteAddress: '127.0.0.1' })
    requests.push({ req, socket, response, url, options }); return req as never
  })
  const respond = (index: number, statusCode: number, headers: any, data: Buffer) => {
    const item = requests[index], res = Object.assign(new EventEmitter(), { statusCode, headers, complete: true, destroy: vi.fn() })
    item.req.emit('socket', item.socket); item.response(res); res.emit('data', data); res.emit('end'); res.emit('close'); item.req.emit('close')
    return () => item.socket.emit('close')
  }
  return { request, requests, respond }
}
const remote = (url: string) => JSON.stringify({ target: { cwd: '/mock', sessionPath: null, sessionId: null, selectionRevision: 1 }, url })

it('follows ordinary redirects after actual socket close and decodes compressed cookie-bearing responses', async () => {
  const pipe = client(), owner = {}, encoder = vi.fn(async () => Uint8Array.of(1)), service = new NativeRemoteResourceService(owner, { request: pipe.request, encoder })
  const work = service.preview(owner, remote('http://localhost/start'), () => {}); await tick()
  expect(pipe.requests[0].options.lookup).toBeUndefined()
  const closeFirst = pipe.respond(0, 302, { location: 'http://127.0.0.1/image' }, Buffer.alloc(0))
  await tick(); expect(pipe.request).toHaveBeenCalledTimes(1)
  closeFirst(); await tick(); expect(pipe.request).toHaveBeenCalledTimes(2)
  const closeSecond = pipe.respond(1, 200, { 'content-type': 'image/png; charset=binary', 'set-cookie': 'ordinary=1', 'content-encoding': 'gzip' }, gzipSync(Buffer.from('image')))
  await tick(); expect(service.actualPending).toBe(true); expect(encoder).not.toHaveBeenCalled()
  closeSecond(); expect(await work).toMatchObject({ sourceUrl: 'http://localhost/start', thumbnail: { mimeType: 'image/png' } })
  expect(encoder).toHaveBeenCalledOnce(); await service.shutdown()
})

it('keeps independent explicit remote requests and awaits their original failed sockets', async () => {
  const pipe = client(), owner = {}, service = new NativeRemoteResourceService(owner, { request: pipe.request })
  const a = service.preview(owner, remote('http://localhost/a'), () => {}).catch(error => error)
  const b = service.preview(owner, remote('http://localhost/b'), () => {}).catch(error => error)
  await tick(); expect(pipe.request).toHaveBeenCalledTimes(2)
  for (const item of pipe.requests) { item.req.emit('socket', item.socket); item.req.emit('error', new Error('closed failure')); item.req.emit('close') }
  expect(service.actualPending).toBe(true)
  for (const item of pipe.requests) item.socket.emit('close')
  expect(await a).toBeInstanceOf(Error); expect(await b).toBeInstanceOf(Error)
  expect(service.actualPending).toBe(false)
})

it('registers SDK-compatible provider IDs, URLs and model fields without invoking authentication', async () => {
  const store = new ProviderConfigStore('/mock/sdk')
  const providerId = ' Mixed Provider \0 ', baseUrl = 'http://user:pass@localhost/api?key=value#part'
  await store.addProvider({ providerId, baseUrl, api: 'openai-responses', apiKey: '', modelIds: ['model with spaces', ...Array.from({ length: 40 }, (_, i) => `模型${i}`)],
    contextWindow: 32, maxTokens: 1, reasoning: true, imageInput: false, authHeader: false })
  const saved = JSON.parse(state.files.get('/mock/sdk/models.json')!)
  expect(saved.providers[providerId].baseUrl).toBe(baseUrl)
  expect(saved.providers[providerId].models).toHaveLength(41)
  expect(parseDisabledProviders({ version: 1, disabledProviderIds: [providerId] }).has(providerId)).toBe(true)
  expect(state.sdk).not.toHaveBeenCalled()
})

it('passes exact SDK provider IDs through explicitly injected mock auth runtime', async () => {
  const id = ' Provider ID ', runtime = { getProvider: vi.fn(() => ({})), logout: vi.fn(async () => {}) }
  const service = new ProviderAuthService(async () => runtime as never)
  await service.logout(id)
  expect(runtime.getProvider).toHaveBeenCalledWith(id); expect(runtime.logout).toHaveBeenCalledWith(id)
  expect(state.sdk).not.toHaveBeenCalled(); await service.shutdown()
})
