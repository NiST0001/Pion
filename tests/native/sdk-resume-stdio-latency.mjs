// Opt-in synthetic SDK transport probe. No SDK Agent, profile, model or auth.
// node tests/native/sdk-resume-stdio-latency.mjs [--host] 64 244
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { performance } from 'node:perf_hooks'
import { fileURLToPath } from 'node:url'
import { RpcClient } from '../../node_modules/@earendil-works/pi-coding-agent/dist/modes/rpc/rpc-client.js'

if (process.env.PION_SYNTHETIC_RPC_MIB) {
  const mib = Number(process.env.PION_SYNTHETIC_RPC_MIB)
  const entries = Array.from({ length: mib }, (_, i) => ({ id: String(i), parentId: i ? String(i - 1) : null,
    type: 'message', message: { role: 'toolResult', content: [{ type: 'text', text: 'x'.repeat(1024 * 1024) }] } }))
  // A partial record arrives during SDK start's 100 ms await. A late reader swap loses it.
  process.stdout.write('{"type":"synthetic_ready","text":"启动😀')
  let first = true
  const input = createInterface({ input: process.stdin })
  input.on('line', line => {
    if (first) { first = false; process.stdout.write('\\u2028\\u2029"}\n') }
    const command = JSON.parse(line)
    if (process.env.PION_SYNTHETIC_RPC_HOLD) return
    const start = performance.now()
    const value = command.type === 'get_entries' ? { entries, leafId: String(mib - 1) } : { synthetic: true }
    const output = JSON.stringify({ type: 'response', id: command.id, command: command.type, success: true, data: value }) + '\n'
    process.stderr.write(JSON.stringify({ command: command.type, bytes: Buffer.byteLength(output), stringifyMs: performance.now() - start }) + '\n')
    process.stdout.write(output)
  })
  input.on('close', () => process.stdout.end())
} else {
  const host = process.argv.includes('--host')
  let runtime
  if (host) {
    // Bundle the real production factory, leaving its installed SDK import intact.
    const { build } = await import('esbuild')
    const result = await build({ entryPoints: [fileURLToPath(new URL('../../src/host/agent-runtime.ts', import.meta.url))],
      bundle: true, write: false, platform: 'node', format: 'esm', packages: 'external', plugins: [{
        name: 'installed-sdk', setup(build) {
          build.onResolve({ filter: /^@earendil-works\/pi-coding-agent$/ }, () => ({
            path: import.meta.resolve('@earendil-works/pi-coding-agent'), external: true
          }))
        }
      }] })
    const { createNodeAgentRuntime } = await import(`data:text/javascript;base64,${Buffer.from(result.outputFiles[0].text).toString('base64')}`)
    runtime = createNodeAgentRuntime({ nodeExecutable: process.execPath, cliPath: fileURLToPath(import.meta.url) })
  }
  for (const mib of process.argv.slice(2).filter(arg => arg !== '--host').map(Number)) {
    let hostPipe
    const options = { cliPath: fileURLToPath(import.meta.url), cwd: process.cwd(),
      env: { PION_SYNTHETIC_RPC_MIB: String(mib) }, onHostPipe: stream => { hostPipe = stream } }
    const client = host ? runtime.createClient(options) : new RpcClient(options)
    const events = []
    client.onEvent(event => events.push(event))
    await client.start()
    const child = client.process
    assert.equal(child.stdio[3], hostPipe)
    assert.equal(child.stdout.listenerCount('data'), 1)
    let bytes = 0, chunks = 0, maxGapMs = 0, last = performance.now(), parseMs = 0, lineBytes = 0
    child.stdout.on('data', data => { bytes += data.length; chunks++ })
    const original = client.handleLine.bind(client)
    client.handleLine = line => {
      const start = performance.now()
      lineBytes += Buffer.byteLength(line)
      original(line)
      parseMs += performance.now() - start
    }
    const tick = setInterval(() => { const now = performance.now(); maxGapMs = Math.max(maxGapMs, now - last); last = now }, 10)
    const start = performance.now()
    const outcomes = []
    const observe = (name, promise) => promise.then(value => { outcomes.push({ name, ok: true, ms: performance.now() - start,
      ...(name === 'entries' ? { entries: value.entries.length } : {}) }) }, error => {
      outcomes.push({ name, ok: false, ms: performance.now() - start, error: error.message })
    })
    // The small State command is independent; shared stdout may still delay it.
    const entries = observe('entries', client.getEntries())
    const state = observe('state', client.getState())
    const closed = once(child, 'close')
    child.stdin.end()
    await Promise.all([entries, state, closed])
    clearInterval(tick)
    assert.deepEqual(events, [{ type: 'synthetic_ready', text: '启动😀\u2028\u2029' }])
    console.log(JSON.stringify({ mib, host, elapsedMs: performance.now() - start, bytes, chunks, lineBytes, parseMs,
      maxGapMs, outcomes, peer: client.getStderr().trim().split('\n').map(line => JSON.parse(line)) }))
    if (host) assert.ok(outcomes.every(outcome => outcome.ok), 'production factory commands must finish within SDK timeout')
  }
  if (host) {
    const client = runtime.createClient({ cwd: process.cwd(),
      env: { PION_SYNTHETIC_RPC_MIB: '1', PION_SYNTHETIC_RPC_HOLD: '1' } })
    await client.start()
    const child = client.process
    const closed = once(child, 'close')
    const pending = client.getEntries().then(() => assert.fail('held command unexpectedly resolved'), error => error)
    const detach = client.stopReadingStdout
    const endListeners = child.stdout.listenerCount('end')
    assert.equal(typeof detach, 'function')
    await client.stop()
    await closed
    assert.match((await pending).message, /Agent process exited/)
    assert.equal(child.stdout.listenerCount('data'), 0)
    assert.equal(child.stdout.listenerCount('end'), endListeners - 1)
    assert.equal(client.stopReadingStdout, null)
    assert.equal(client.process, null)
    console.log(JSON.stringify({ host, lifecycle: 'SDK stop: pending rejection, reader detach, actual Child close' }))
  }
}
