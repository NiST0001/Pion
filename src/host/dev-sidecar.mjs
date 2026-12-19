// Diagnostics-only development endpoint. The launcher owns the inherited pipes.
// This bootstrap intentionally has no SDK, user-data, authentication or tool access.
import { TextDecoder } from 'node:util'

const limit = 0xffff_ffff // Four-byte wire length.
let state = 'hello'
let bytes = Buffer.alloc(0)
let reading = false
let failed = false
function fail() {
  if (failed) return
  failed = true
  state = 'failed'
  process.exitCode = 1
  process.stderr.write('Oneiron development sidecar: protocol or transport failed\n')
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
      const message = JSON.parse(text)
      if (state === 'hello' && message?.type === 'hello' && message.version === 1) {
        state = 'ready'
        await write({ type: 'ready', version: 1, agentEnabled: false, mode: 'diagnostics' })
      } else if (state === 'ready' && message?.type === 'shutdown' && message.version === 1 && bytes.length === 0) {
        state = 'stopping'
        await write({ type: 'stopped', version: 1 })
        // The parent closes stdin as soon as it reads STOPPED. The write callback
        // has drained our last frame; let process exit close the inherited pipe.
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
  if (failed || state === 'stopping') return fail()
  bytes = Buffer.concat([bytes, chunk])
  void consume()
})
process.stdin.on('end', () => { if (state !== 'stopping' && state !== 'stopped') fail() })
process.stdin.on('error', fail)
process.stdout.on('error', fail)
process.stdout.on('close', () => { if (state !== 'stopped' && state !== 'stopping') fail() })
