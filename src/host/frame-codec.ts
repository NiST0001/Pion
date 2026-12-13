import { jsonStringEnd } from '../shared/json-string'

/** A provisional per-frame ceiling, independent of later message-family budgets. */
export const MAX_FRAME_BYTES = 16 * 1024 * 1024
const HEADER_BYTES = 4
export const AGENT_FRAME_BYTES = 1024 * 1024

/** G1 success payload with room for any request ID. The length prefix is outside the payload. */
export function agentResponseBytes(value: unknown): number {
  return Buffer.byteLength(JSON.stringify({ kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true, value }))
}

function validateLimit(maxFrameBytes: number): void {
  if (!Number.isSafeInteger(maxFrameBytes) || maxFrameBytes < 1 || maxFrameBytes > MAX_FRAME_BYTES) {
    throw new RangeError('invalid maximum frame size')
  }
}

const typedArrayPrototype = Object.getPrototypeOf(Uint8Array.prototype) as object
const getTypedArrayTag = Object.getOwnPropertyDescriptor(typedArrayPrototype, Symbol.toStringTag)!.get!
const getBuffer = Object.getOwnPropertyDescriptor(typedArrayPrototype, 'buffer')!.get!
const getByteOffset = Object.getOwnPropertyDescriptor(typedArrayPrototype, 'byteOffset')!.get!
const getByteLength = Object.getOwnPropertyDescriptor(typedArrayPrototype, 'byteLength')!.get!
const getArrayBufferLength = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, 'byteLength')!.get!

/** Read internal slots rather than caller-overridable properties or subarray methods. */
function ownedView(bytes: Uint8Array): Uint8Array {
  if (!ArrayBuffer.isView(bytes)) throw new TypeError('expected non-shared Uint8Array')
  try {
    if (getTypedArrayTag.call(bytes) !== 'Uint8Array') throw new TypeError()
    const buffer = getBuffer.call(bytes) as ArrayBuffer
    // The ArrayBuffer getter rejects SharedArrayBuffer across realms as well.
    getArrayBufferLength.call(buffer)
    return new Uint8Array(buffer, getByteOffset.call(bytes) as number, getByteLength.call(bytes) as number)
  } catch {
    throw new TypeError('expected non-shared Uint8Array')
  }
}

/** The caller charges done:false; done:true saves a byte on the last chunk. */
export function jsonChunkEnd(json: string, offset: number, remaining: number): number {
  const end = jsonStringEnd(json, offset, remaining, 1)
  if (end === offset && end < json.length) throw new Error('Message chunk encoding failed')
  return end
}

/** Four-byte unsigned big-endian payload length followed by nonempty bytes. */
export function encodeFrame(payload: Uint8Array, maxFrameBytes: number): Uint8Array {
  validateLimit(maxFrameBytes)
  const input = ownedView(payload)
  if (input.byteLength < 1 || input.byteLength > maxFrameBytes) {
    throw new RangeError('invalid frame length')
  }
  const result = new Uint8Array(HEADER_BYTES + input.byteLength)
  new DataView(result.buffer).setUint32(0, input.byteLength, false)
  result.set(input, HEADER_BYTES)
  return result
}

export interface FrameReadResult {
  /** Bytes consumed from the supplied chunk. The caller retains any suffix. */
  bytesRead: number
  /** At most one complete, independently owned payload per call. */
  frame?: Uint8Array
}

/**
 * Incremental one-stream decoder. Each read consumes through at most one frame;
 * callers must feed an unconsumed suffix again before supplying later bytes.
 * Input is copied synchronously and never retained. Empty chunks are permitted.
 * A framing or input error permanently fails the decoder; finish is terminal.
 * No transport, schema, authentication, flow control or dispatch is provided.
 */
export class FrameDecoder {
  private readonly maxFrameBytes: number
  private state: 'open' | 'ended' | 'failed' = 'open'
  private readonly header = new Uint8Array(HEADER_BYTES)
  private headerUsed = 0
  private payload: Uint8Array | undefined
  private payloadUsed = 0

  constructor(maxFrameBytes: number) {
    validateLimit(maxFrameBytes)
    this.maxFrameBytes = maxFrameBytes
  }

  read(chunk: Uint8Array): FrameReadResult {
    this.assertOpen()
    try {
      const input = ownedView(chunk)
      let offset = 0
      if (!this.payload) {
        const count = Math.min(HEADER_BYTES - this.headerUsed, input.byteLength)
        this.header.set(input.subarray(0, count), this.headerUsed)
        this.headerUsed += count
        offset += count
        if (this.headerUsed < HEADER_BYTES) return { bytesRead: offset }
        const length = new DataView(this.header.buffer).getUint32(0, false)
        if (length === 0 || length > this.maxFrameBytes) throw new RangeError('invalid frame length')
        this.payload = new Uint8Array(length)
      }
      const count = Math.min(this.payload.byteLength - this.payloadUsed, input.byteLength - offset)
      this.payload.set(input.subarray(offset, offset + count), this.payloadUsed)
      this.payloadUsed += count
      offset += count
      if (this.payloadUsed !== this.payload.byteLength) return { bytesRead: offset }
      const frame = this.payload
      this.payload = undefined
      this.payloadUsed = 0
      this.headerUsed = 0
      return { bytesRead: offset, frame }
    } catch (error) {
      this.fail()
      throw error
    }
  }

  /** Signals EOF. A partial header or payload is a terminal truncation error. */
  finish(): void {
    this.assertOpen()
    if (this.headerUsed !== 0 || this.payload !== undefined) {
      this.fail()
      throw new Error('truncated frame')
    }
    this.state = 'ended'
  }

  private assertOpen(): void {
    if (this.state !== 'open') throw new Error(`decoder ${this.state}`)
  }

  private fail(): void {
    this.state = 'failed'
    this.payload = undefined
    this.payloadUsed = 0
    this.headerUsed = 0
  }
}
