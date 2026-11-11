// Diagnostics-only development endpoint. The launcher owns the inherited pipes.
// This bootstrap intentionally has no SDK, user-data, authentication or tool access.
import { TextDecoder } from 'node:util'

const limit = 4096
let state = 'hello'
let bytes = Buffer.alloc(0)
let reading = false
let failed = false
let timer
const deadline = () => {
  clearTimeout(timer)
  timer = setTimeout(() => fail(), 5000)
}
function fail() {
  if (failed) return
  failed = true
  state = 'failed'
  clearTimeout(timer)
  process.exitCode = 1
  process.stderr.write('Pion development sidecar: protocol or transport failed\n')
  process.stdin.destroy()
  process.stdout.end()
}
function write(value) {
  const body = Buffer.from(JSON.stringify(value))
  const frame = Buffer.alloc(4 + body.length)
  frame.writeUInt32BE(body.length)
  body.copy(frame, 4)
  return new Promise((resolve, reject) => process.stdout.write(frame, error => error ? reject(error) : resolve()))
}
async function consume() {
  if (reading || failed) return
  reading = true
  process.stdin.pause()
  try {
    while (bytes.length >= 4) {
      const length = bytes.readUInt32BE(0)
      if (!length || length > limit) throw new Error('length')
      if (bytes.length < length + 4) break
      const text = new TextDecoder('utf-8', { fatal: true }).decode(bytes.subarray(4, 4 + length))
      bytes = bytes.subarray(4 + length)
      // Exact canonical messages also reject duplicate keys, extra fields and alternate encodings.
      if (state === 'hello' && text === '{"type":"hello","version":1}') {
        state = 'ready'
        clearTimeout(timer)
        await write({ type: 'ready', version: 1, agentEnabled: false, mode: 'diagnostics' })
      } else if (state === 'ready' && text === '{"type":"shutdown","version":1}' && bytes.length === 0) {
        state = 'stopping'
        deadline()
        await write({ type: 'stopped', version: 1 })
        await new Promise((resolve, reject) => process.stdout.end(error => error ? reject(error) : resolve()))
        clearTimeout(timer)
        state = 'stopped'
        process.stdin.destroy()
        return
      } else throw new Error('message')
    }
  } catch { fail() } finally {
    reading = false
    if (!failed && state !== 'stopped') process.stdin.resume()
  }
}
process.stdin.on('data', chunk => {
  if (failed || state === 'stopping' || bytes.length + chunk.length > 2 * (limit + 4)) return fail()
  bytes = Buffer.concat([bytes, chunk])
  void consume()
})
process.stdin.on('end', () => { if (state !== 'stopped') fail() })
process.stdin.on('error', fail)
process.stdout.on('error', fail)
process.stdout.on('close', () => { if (state !== 'stopped' && state !== 'stopping') fail() })
deadline()
