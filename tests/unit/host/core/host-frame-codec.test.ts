import { runInNewContext } from 'node:vm'
import { describe, expect, it } from 'vitest'
import { encodeFrame, FrameDecoder, MAX_FRAME_BYTES } from '../../../../src/host/frame-codec'

const bytes = (...values: number[]) => new Uint8Array(values)

function join(...parts: Uint8Array[]): Uint8Array {
  const result = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0))
  let offset = 0
  for (const part of parts) {
    result.set(part, offset)
    offset += part.length
  }
  return result
}

describe('length frame codec', () => {
  it('uses a four-byte big-endian byte length and copies the payload', () => {
    const payload = new Uint8Array(256).fill(7)
    const encoded = encodeFrame(payload, 256)
    expect(Array.from(encoded.subarray(0, 4))).toEqual([0, 0, 1, 0])
    payload.fill(8)
    expect(encoded.subarray(4)).toEqual(new Uint8Array(256).fill(7))
  })

  it('validates configured limits and rejects empty and oversized payloads', () => {
    for (const limit of [0, -1, 1.5, NaN, Infinity, MAX_FRAME_BYTES + 1]) {
      expect(() => new FrameDecoder(limit)).toThrow()
      expect(() => encodeFrame(bytes(1), limit)).toThrow()
    }
    expect(() => new FrameDecoder(MAX_FRAME_BYTES)).not.toThrow()
    expect(() => encodeFrame(bytes(), 2)).toThrow()
    expect(() => encodeFrame(bytes(1, 2, 3), 2)).toThrow()
    expect(encodeFrame(bytes(1, 2), 2)).toEqual(bytes(0, 0, 0, 2, 1, 2))
  })

  it('accepts arbitrary fragments without retaining the input', () => {
    const decoder = new FrameDecoder(4)
    const first = bytes(0, 0)
    expect(decoder.read(first)).toEqual({ bytesRead: 2 })
    first.fill(255)
    expect(decoder.read(bytes())).toEqual({ bytesRead: 0 })
    expect(decoder.read(bytes(0, 3, 9))).toEqual({ bytesRead: 3 })
    const last = bytes(8, 7)
    const result = decoder.read(last)
    last.fill(0)
    expect(result).toEqual({ bytesRead: 2, frame: bytes(9, 8, 7) })
    decoder.finish()
  })

  it('consumes one frame at a time from a coalesced chunk', () => {
    const decoder = new FrameDecoder(3)
    const input = join(encodeFrame(bytes(1), 3), encodeFrame(bytes(2, 3), 3), encodeFrame(bytes(4, 5, 6), 3))
    const frames: Uint8Array[] = []
    let offset = 0
    while (offset < input.length) {
      const result = decoder.read(input.subarray(offset))
      expect(result.bytesRead).toBeGreaterThan(0)
      offset += result.bytesRead
      if (result.frame) frames.push(result.frame)
    }
    input.fill(0)
    expect(frames).toEqual([bytes(1), bytes(2, 3), bytes(4, 5, 6)])
    decoder.finish()
  })

  it('rejects zero and oversized lengths before accepting a body and stays failed', () => {
    for (const header of [bytes(0, 0, 0, 0), bytes(0, 0, 0, 4), bytes(255, 255, 255, 255)]) {
      const decoder = new FrameDecoder(3)
      expect(() => decoder.read(header)).toThrow()
      expect(() => decoder.read(encodeFrame(bytes(1), 3))).toThrow(/failed/)
      expect(() => decoder.finish()).toThrow(/failed/)
    }
  })

  it('delivers earlier frames before reporting a later malformed header', () => {
    const decoder = new FrameDecoder(2)
    const input = join(encodeFrame(bytes(9), 2), bytes(0, 0, 0, 0))
    const first = decoder.read(input)
    expect(first.frame).toEqual(bytes(9))
    expect(() => decoder.read(input.subarray(first.bytesRead))).toThrow()
    expect(() => decoder.finish()).toThrow(/failed/)
  })

  it('treats a partial header or body at EOF as terminal truncation', () => {
    for (const partial of [bytes(0), bytes(0, 0, 0), bytes(0, 0, 0, 2), bytes(0, 0, 0, 2, 1)]) {
      const decoder = new FrameDecoder(2)
      decoder.read(partial)
      expect(() => decoder.finish()).toThrow(/truncated/)
      expect(() => decoder.read(bytes(1))).toThrow(/failed/)
      expect(() => decoder.finish()).toThrow(/failed/)
    }
  })

  it('ends cleanly only once and disallows reuse', () => {
    const decoder = new FrameDecoder(1)
    decoder.finish()
    expect(() => decoder.finish()).toThrow(/ended/)
    expect(() => decoder.read(bytes())).toThrow(/ended/)
  })

  it('uses the actual view even when input properties are overridden', () => {
    const input = bytes(99, 0, 0, 0, 1, 7, 88).subarray(1, 6)
    Object.defineProperties(input, {
      subarray: { value: () => bytes() },
      byteLength: { value: 0 },
      byteOffset: { value: 0 },
      buffer: { value: new ArrayBuffer(0) }
    })
    const decoder = new FrameDecoder(4)
    expect(decoder.read(input)).toEqual({ bytesRead: 5, frame: bytes(7) })
    decoder.finish()
    expect(encodeFrame(input, 5)).toEqual(bytes(0, 0, 0, 5, 0, 0, 0, 1, 7))
  })

  it('accepts ordinary cross-realm Uint8Array views', () => {
    const input = runInNewContext('new Uint8Array([0, 0, 0, 1, 9])') as Uint8Array
    const decoder = new FrameDecoder(2)
    expect(decoder.read(input)).toEqual({ bytesRead: 5, frame: bytes(9) })
    decoder.finish()
  })

  it('rejects disguised typed arrays and proxies without invoking traps', () => {
    const disguised = Object.setPrototypeOf(new Uint16Array([1]), Uint8Array.prototype) as unknown as Uint8Array
    const decoder = new FrameDecoder(4)
    expect(() => decoder.read(disguised)).toThrow()
    expect(() => decoder.finish()).toThrow(/failed/)
    let traps = 0
    const proxy = new Proxy(bytes(1), { getPrototypeOf() { traps++; throw new Error('trap') } })
    expect(() => encodeFrame(proxy, 2)).toThrow()
    expect(traps).toBe(0)
  })

  it('rejects invalid or shared inputs and fails the decoder', () => {
    const decoder = new FrameDecoder(2)
    expect(() => decoder.read('invalid' as unknown as Uint8Array)).toThrow()
    expect(() => decoder.read(bytes(0))).toThrow(/failed/)
    if (typeof SharedArrayBuffer !== 'undefined') {
      const shared = new Uint8Array(new SharedArrayBuffer(1))
      expect(() => encodeFrame(shared, 2)).toThrow()
      const other = new FrameDecoder(2)
      expect(() => other.read(shared)).toThrow()
      expect(() => other.finish()).toThrow(/failed/)
      const crossRealmBuffer = runInNewContext('new SharedArrayBuffer(4)') as SharedArrayBuffer
      const crossRealmView = new Uint8Array(crossRealmBuffer)
      expect(() => encodeFrame(crossRealmView, 4)).toThrow()
      const crossRealmDecoder = new FrameDecoder(4)
      expect(() => crossRealmDecoder.read(crossRealmView)).toThrow()
      expect(() => crossRealmDecoder.finish()).toThrow(/failed/)
    }
  })
})
