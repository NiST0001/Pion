import { test } from 'node:test'
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const entry = fileURLToPath(new URL('../../src/host/dev-sidecar.mjs', import.meta.url))
function frame(text) {
  const body = Buffer.from(text)
  const bytes = Buffer.alloc(body.length + 4)
  bytes.writeUInt32BE(body.length)
  body.copy(bytes, 4)
  return bytes
}
async function exchange(input, split = false, interactive = false) {
  const child = spawn(process.execPath, [entry], { env: {}, stdio: ['pipe', 'pipe', 'pipe'] })
  const chunks = []
  let length = 0
  child.stdout.on('data', chunk => {
    length += chunk.length
    if (length > 8192) child.kill()
    else chunks.push(chunk)
  })
  child.stderr.resume()
  child.stdin.on('error', () => {})
  const closed = new Promise((resolve, reject) => {
    child.once('error', reject)
    child.once('close', (code, signal) => resolve({ code, signal }))
  })
  const timeout = setTimeout(() => child.kill(), 8000)
  try {
    if (interactive) {
      let offset = 0
      child.stdout.on('data', () => {
        const data = Buffer.concat(chunks)
        if (data.length < offset + 4) return
        const end = offset + 4 + data.readUInt32BE(offset)
        if (data.length < end) return
        if (offset) child.stdin.end()
        else child.stdin.write(shutdown)
        offset = end
      })
      child.stdin.write(hello)
    } else if (split) {
      for (const byte of input) child.stdin.write(Buffer.from([byte]))
      child.stdin.end()
    } else child.stdin.end(input)
    const result = await closed
    const output = Buffer.concat(chunks)
    const messages = []
    let offset = 0
    while (offset < output.length) {
      assert.ok(offset + 4 <= output.length)
      const size = output.readUInt32BE(offset)
      assert.ok(size > 0 && size <= 4096 && offset + 4 + size <= output.length)
      messages.push(JSON.parse(output.subarray(offset + 4, offset + 4 + size)))
      offset += size + 4
    }
    return { ...result, messages }
  } finally { clearTimeout(timeout) }
}
const hello = frame('{"type":"hello","version":1}')
const shutdown = frame('{"type":"shutdown","version":1}')
test('diagnostics handshake and real close, fragmented or coalesced', async () => {
  for (const split of [false, true]) {
    const result = await exchange(Buffer.concat([hello, shutdown]), split)
    assert.equal(result.code, 0)
    assert.equal(result.signal, null)
    assert.deepEqual(result.messages, [
      { type: 'ready', version: 1, agentEnabled: false, mode: 'diagnostics' },
      { type: 'stopped', version: 1 }
    ])
  }
})
test('diagnostic parent closes stdin immediately after the shutdown acknowledgement', async () => {
  const result = await exchange(null, false, true)
  assert.equal(result.code, 0)
  assert.deepEqual(result.messages.map(m => m.type), ['ready', 'stopped'])
})

test('accepts alternate JSON formatting and extension fields', async () => {
  const result = await exchange(Buffer.concat([
    frame('{ "version": 1, "future": true, "type": "hello" }'),
    frame('{ "version": 1, "type": "shutdown", "extra": {} }')
  ]))
  assert.equal(result.code, 0)
  assert.deepEqual(result.messages.map(message => message.type), ['ready', 'stopped'])
})
test('accepts extension data larger than the retired private input limit', async () => {
  const result = await exchange(Buffer.concat([
    frame(JSON.stringify({ type: 'hello', version: 1, future: 'x'.repeat(20_000) })), shutdown
  ]))
  assert.equal(result.code, 0)
  assert.deepEqual(result.messages.map(message => message.type), ['ready', 'stopped'])
})

test('rejects invalid versions and business requests', async () => {
  for (const text of ['{"type":"hello","version":2}', '{"type":"hello","version":"1"}', '{"type":"prompt","text":"never dispatch"}']) {
    const result = await exchange(frame(text))
    assert.equal(result.code, 1)
    assert.deepEqual(result.messages, [])
  }
})
test('rejects zero-length frames, invalid UTF-8 and truncated EOF', async () => {
  for (const input of [Buffer.alloc(4), Buffer.from([0, 0, 32, 0]), Buffer.from([0, 0, 0, 1, 255]), hello.subarray(0, 7)]) {
    assert.equal((await exchange(input)).code, 1)
  }
})
