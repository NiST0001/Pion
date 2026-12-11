import { PassThrough } from 'node:stream'
import { once } from 'node:events'
import { expect, it } from 'vitest'
import { attachJsonlLineReader } from '../../../../src/host/jsonl-reader'

it('keeps byte-split UTF-8, LF-only framing, CRLF, empty lines and EOF tail', async () => {
  const stream = new PassThrough()
  const lines: string[] = []
  attachJsonlLineReader(stream, line => lines.push(line))
  const bytes = Buffer.from('启动😀\u2028\u2029\r\n\nnext\n尾😀\r')
  for (const byte of bytes) stream.write(Buffer.from([byte]))
  expect(lines).toEqual(['启动😀\u2028\u2029', '', 'next'])
  const ended = once(stream, 'end')
  stream.end()
  await ended
  expect(lines).toEqual(['启动😀\u2028\u2029', '', 'next', '尾😀'])
})

it('handles string chunks, split surrogate pairs, multiple records and mixed complete chunks', () => {
  const stream = new PassThrough()
  const lines: string[] = []
  attachJsonlLineReader(stream, line => lines.push(line))
  stream.emit('data', 'first\n\ud83d')
  stream.emit('data', '\ude00\u2028\u2029\r')
  stream.emit('data', '\n')
  stream.emit('data', Buffer.from('byte'))
  stream.emit('data', ' and string\nlast\n')
  stream.emit('end')
  expect(lines).toEqual(['first', '😀\u2028\u2029', 'byte and string', 'last'])
})

it('assembles a long record only on LF and detaches both listeners without emitting a cancelled tail', () => {
  const stream = new PassThrough()
  const lines: string[] = []
  const detach = attachJsonlLineReader(stream, line => lines.push(line))
  const chunk = Buffer.alloc(64 * 1024, 120)
  for (let index = 0; index < 128; index++) stream.write(chunk)
  expect(lines).toEqual([])
  stream.write('\npartial')
  expect(lines).toEqual(['x'.repeat(8 * 1024 * 1024)])
  detach()
  expect(stream.listenerCount('data')).toBe(0)
  expect(stream.listenerCount('end')).toBe(0)
  stream.emit('data', Buffer.from('ignored\n'))
  stream.emit('end')
  expect(lines).toHaveLength(1)
})
