import { Buffer } from 'node:buffer'
import { EventEmitter } from 'node:events'
import type { ClientRequest, IncomingMessage, RequestOptions } from 'node:http'
import { describe, expect, it, vi } from 'vitest'
import {
  NativeRemoteResourceService, type NativeRemoteResourcePorts
} from '../../../../src/host/native/media/remote-resources'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'
import {
  parseNativeRemoteResourceParams, parseNativeRemoteResourceUrl
} from '../../../../src/shared/desktop-protocol/native-remote-resources'

const target = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }
const params = (url = 'https://images.example.org/picture.png') => ({ target, url })
const guard = () => {}
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}
function fakePipe() {
  const req = Object.assign(new EventEmitter(), { end: vi.fn(), destroy: vi.fn(), maxHeadersCount: 0 })
  const socket = Object.assign(new EventEmitter(), { connecting: true, remoteAddress: '93.184.216.34', destroy: vi.fn() })
  const res = Object.assign(new EventEmitter(), {
    statusCode: 200, complete: true, headers: { 'content-type': 'image/png' } as Record<string, string>,
    rawHeaders: ['Content-Type', 'image/png'], destroy: vi.fn()
  })
  let callback!: (response: IncomingMessage) => void
  let options!: RequestOptions
  const request = vi.fn((_url: URL, opts: RequestOptions, cb: (response: IncomingMessage) => void) => {
    options = opts; callback = cb
    return req as unknown as ClientRequest
  })
  const resolve = vi.fn(async () => [{ address: '93.184.216.34', family: 4 }])
  return {
    req, res, socket, request, resolve, get options() { return options },
    async ready() { await vi.waitFor(() => expect(request).toHaveBeenCalledTimes(1)) },
    start() { req.emit('socket', socket); socket.emit('connect'); callback(res as unknown as IncomingMessage) },
    data(data: Uint8Array) { res.emit('data', Buffer.from(data)) },
    end() { res.emit('end') },
    close() { res.emit('close'); req.emit('close'); socket.emit('close') }
  }
}
const png = () => encodeNativePreviewPng({ width: 1, height: 1, rgba: Uint8Array.from([12, 34, 56, 255]) })

describe('native remote resource admission', () => {
  it('accepts HTTP(S) syntax with complete metadata and rejects other protocols', () => {
    expect(parseNativeRemoteResourceParams(JSON.stringify(params()))).toEqual({ target, url: 'https://images.example.org/picture.png' })
    for (const url of ['http://localhost/a', 'https://user:secret@example.org/a#section', 'https://example.org/' + 'x'.repeat(5000)]) {
      expect(parseNativeRemoteResourceUrl(url)).toBeInstanceOf(URL)
    }
    for (const url of ['file:///secret.png', 'data:image/png,x', 'blob:https://example.org/a', 'javascript:alert(1)', 'x'.repeat(4097)]) expect(() => parseNativeRemoteResourceUrl(url)).toThrow()
    const url = 'https://example.org'
    expect(parseNativeRemoteResourceParams(JSON.stringify({ target, url, path: '/secret' }))).toEqual({ target, url })
    for (const input of [{ target, url }, JSON.stringify(params()).replace('"url":', '"url":"x","url":')]) {
      expect(() => parseNativeRemoteResourceParams(input)).toThrow()
    }
  })
})

describe('native remote private pipe (fake only)', () => {
  it('does nothing at construction/status, uses ordinary HTTP lookup and returns derived PNG plus original URL', async () => {
    const pipe = fakePipe(), owner = {}, source = await png()
    const service = new NativeRemoteResourceService(owner, pipe)
    expect(service.actualPending).toBe(false)
    expect(pipe.resolve).not.toHaveBeenCalled()
    const pending = service.preview(owner, params(), guard)
    await pipe.ready()
    expect(pipe.options.agent).toBe(false)
    expect(pipe.options.headers).toEqual({ Accept: 'image/png, image/jpeg', 'Accept-Encoding': 'gzip, deflate, br', Connection: 'close' })
    expect(pipe.options.lookup).toBeUndefined()
    expect(pipe.resolve).not.toHaveBeenCalled()
    pipe.start(); pipe.data(source); pipe.end()
    expect(service.actualPending).toBe(true)
    pipe.close()
    const result = await pending
    expect(Object.keys(result).sort()).toEqual(['sourceUrl', 'target', 'thumbnail'])
    expect(result.thumbnail).toMatchObject({ mimeType: 'image/png', width: 1, height: 1 })
    expect(Buffer.from(result.thumbnail.data, 'base64')).toEqual(Buffer.from(source))
    expect(result.sourceUrl).toBe('https://images.example.org/picture.png')
    await service.shutdown()
  })
  it('delegates generic links using the original URL and retains the actual OS helper promise', async () => {
    const owner = {}, pipe = fakePipe(), helper = deferred<void>()
    const opener = { openExternal: vi.fn((_url: string, _guard: () => void) => helper.promise), retire: vi.fn(), shutdown: vi.fn(async () => { await helper.promise }) }
    const service = new NativeRemoteResourceService(owner, { ...pipe, externalOpener: opener })
    const url = 'https://files.example.org/a?download=1'
    const pending = service.openLink(owner, params(url), guard).catch(error => error)
    await vi.waitFor(() => expect(opener.openExternal).toHaveBeenCalledTimes(1))
    expect(opener.openExternal.mock.calls[0][0]).toBe(url)
    expect(pipe.resolve).not.toHaveBeenCalled()
    expect(pipe.request).not.toHaveBeenCalled()
    const stopped = vi.fn(), shutdown = service.shutdown().then(stopped)
    expect(service.actualPending).toBe(true)
    await Promise.resolve()
    expect(stopped).not.toHaveBeenCalled()
    helper.resolve()
    expect(await pending).toBeInstanceOf(Error)
    await shutdown
    expect(opener.retire).toHaveBeenCalled()
  })
  it('separates ordinary link validation from the smaller preview budget, with no I/O', async () => {
    const owner = {}, pipe = fakePipe()
    const opener = { openExternal: vi.fn(async (_url: string, check: () => void) => check()),
      retire: vi.fn(), shutdown: vi.fn(async () => {}) }
    const service = new NativeRemoteResourceService(owner, { ...pipe, externalOpener: opener })
    const url = 'HTTPS://example.org/' + '中'.repeat(2000) + '#section'
    for (const unsafe of ['file:///tmp/a', 'data:image/png,x']) {
      expect(() => service.openLink(owner, params(unsafe), guard)).toThrow()
    }
    expect(opener.openExternal).not.toHaveBeenCalled()
    await expect(service.openLink(owner, params(url), guard)).resolves.toMatchObject({ sourceUrl: url, opened: true })
    expect(opener.openExternal).toHaveBeenCalledTimes(1)
    expect(pipe.resolve).not.toHaveBeenCalled()
    expect(pipe.request).not.toHaveBeenCalled()
    await service.shutdown()
  })
  it('stays pending past the former deadline until explicit retirement and actual close', async () => {
    vi.useFakeTimers()
    try {
      const pipe = fakePipe(), owner = {}, service = new NativeRemoteResourceService(owner, pipe)
      const result = service.preview(owner, params(), guard).catch(error => error)
      for (let i = 0; i < 8; i++) await Promise.resolve()
      expect(pipe.request).toHaveBeenCalledTimes(1)
      pipe.start()
      await vi.advanceTimersByTimeAsync(15_001)
      expect(pipe.req.destroy).not.toHaveBeenCalled()
      expect(service.actualPending).toBe(true)
      service.retire()
      expect(pipe.req.destroy).toHaveBeenCalled()
      expect(service.actualPending).toBe(true)
      pipe.close()
      expect(await result).toBeInstanceOf(Error)
      await service.shutdown()
    } finally { vi.useRealTimers() }
  })
  it('rejects a wrong owner before invoking transport', () => {
    const pipe = fakePipe(), service = new NativeRemoteResourceService({}, pipe)
    expect(() => service.preview({}, params(), guard)).toThrow()
    expect(pipe.request).not.toHaveBeenCalled()
  })
  it('rejects unsupported response content types while waiting for actual transport close', async () => {
    for (const change of [
      (p: ReturnType<typeof fakePipe>) => { p.res.headers['content-type'] = 'text/plain' },
      (p: ReturnType<typeof fakePipe>) => { p.res.statusCode = 404 }
    ]) {
      const pipe = fakePipe(), owner = {}, encoder = vi.fn(), service = new NativeRemoteResourceService(owner, { ...pipe, encoder })
      const result = service.preview(owner, params(), guard).catch(error => error)
      await pipe.ready(); change(pipe); pipe.start()
      expect(pipe.req.destroy).toHaveBeenCalled()
      expect(service.actualPending).toBe(true)
      pipe.close()
      expect(await result).toBeInstanceOf(Error)
      expect(pipe.request).toHaveBeenCalledTimes(1)
      expect(encoder).not.toHaveBeenCalled()
    }
  })
  it('retains errored partial bytes until request, response AND socket close', async () => {
    const pipe = fakePipe(), owner = {}, service = new NativeRemoteResourceService(owner, pipe)
    const result = service.preview(owner, params(), guard).catch(error => error)
    await pipe.ready(); pipe.start(); pipe.data(Uint8Array.from([1, 2, 3])); pipe.req.emit('error', new Error('secret'))
    const stopped = vi.fn(), shutdown = service.shutdown().then(stopped)
    pipe.res.emit('close'); pipe.req.emit('close')
    await Promise.resolve()
    expect(service.actualPending).toBe(true)
    expect(stopped).not.toHaveBeenCalled()
    pipe.socket.emit('close')
    expect(await result).toBeInstanceOf(Error)
    await shutdown
  })
  it('accepts ordinary socket addresses and cookie headers without exposing headers', async () => {
    const pipe = fakePipe(), owner = {}, source = await png()
    const service = new NativeRemoteResourceService(owner, pipe)
    const result = service.preview(owner, params('http://localhost/a'), guard)
    await pipe.ready()
    pipe.socket.remoteAddress = '127.0.0.1'
    pipe.res.headers['set-cookie'] = 'fixture=value'
    pipe.start(); pipe.data(source); pipe.end(); pipe.close()
    expect(await result).toMatchObject({ sourceUrl: 'http://localhost/a' })
    await service.shutdown()
  })
  it('accepts declared and streamed bytes beyond the former source quota through the injected JPEG encoder', async () => {
    const pipe = fakePipe(), owner = {}, source = new Uint8Array(8 * 1024 * 1024 + 1), output = await png()
    const jpegEncoder = { encode: vi.fn(async () => output), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
    const service = new NativeRemoteResourceService(owner, { ...pipe, jpegEncoder })
    const pending = service.preview(owner, params(), guard)
    await pipe.ready()
    pipe.res.headers['content-type'] = 'image/jpeg'
    pipe.res.headers['content-length'] = String(source.length)
    pipe.start(); pipe.data(source); pipe.end()
    expect(pipe.req.destroy).not.toHaveBeenCalled()
    expect(service.actualPending).toBe(true)
    pipe.close()
    const result = await pending
    expect(jpegEncoder.encode).toHaveBeenCalledExactlyOnceWith(owner, Buffer.from(source), expect.any(Function))
    expect(Buffer.from(result.thumbnail.data, 'base64')).toEqual(Buffer.from(output))
    expect(pipe.request).toHaveBeenCalledTimes(1)
    await service.shutdown()
  })
  it('keeps the actual decoder/encoder pending after retirement, rejecting late selection publication', async () => {
    const pipe = fakePipe(), owner = {}, encoded = deferred<Uint8Array>(), encoder = vi.fn(() => encoded.promise)
    const service = new NativeRemoteResourceService(owner, { ...pipe, encoder })
    const result = service.preview(owner, params(), guard).catch(error => error)
    const source = await png()
    await pipe.ready(); pipe.start(); pipe.data(source); pipe.end(); pipe.close()
    await vi.waitFor(() => expect(encoder).toHaveBeenCalledTimes(1))
    const stopped = vi.fn(), shutdown = service.shutdown().then(stopped)
    await Promise.resolve()
    expect(service.actualPending).toBe(true)
    expect(stopped).not.toHaveBeenCalled()
    encoded.resolve(source)
    expect(await result).toBeInstanceOf(Error)
    await shutdown
  })
  it('rechecks captured selection, with same URL neither deduplicating nor reviving retired scope', async () => {
    const pipe = fakePipe(), owner = {}
    let live = true
    const check = () => { if (!live) throw new Error('selection retired') }
    const service = new NativeRemoteResourceService(owner, pipe as NativeRemoteResourcePorts)
    const result = service.preview(owner, params(), check).catch(error => error)
    await pipe.ready(); live = false; pipe.start(); pipe.close()
    expect(await result).toBeInstanceOf(Error)
    expect(pipe.request).toHaveBeenCalledTimes(1)
    expect(() => service.preview(owner, params(), check)).toThrow()
  })
})
