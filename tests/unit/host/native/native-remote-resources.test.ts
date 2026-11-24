import { Buffer } from 'node:buffer'
import { EventEmitter } from 'node:events'
import type { ClientRequest, IncomingMessage, RequestOptions } from 'node:http'
import { describe, expect, it, vi } from 'vitest'
import {
  NativeRemoteResourceService, isNativeRemotePublicAddress, type NativeRemoteResourcePorts
} from '../../../../src/host/native/media/remote-resources'
import { encodeNativePreviewPng } from '../../../../src/host/native/media/attachment-preview-codec'
import {
  NATIVE_REMOTE_RESOURCE_LIMITS as L, parseNativeRemoteResourceParams, parseNativeRemoteResourceUrl
} from '../../../../src/shared/desktop-protocol/native-remote-resources'

const target = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }
const raw = (url = 'https://images.example.org/picture.png') => JSON.stringify({ target, url })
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
  it('accepts strict metadata-only JSON and rejects ambiguous or secret-bearing URIs', () => {
    expect(parseNativeRemoteResourceParams(raw())).toEqual({ target, url: 'https://images.example.org/picture.png' })
    for (const url of [
      'file:///secret.png', 'data:image/png,x', 'blob:https://example.org/a', 'javascript:alert(1)',
      'https://user:secret@example.org/a', 'http://localhost/a', 'http://x.local/a',
      'https://example.org/a\n', 'https://example.org/%0a', ' https://example.org/a',
      'https://example.org\\@localhost/a', 'https://example.org/a#secret', 'https://example.org./a', 'x'.repeat(4097)
    ]) expect(() => parseNativeRemoteResourceUrl(url)).toThrow()
    for (const input of [{ target, url: 'https://example.org' }, raw().replace('"url":', '"url":"x","url":'),
      JSON.stringify({ target, url: 'https://example.org', path: '/secret' })]) {
      expect(() => parseNativeRemoteResourceParams(input)).toThrow()
    }
  })
  it('rejects private, mapped, special-use and documentation IPs', () => {
    for (const address of ['0.0.0.0', '10.0.0.1', '127.0.0.1', '100.64.0.1', '169.254.169.254',
      '172.16.0.1', '192.168.0.1', '192.0.2.1', '198.18.0.1', '198.51.100.1', '203.0.113.1',
      '224.0.0.1', '255.255.255.255', '::', '::1', '::ffff:127.0.0.1', 'fc00::1', 'fe80::1',
      '2001:db8::1', '2002:7f00:1::1', '2001::1', '3fff::1']) {
      expect(isNativeRemotePublicAddress(address), address).toBe(false)
    }
    expect(isNativeRemotePublicAddress('93.184.216.34')).toBe(true)
    expect(isNativeRemotePublicAddress('2606:4700:4700::1111')).toBe(true)
  })
})

describe('native remote private pipe (fake only)', () => {
  it('does nothing at construction/status, pins DNS connect, returns only bounded derived PNG and original URL', async () => {
    const pipe = fakePipe(), owner = {}, source = await png()
    const service = new NativeRemoteResourceService(owner, pipe)
    expect(service.actualPending).toBe(false)
    expect(pipe.resolve).not.toHaveBeenCalled()
    const pending = service.preview(owner, raw(), guard)
    await pipe.ready()
    expect(pipe.options.agent).toBe(false)
    expect(pipe.options.headers).toEqual({ Accept: 'image/png, image/jpeg', 'Accept-Encoding': 'identity', Connection: 'close' })
    const callback = vi.fn()
    // The lookup callback may be repeated by Node without a second DNS query.
    const boundLookup = pipe.options.lookup as unknown as (host: string, opts: object, cb: typeof callback) => void
    boundLookup('images.example.org', {}, callback)
    boundLookup('images.example.org', { all: true }, callback)
    expect(callback).toHaveBeenNthCalledWith(1, null, '93.184.216.34', 4)
    expect(callback).toHaveBeenNthCalledWith(2, null, [{ address: '93.184.216.34', family: 4 }])
    expect(pipe.resolve).toHaveBeenCalledTimes(1)
    pipe.start(); pipe.data(source); pipe.end()
    expect(service.actualPending).toBe(true)
    pipe.close()
    const result = await pending
    expect(Object.keys(result).sort()).toEqual(['sourceUrl', 'target', 'thumbnail'])
    expect(result.thumbnail).toMatchObject({ mimeType: 'image/png', width: 1, height: 1 })
    expect(Buffer.from(result.thumbnail.data, 'base64').length).toBeLessThanOrEqual(L.bytes)
    expect(result.sourceUrl).toBe('https://images.example.org/picture.png')
    await service.shutdown()
  })
  it('delegates generic links using the original URL and retains the actual OS helper promise', async () => {
    const owner = {}, pipe = fakePipe(), helper = deferred<void>()
    const opener = { openExternal: vi.fn((_url: string, _guard: () => void) => helper.promise), retire: vi.fn(), shutdown: vi.fn(async () => { await helper.promise }) }
    const service = new NativeRemoteResourceService(owner, { ...pipe, externalOpener: opener })
    const url = 'https://files.example.org/a?download=1'
    const pending = service.openLink(owner, raw(url), guard).catch(error => error)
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
    expect(() => service.preview(owner, raw(url), guard)).toThrow()
    for (const unsafe of ['https://@example.org', 'https:///example.org', 'https://example.org/\u0085x',
      'https://example.org\\x', 'file:///tmp/a', 'https://example.org/' + '中'.repeat(2800)]) {
      expect(() => service.openLink(owner, raw(unsafe), guard)).toThrow()
    }
    expect(opener.openExternal).not.toHaveBeenCalled()
    await expect(service.openLink(owner, raw(url), guard)).resolves.toMatchObject({ sourceUrl: url, opened: true })
    expect(opener.openExternal).toHaveBeenCalledTimes(1)
    expect(pipe.resolve).not.toHaveBeenCalled()
    expect(pipe.request).not.toHaveBeenCalled()
    await service.shutdown()
  })
  it('on deadline requests destroy but retains the actual request/socket close barrier', async () => {
    vi.useFakeTimers()
    try {
      const pipe = fakePipe(), owner = {}, service = new NativeRemoteResourceService(owner, pipe)
      const result = service.preview(owner, raw(), guard).catch(error => error)
      for (let i = 0; i < 8; i++) await Promise.resolve()
      expect(pipe.request).toHaveBeenCalledTimes(1)
      pipe.start()
      await vi.advanceTimersByTimeAsync(L.deadlineMs)
      expect(pipe.req.destroy).toHaveBeenCalled()
      expect(service.actualPending).toBe(true)
      pipe.close()
      expect(await result).toBeInstanceOf(Error)
      await service.shutdown()
    } finally { vi.useRealTimers() }
  })
  it('rejects an entire mixed DNS answer and never invokes transport', async () => {
    const pipe = fakePipe(), service = new NativeRemoteResourceService({}, {
      ...pipe, resolve: async () => [{ address: '93.184.216.34', family: 4 }, { address: '127.0.0.1', family: 4 }]
    })
    // Use a fresh matching owner; wrong owner rejection itself performs no I/O.
    expect(() => service.preview({}, raw(), guard)).toThrow()
    const owner = {}, valid = new NativeRemoteResourceService(owner, {
      ...pipe, resolve: async () => [{ address: '93.184.216.34', family: 4 }, { address: '127.0.0.1', family: 4 }]
    })
    await expect(valid.preview(owner, raw(), guard)).rejects.toThrow()
    expect(pipe.request).not.toHaveBeenCalled()
  })
  it('holds retirement during actual DNS, with no late connect', async () => {
    const dns = deferred<readonly { address: string; family: number }[]>(), owner = {}, pipe = fakePipe()
    const resolve = vi.fn(() => dns.promise)
    const service = new NativeRemoteResourceService(owner, { ...pipe, resolve })
    const result = service.preview(owner, raw(), guard).catch(error => error)
    await vi.waitFor(() => expect(resolve).toHaveBeenCalled())
    const stopped = vi.fn()
    const shutdown = service.shutdown().then(stopped)
    await Promise.resolve()
    expect(service.actualPending).toBe(true)
    expect(stopped).not.toHaveBeenCalled()
    dns.resolve([{ address: '93.184.216.34', family: 4 }])
    expect(await result).toBeInstanceOf(Error)
    await shutdown
    expect(pipe.request).not.toHaveBeenCalled()
  })
  it('rejects redirect, cookie and compression headers without following or decoding', async () => {
    for (const change of [
      (p: ReturnType<typeof fakePipe>) => { p.res.statusCode = 302; p.res.headers.location = 'https://other.example.org/secret' },
      (p: ReturnType<typeof fakePipe>) => { p.res.headers['set-cookie'] = 'secret=x' },
      (p: ReturnType<typeof fakePipe>) => { p.res.headers['content-encoding'] = 'gzip' },
      (p: ReturnType<typeof fakePipe>) => { p.res.headers['content-length'] = String(L.sourceBytes + 1) }
    ]) {
      const pipe = fakePipe(), owner = {}, encoder = vi.fn(), service = new NativeRemoteResourceService(owner, { ...pipe, encoder })
      const result = service.preview(owner, raw(), guard).catch(error => error)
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
    const result = service.preview(owner, raw(), guard).catch(error => error)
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
  it('rejects socket address mismatch and stream overflow without original-image fallback', async () => {
    for (const mismatch of [true, false]) {
      const pipe = fakePipe(), owner = {}, encoder = vi.fn(), service = new NativeRemoteResourceService(owner, { ...pipe, encoder })
      const result = service.preview(owner, raw(), guard).catch(error => error)
      await pipe.ready()
      if (mismatch) pipe.socket.remoteAddress = '127.0.0.1'
      pipe.start()
      if (!mismatch) pipe.data(new Uint8Array(L.sourceBytes + 1))
      pipe.close()
      expect(await result).toBeInstanceOf(Error)
      expect(encoder).not.toHaveBeenCalled()
    }
  })
  it('keeps the actual decoder/encoder pending after retirement, rejecting late selection publication', async () => {
    const pipe = fakePipe(), owner = {}, encoded = deferred<Uint8Array>(), encoder = vi.fn(() => encoded.promise)
    const service = new NativeRemoteResourceService(owner, { ...pipe, encoder })
    const result = service.preview(owner, raw(), guard).catch(error => error)
    const source = await png()
    await pipe.ready(); pipe.start(); pipe.data(source); pipe.end(); pipe.close()
    await vi.waitFor(() => expect(encoder).toHaveBeenCalledTimes(1))
    expect(() => service.preview(owner, raw(), guard)).toThrow(/pending/)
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
    const result = service.preview(owner, raw(), check).catch(error => error)
    await pipe.ready(); live = false; pipe.start(); pipe.close()
    expect(await result).toBeInstanceOf(Error)
    expect(pipe.request).toHaveBeenCalledTimes(1)
    expect(() => service.preview(owner, raw(), check)).toThrow()
  })
})
