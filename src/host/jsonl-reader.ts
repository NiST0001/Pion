import type { Readable } from 'node:stream'

/** LF-only framing: scan each incoming chunk once; assemble/decode completed records. */
export function attachJsonlLineReader(stream: Readable, onLine: (line: string) => void): () => void {
  let fragments: (Buffer | string)[] = []
  const emitLine = () => {
    const line = fragments.every(fragment => typeof fragment === 'string')
      ? fragments.join('')
      : Buffer.concat(fragments.map(fragment => typeof fragment === 'string' ? Buffer.from(fragment) : fragment)).toString('utf8')
    fragments = []
    onLine(line.endsWith('\r') ? line.slice(0, -1) : line)
  }
  const onData = (chunk: Buffer | string) => {
    let start = 0
    for (;;) {
      const end = typeof chunk === 'string' ? chunk.indexOf('\n', start) : chunk.indexOf(10, start)
      if (end < 0) break
      fragments.push(chunk.slice(start, end))
      emitLine()
      start = end + 1
    }
    if (start < chunk.length) fragments.push(chunk.slice(start))
  }
  const onEnd = () => { if (fragments.length) emitLine() }
  stream.on('data', onData)
  stream.on('end', onEnd)
  return () => {
    stream.off('data', onData)
    stream.off('end', onEnd)
    fragments = []
  }
}
