import { StringDecoder } from 'node:string_decoder'
import { describe, expect, it, vi } from 'vitest'
import { MetadataLine } from '../../../src/main/agent/session-metadata-projection'

const preview = (content: string) => new MetadataLine(Buffer.from(`{"type":"message","message":{"content":${content},"role":"user"}}`)).project(true).message as { content: unknown }
const sdkPrefix = (value: string) => [...value].slice(0, 120).join('').replace(/[\uD800-\uDFFF]/gu, '\uFFFD')

describe('metadata preview decoding', () => {
  it('skips escaped source quotes across short scans and long byte searches', () => {
    for (let length = 60; length <= 68; length++) {
      for (const slash of ['', '\\', '\\\\', '\\\\\\']) {
        const text = ('x'.repeat(length) + slash + '"中文').repeat(4)
        const message = { content: [{ type: 'text', text }], role: 'user', timestamp: 73 }
        const line = Buffer.from(JSON.stringify({ type: 'message', message, id: 'after' }))
        expect(new MetadataLine(line).project(true)).toMatchObject({
          id: 'after', message: { content: sdkPrefix(text), role: 'user', timestamp: 73 }
        })
      }
    }
  })

  it('decodes and retains only the visible first-user prefix, including giant hidden and later text blocks', () => {
    const large = 'x'.repeat(2 * 1024 * 1024)
    const first = '中文🙂\\\"\n'.repeat(100) + large
    const content = JSON.stringify([
      { type: 'text', text: large, redacted: true },
      { text: large, type: 'image' },
      { text: large, widgetLines: [], type: 'text' },
      { text: first, type: 'text' },
      ...Array.from({ length: 8 }, () => ({ type: 'text', text: large }))
    ])
    const parse = JSON.parse
    let maxParsed = 0, maxDecoded = 0
    const toString = Buffer.prototype.toString, write = StringDecoder.prototype.write
    const utf8 = vi.spyOn(Buffer.prototype, 'toString').mockImplementation(function (this: Buffer, encoding, start, end) {
      maxDecoded = Math.max(maxDecoded, (typeof end === 'number' ? end : this.length) - (typeof start === 'number' ? start : 0))
      return toString.call(this, encoding, start, end)
    })
    const decoder = vi.spyOn(StringDecoder.prototype, 'write').mockImplementation(function (this: StringDecoder, bytes) {
      maxDecoded = Math.max(maxDecoded, typeof bytes === 'string' ? Buffer.byteLength(bytes) : bytes.byteLength)
      return write.call(this, bytes)
    })
    const spy = vi.spyOn(JSON, 'parse').mockImplementation((value: string) => {
      maxParsed = Math.max(maxParsed, value.length)
      return parse(value)
    })
    let result: { content: unknown }
    try { result = preview(content) } finally { spy.mockRestore(); utf8.mockRestore(); decoder.mockRestore() }
    expect(maxParsed).toBeLessThanOrEqual(12 * 120 + 2)
    expect(maxDecoded).toBeLessThanOrEqual(12 * 120)
    expect(result.content).toBe(sdkPrefix(first))
    expect(preview(JSON.stringify(first)).content).toBe(sdkPrefix(first))
  })

  it('matches scalar prefixes at literal UTF8 and escaped surrogate boundaries and keeps empty-block separators', () => {
    for (const leading of ['a'.repeat(119), '🙂'.repeat(119), '\\'.repeat(119), '\n'.repeat(119)]) {
      for (const tail of ['🙂tail', '\uD800tail', '\uDC00tail', '中tail']) {
        const value = leading + tail
        const literal = JSON.stringify(value)
        const escaped = literal.replace(/🙂/gu, '\\ud83d\\ude42').replace(/中/gu, '\\u4e2d')
        expect(preview(literal).content).toBe(sdkPrefix(value))
        expect(preview(escaped).content).toBe(sdkPrefix(value))
      }
    }
    // Force the bounded raw slice through UTF8 and each JSON escape position.
    for (let padding = 1435; padding <= 1440; padding++) {
      for (const tail of ['🙂', '\\ud83d\\ude42', '\\u4e2d', '\\\\', '\\"']) {
        const encoded = `"${'a'.repeat(padding)}${tail}${'z'.repeat(100)}"`
        expect(preview(encoded).content).toBe('a'.repeat(120))
      }
    }
    const huge = '🙂'.repeat(1024 * 1024)
    expect(preview(JSON.stringify([{ type: 'text', text: '' }, { type: 'text', text: 'short' },
      { type: 'text', text: huge }])).content).toBe(sdkPrefix(' short ' + huge))
    expect(preview('[{"text":"","type":"text"},{"type":"text","text":""},{"type":"text","text":"🙂"}]').content).toBe('  🙂')
    expect(preview('[{"text":"ignored","text":"last","type":"image","type":"text","redacted":true,"redacted":false}]').content).toBe('last')
    expect(preview('[{"type":"text","text":"wrong","text":null},{"type":"text","text":"right"}]').content).toBe('right')
    expect(preview('[{"type":"text","text":"hidden","widgetKey":null},{"type":"text","text":"shown"}]').content).toBe('shown')
  })
})
