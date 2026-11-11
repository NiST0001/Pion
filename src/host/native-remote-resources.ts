import { Buffer } from 'node:buffer'
import { lookup } from 'node:dns/promises'
import { request as httpRequest, type ClientRequest, type IncomingMessage, type RequestOptions } from 'node:http'
import { request as httpsRequest } from 'node:https'
import { isIP, type Socket } from 'node:net'
import { isAbsolute } from 'node:path'
import {
  NATIVE_REMOTE_RESOURCE_LIMITS as L, parseNativeRemoteResourceParams, parseNativeRemoteResourceUrl,
  type NativeRemoteResourcePreview, type NativeRemoteResourceOpened
} from '../shared/desktop-protocol/native-remote-resources'
import { inspectRasterImage } from '../shared/tool-images'
import {
  decodeNativePreviewPng, encodeNativePreviewPng, scaleNativePreview,
  type NativeAttachmentPreviewEncoder
} from './native-attachment-preview-codec'
import type { NativeAttachmentJpegPreviewEncoder } from './native-jpeg-preview-worker'

export interface NativeRemoteAddress { address: string; family: number }
export interface NativeRemoteResourcePorts {
  /** Defaults are direct Node requests, never fetch/global agents/proxy discovery. */
  resolve?: (hostname: string) => Promise<readonly NativeRemoteAddress[]>
  request?: (url: URL, options: RequestOptions, response: (response: IncomingMessage) => void) => ClientRequest
  encoder?: NativeAttachmentPreviewEncoder
  /** Composition owns executable admission and the worker's RLIMIT/close contract. */
  jpegEncoder?: NativeAttachmentJpegPreviewEncoder
  /** Explicit OS helper only. Must retain its real child/stdio operation through shutdown. */
  externalOpener?: {
    openExternal(url: string, preDispatch: () => void): Promise<void>
    retire(): void
    shutdown(): Promise<void>
  }
}
export type NativeRemoteResourceGuard = () => void

/** Conservative globally routable address admission. IPv4-mapped IPv6,
 * transition, documentation, multicast, private and special-use ranges fail closed.
 * Application admission is not an OS network sandbox. */
export function isNativeRemotePublicAddress(address: string): boolean {
  if (isIP(address) === 4) {
    const [a, b, c] = address.split('.').map(Number)
    return a > 0 && a < 224 && a !== 10 && a !== 127
      && !(a === 100 && b >= 64 && b <= 127) && !(a === 169 && b === 254)
      && !(a === 172 && b >= 16 && b <= 31) && !(a === 192 && (b === 0 || b === 168 || (b === 88 && c === 99)))
      && !(a === 192 && b === 0 && c === 2) && !(a === 198 && (b === 18 || b === 19 || (b === 51 && c === 100)))
      && !(a === 203 && b === 0 && c === 113)
  }
  if (isIP(address) !== 6 || address.includes('%') || address.includes('.')) return false
  const canonical = new URL(`http://[${address}]/`).hostname.slice(1, -1)
  const words = canonical.split(':')
  const first = parseInt(words[0], 16), second = parseInt(words[1] || '0', 16)
  return first >= 0x2000 && first <= 0x3fff && first !== 0x2002 && first !== 0x3ffe
    && !(first === 0x2001 && (second <= 0x1ff || second === 0xdb8))
    && !(first === 0x3fff && second <= 0x0fff)
}
function canonicalAddress(address: string): string {
  if (isIP(address) === 6) return new URL(`http://[${address}]/`).hostname
  return address
}
function failure(): Error { return new Error('Native remote image request failed') }

/** Explicit-click-only private download -> independent bounded PNG.
 * Construct/status perform no DNS, OS, SDK, authentication or network operation.
 * Each call captures its own target/guard; URL text never serves as a scope key.
 * The composition must include shutdown in its profile-marker exit barrier.
 * No disk persistence, original bytes/headers, cookies or credentials cross G1.
 */
export class NativeRemoteResourceService {
  private retired = false
  private pending: Promise<unknown> | undefined
  private stop: (() => void) | undefined
  constructor(private readonly owner: object, private readonly ports: NativeRemoteResourcePorts = {}) {
    if (!owner || typeof owner !== 'object') throw new Error('Invalid native remote resource owner')
  }
  get actualPending(): boolean { return this.pending !== undefined }
  private check(owner: object, guard: NativeRemoteResourceGuard): void {
    if (owner !== this.owner || this.retired || typeof guard !== 'function') throw new Error('Native remote resource owner retired')
    guard()
    if (this.retired) throw new Error('Native remote resource owner retired')
  }
  preview(owner: object, raw: unknown, guard: NativeRemoteResourceGuard): Promise<NativeRemoteResourcePreview> {
    this.check(owner, guard)
    const params = parseNativeRemoteResourceParams(raw)
    if (!isAbsolute(params.target.cwd) || (params.target.sessionPath !== null && !isAbsolute(params.target.sessionPath))) {
      throw new Error('Invalid native remote resource target')
    }
    if (this.pending) throw new Error('Native remote resource operation pending')
    const checkedGuard = (): void => this.check(owner, guard)
    // Establish the slot before any injected resolver, encoder or guard can run.
    const operation = Promise.resolve().then(async () => {
      let cancelled = false
      let stopDownload: (() => void) | undefined
      const stop = (): void => {
        cancelled = true
        stopDownload?.()
        // Cancelling retires the instance, including a possibly running decoder.
        this.retired = true
        this.ports.jpegEncoder?.retire()
      }
      this.stop = stop
      const deadline = setTimeout(stop, L.deadlineMs)
      const check = (): void => { checkedGuard(); if (cancelled) throw failure() }
      try {
        check()
        const url = parseNativeRemoteResourceUrl(params.url)
        const hostname = url.hostname.replace(/^\[|\]$/g, '')
        let addresses: readonly NativeRemoteAddress[]
        if (isIP(hostname)) addresses = [{ address: hostname, family: isIP(hostname) }]
        else addresses = await (this.ports.resolve ?? (host => lookup(host, { all: true, verbatim: true })))(hostname)
        // DNS's real promise remains owned even if retirement/deadline happened.
        check()
        if (!addresses.length || addresses.length > 64 || addresses.some(a => !isNativeRemotePublicAddress(a.address)
          || a.family !== isIP(a.address))) throw failure()
        const pinned = { ...addresses[0] }
        const bytes = await this.downloadBlob(url, pinned, check, stop => { stopDownload = stop })
        check()
        const mimeType = bytes.mimeType
        // The original header dimensions/pixels are checked before any decoder.
        if (!inspectRasterImage(bytes.data, mimeType, {
          maxDimension: L.sourceDimension, maxPixels: L.sourcePixels, allowCompressedPngMetadata: true
        })) throw failure()
        const raster = mimeType === 'image/png' ? scaleNativePreview(await decodeNativePreviewPng(bytes.data)) : undefined
        check()
        if (!raster && !this.ports.jpegEncoder) throw new Error('Native remote JPEG preview helper unavailable')
        const encoded = raster ? await (this.ports.encoder ?? encodeNativePreviewPng)(raster)
          : await this.ports.jpegEncoder!.encode(owner, bytes.data, check)
        check()
        if (!(encoded instanceof Uint8Array) || encoded.length === 0 || encoded.length > L.bytes) throw failure()
        const snapshot = Uint8Array.from(encoded)
        const verified = await decodeNativePreviewPng(snapshot, true)
        check()
        if (raster && (verified.width !== raster.width || verified.height !== raster.height)) throw failure()
        return { target: params.target, sourceUrl: params.url, thumbnail: {
          mimeType: 'image/png' as const, width: verified.width, height: verified.height,
          data: Buffer.from(snapshot).toString('base64')
        } }
      } finally {
        clearTimeout(deadline)
        if (this.stop === stop) this.stop = undefined
      }
    })
    this.pending = operation
    void operation.then(() => { if (this.pending === operation) this.pending = undefined },
      () => { if (this.pending === operation) this.pending = undefined })
    return operation
  }

  /** Generic resources go to the explicitly injected system-browser port.
   * This path never resolves DNS, downloads bytes or loads a WebView. The helper
   * dispatch receipt does not claim browser navigation or remote network closure. */
  openLink(owner: object, raw: unknown, guard: NativeRemoteResourceGuard): Promise<NativeRemoteResourceOpened> {
    this.check(owner, guard)
    const { target, url } = parseNativeRemoteResourceParams(raw)
    if (!isAbsolute(target.cwd) || (target.sessionPath !== null && !isAbsolute(target.sessionPath))) throw failure()
    const hostname = parseNativeRemoteResourceUrl(url).hostname.replace(/^\[|\]$/g, '')
    if (isIP(hostname) && !isNativeRemotePublicAddress(hostname)) throw failure()
    if (this.pending) throw new Error('Native remote resource operation pending')
    const opener = this.ports.externalOpener
    if (!opener) throw new Error('Native remote link opener unavailable')
    const check = (): void => this.check(owner, guard)
    const operation = Promise.resolve().then(async () => {
      check()
      await opener.openExternal(url, check)
      check()
      return { target, sourceUrl: url, opened: true as const }
    })
    this.pending = operation
    void operation.then(() => { if (this.pending === operation) this.pending = undefined },
      () => { if (this.pending === operation) this.pending = undefined })
    return operation
  }

  /** Never reject early on error/timeout: the original request, response and every
   * assigned socket must close. Missing close keeps this promise/profile held.
   * Partial/error bytes remain private under the same 8MiB budget until then. */
  private downloadBlob(url: URL, pinned: NativeRemoteAddress, guard: () => void,
    installStop: (stop: () => void) => void): Promise<{ mimeType: 'image/png' | 'image/jpeg'; data: Buffer }> {
    return new Promise((resolve, reject) => {
      let request: ClientRequest | undefined, response: IncomingMessage | undefined
      let requestClosed = false, responseClosed = false, responseEnded = false, failed = false
      let size = 0, declaredSize: number | undefined, mimeType: 'image/png' | 'image/jpeg' | undefined
      const chunks: Buffer[] = []
      const sockets = new Set<Socket>()
      const finish = (): void => {
        if (!requestClosed || (response && !responseClosed) || sockets.size) return
        installStop(() => {})
        try {
          guard()
          if (failed || !response || !responseEnded || !response.complete || !mimeType || size === 0
            || (declaredSize !== undefined && declaredSize !== size)) throw failure()
          resolve({ mimeType, data: Buffer.concat(chunks, size) })
        } catch { reject(failure()) }
      }
      const fail = (): void => {
        failed = true
        // Destroy is only a cancellation request, never a close receipt.
        try { response?.destroy() } catch { /* unknown close retains slot */ }
        try { request?.destroy() } catch { /* unknown close retains slot */ }
        for (const socket of sockets) { try { socket.destroy() } catch { /* retain */ } }
        finish()
      }
      installStop(fail)
      const onResponse = (incoming: IncomingMessage): void => {
        if (response) { incoming.destroy(); fail(); return }
        response = incoming
        incoming.on('error', fail)
        incoming.on('aborted', fail)
        incoming.on('end', () => { responseEnded = true; finish() })
        incoming.on('close', () => { responseClosed = true; if (!responseEnded) failed = true; finish() })
        incoming.on('data', (chunk: Buffer) => {
          try {
            guard()
            if (failed || !(chunk instanceof Uint8Array) || chunk.length > L.sourceBytes - size) { fail(); return }
            size += chunk.length
            chunks.push(Buffer.from(chunk))
          } catch { fail() }
        })
        try {
          guard()
          // All redirects are rejected; no second origin, retry or hidden fetch.
          if (failed || incoming.statusCode !== 200 || incoming.headers['content-encoding'] !== undefined
            || incoming.headers['set-cookie'] !== undefined) throw failure()
          const types = incoming.rawHeaders.filter((_, i) => i % 2 === 0 && incoming.rawHeaders[i].toLowerCase() === 'content-type')
          const lengths = incoming.rawHeaders.filter((_, i) => i % 2 === 0 && incoming.rawHeaders[i].toLowerCase() === 'content-length')
          if (types.length !== 1 || lengths.length > 1) throw failure()
          const type = incoming.headers['content-type']
          if (type !== 'image/png' && type !== 'image/jpeg') throw failure()
          mimeType = type
          const length = incoming.headers['content-length']
          if (length !== undefined) {
            if (!/^[1-9][0-9]{0,7}$/.test(length)) throw failure()
            declaredSize = Number(length)
            if (declaredSize > L.sourceBytes) throw failure()
          }
        } catch { fail() }
      }
      try {
        guard()
        const options: RequestOptions = {
          method: 'GET', agent: false, maxHeaderSize: 16 * 1024,
          headers: { Accept: 'image/png, image/jpeg', 'Accept-Encoding': 'identity', Connection: 'close' },
          // Retain the original hostname for Host/TLS certificate/SNI validation,
          // while connect receives exactly the already validated public address.
          lookup: (_host, options, callback) => {
            if (typeof options === 'object' && options.all) callback(null, [pinned])
            else callback(null, pinned.address, pinned.family)
          }
        }
        request = (this.ports.request ?? (url.protocol === 'https:' ? httpsRequest : httpRequest))(url, options, onResponse)
        request.maxHeadersCount = 32
        request.on('error', fail)
        request.on('close', () => { requestClosed = true; finish() })
        request.on('socket', (socket: Socket) => {
          sockets.add(socket)
          socket.on('error', fail)
          socket.on('close', () => { sockets.delete(socket); finish() })
          const verify = (): void => {
            if (!socket.remoteAddress || canonicalAddress(socket.remoteAddress) !== canonicalAddress(pinned.address)) fail()
          }
          if (socket.connecting) socket.once('connect', verify)
          else verify()
          if (failed) socket.destroy()
        })
        if (failed) fail()
        else request.end()
      } catch {
        if (request) fail()
        else { failed = true; requestClosed = true; finish() }
      }
    })
  }
  /** Cancellation belongs to the connection/instance, never a URL-text key. */
  retire(): void {
    this.retired = true; this.stop?.(); this.ports.jpegEncoder?.retire(); this.ports.externalOpener?.retire()
  }
  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([
      ...(this.pending ? [this.pending] : []),
      ...(this.ports.jpegEncoder ? [this.ports.jpegEncoder.shutdown()] : []),
      ...(this.ports.externalOpener ? [this.ports.externalOpener.shutdown()] : [])
    ])
  }
}
