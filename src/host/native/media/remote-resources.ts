import { Buffer } from 'node:buffer'
import { request as httpRequest, type ClientRequest, type IncomingMessage, type RequestOptions } from 'node:http'
import { request as httpsRequest } from 'node:https'
import type { Socket } from 'node:net'
import { brotliDecompress, gunzip, inflate } from 'node:zlib'
import { promisify } from 'node:util'
import { isAbsolute } from 'node:path'
import {
  parseNativeRemoteResourceParams, parseNativeRemoteResourceUrl,
  type NativeRemoteResourcePreview, type NativeRemoteResourceOpened
} from '../../../shared/desktop-protocol/native-remote-resources'
import {
  decodeNativePreviewPng, encodeNativePreviewPng, scaleNativePreview,
  type NativeAttachmentPreviewEncoder
} from './attachment-preview-codec'
import type { NativeAttachmentJpegPreviewEncoder } from './jpeg-preview-worker'

export interface NativeRemoteResourcePorts {
  /** Ordinary HTTP(S) requests; DNS and TLS use the client's normal behavior. */
  request?: (url: URL, options: RequestOptions, response: (response: IncomingMessage) => void) => ClientRequest
  encoder?: NativeAttachmentPreviewEncoder
  /** Composition owns executable admission and the worker's actual close contract. */
  jpegEncoder?: NativeAttachmentJpegPreviewEncoder
  /** Explicit OS helper only. Must retain its real child/stdio operation through shutdown. */
  externalOpener?: {
    openExternal(url: string, preDispatch: () => void): Promise<void>
    retire(): void
    shutdown(): Promise<void>
  }
}
export type NativeRemoteResourceGuard = () => void

function failure(): Error { return new Error('Native remote image request failed') }

/** Explicit-click-only private download -> independent bounded PNG.
 * Construct/status perform no DNS, OS, SDK, authentication or network operation.
 * Each call captures its own target/guard; URL text never serves as a scope key.
 * The composition must include shutdown in its profile-marker exit barrier.
 * No disk persistence, original bytes/headers, cookies or credentials cross G1.
 */
export class NativeRemoteResourceService {
  private retired = false
  private readonly pending = new Set<Promise<unknown>>()
  private readonly links = new Set<Promise<unknown>>()
  private readonly stops = new Set<() => void>()
  constructor(private readonly owner: object, private readonly ports: NativeRemoteResourcePorts = {}) {
    if (!owner || typeof owner !== 'object') throw new Error('Invalid native remote resource owner')
  }
  get actualPending(): boolean { return this.pending.size > 0 || this.links.size > 0 }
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
    const checkedGuard = (): void => this.check(owner, guard)
    // Retain each operation before its client, encoder or guard can run.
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
      this.stops.add(stop)
      const check = (): void => { checkedGuard(); if (cancelled) throw failure() }
      try {
        check()
        const url = parseNativeRemoteResourceUrl(params.url)
        const bytes = await this.downloadBlob(url, check, stop => { stopDownload = stop })
        check()
        const mimeType = bytes.mimeType
        const raster = mimeType === 'image/png' ? scaleNativePreview(await decodeNativePreviewPng(bytes.data)) : undefined
        check()
        if (!raster && !this.ports.jpegEncoder) throw new Error('Native remote JPEG preview helper unavailable')
        const encoded = raster ? await (this.ports.encoder ?? encodeNativePreviewPng)(raster)
          : await this.ports.jpegEncoder!.encode(owner, bytes.data, check)
        check()
        if (!(encoded instanceof Uint8Array) || encoded.length === 0) throw failure()
        const snapshot = Uint8Array.from(encoded)
        const verified = raster ?? await decodeNativePreviewPng(snapshot)
        check()
        return { target: params.target, sourceUrl: params.url, thumbnail: {
          mimeType: 'image/png' as const, width: verified.width, height: verified.height,
          data: Buffer.from(snapshot).toString('base64')
        } }
      } finally {
        this.stops.delete(stop)
      }
    })
    this.pending.add(operation)
    void operation.then(() => this.pending.delete(operation), () => this.pending.delete(operation))
    return operation
  }

  /** Generic resources go to the explicitly injected system-browser port.
   * This path never resolves DNS, downloads bytes or loads a WebView. The helper
   * dispatch receipt does not claim browser navigation or remote network closure. */
  openLink(owner: object, raw: unknown, guard: NativeRemoteResourceGuard): Promise<NativeRemoteResourceOpened> {
    this.check(owner, guard)
    const { target, url } = parseNativeRemoteResourceParams(raw, true)
    if (!isAbsolute(target.cwd) || (target.sessionPath !== null && !isAbsolute(target.sessionPath))) throw failure()
    const opener = this.ports.externalOpener
    if (!opener) throw new Error('Native remote link opener unavailable')
    const check = (): void => this.check(owner, guard)
    const operation = Promise.resolve().then(async () => {
      check()
      await opener.openExternal(url, check)
      check()
      return { target, sourceUrl: url, opened: true as const }
    })
    this.links.add(operation)
    void operation.then(() => this.links.delete(operation), () => this.links.delete(operation))
    return operation
  }

  /** Never reject early on error/timeout: the original request, response and every
   * assigned socket must close. Missing close keeps this promise/profile held.
   * Partial/error bytes remain private until the original operation closes. */
  private async downloadBlob(url: URL, guard: () => void,
    installStop: (stop: () => void) => void): Promise<{ mimeType: 'image/png' | 'image/jpeg'; data: Buffer }> {
    const downloaded = await new Promise<{ redirect?: URL; mimeType?: 'image/png' | 'image/jpeg'; data: Buffer; encoding?: string }>((resolve, reject) => {
      let request: ClientRequest | undefined, response: IncomingMessage | undefined
      let requestClosed = false, responseClosed = false, responseEnded = false, failed = false
      let size = 0, mimeType: 'image/png' | 'image/jpeg' | undefined, redirect: URL | undefined, encoding: string | undefined
      const chunks: Buffer[] = []
      const sockets = new Set<Socket>()
      const finish = (): void => {
        if (!requestClosed || (response && !responseClosed) || sockets.size) return
        installStop(() => {})
        try {
          guard()
          if (failed || !response || !responseEnded || !response.complete || (!redirect && (!mimeType || size === 0))) throw failure()
          resolve({ redirect, mimeType, data: Buffer.concat(chunks, size), encoding })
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
            if (failed || !(chunk instanceof Uint8Array)) { fail(); return }
            size += chunk.length
            chunks.push(Buffer.from(chunk))
          } catch { fail() }
        })
        try {
          guard()
          if (failed) throw failure()
          if ([301, 302, 303, 307, 308].includes(incoming.statusCode ?? 0) && incoming.headers.location) {
            redirect = parseNativeRemoteResourceUrl(new URL(incoming.headers.location, url).href)
          } else {
            if (!incoming.statusCode || incoming.statusCode < 200 || incoming.statusCode >= 300) throw failure()
            const type = incoming.headers['content-type']?.split(';', 1)[0].trim().toLowerCase()
            if (type !== 'image/png' && type !== 'image/jpeg') throw failure()
            mimeType = type
            encoding = incoming.headers['content-encoding']
          }
        } catch { fail() }
      }
      try {
        guard()
        const options: RequestOptions = {
          method: 'GET', agent: false,
          headers: { Accept: 'image/png, image/jpeg', 'Accept-Encoding': 'gzip, deflate, br', Connection: 'close' }
        }
        request = (this.ports.request ?? (url.protocol === 'https:' ? httpsRequest : httpRequest))(url, options, onResponse)
        request.maxHeadersCount = 0
        request.on('error', fail)
        request.on('close', () => { requestClosed = true; finish() })
        request.on('socket', (socket: Socket) => {
          sockets.add(socket)
          socket.on('error', fail)
          socket.on('close', () => { sockets.delete(socket); finish() })
          if (failed) socket.destroy()
        })
        if (failed) fail()
        else request.end()
      } catch {
        if (request) fail()
        else { failed = true; requestClosed = true; finish() }
      }
    })
    guard()
    if (downloaded.redirect) return this.downloadBlob(downloaded.redirect, guard, installStop)
    let data = downloaded.data
    // Decode the server's ordinary HTTP content codings before the image codec.
    for (const coding of (downloaded.encoding ?? '').split(',').map(value => value.trim().toLowerCase()).reverse()) {
      if (coding === 'gzip' || coding === 'x-gzip') data = await promisify(gunzip)(data)
      else if (coding === 'deflate') data = await promisify(inflate)(data)
      else if (coding === 'br') data = await promisify(brotliDecompress)(data)
      else if (coding && coding !== 'identity') throw new Error(`Unsupported HTTP content encoding: ${coding}`)
      guard()
    }
    return { mimeType: downloaded.mimeType!, data }
  }
  /** Cancellation belongs to the connection/instance, never a URL-text key. */
  retire(): void {
    this.retired = true
    for (const stop of this.stops) stop()
    this.ports.jpegEncoder?.retire(); this.ports.externalOpener?.retire()
  }
  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([
      ...this.pending, ...this.links,
      ...(this.ports.jpegEncoder ? [this.ports.jpegEncoder.shutdown()] : []),
      ...(this.ports.externalOpener ? [this.ports.externalOpener.shutdown()] : [])
    ])
  }
}
