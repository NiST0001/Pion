import { createHash } from 'node:crypto'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { PassThrough } from 'node:stream'
import { beforeEach, expect, it, vi } from 'vitest'

const mock = vi.hoisted(() => ({ starts: 0, stops: 0, options: undefined as unknown, hashStream: undefined as PassThrough | undefined,
  getState: vi.fn() }))
vi.mock('node:fs', async (importOriginal) => {
  const original = await importOriginal<typeof import('node:fs')>()
  return { ...original, createReadStream: (...args: Parameters<typeof original.createReadStream>) => mock.hashStream ?? original.createReadStream(...args) }
})
vi.mock('@earendil-works/pi-coding-agent', () => ({
  RpcClient: class {
    static pionHostVersion: number | undefined = 1
    constructor(options: unknown) { mock.options = options }
    async start() { mock.starts++ }
    async stop() { mock.stops++ }
    getState() { return mock.getState() }
  }
}))
import { RpcClient } from '@earendil-works/pi-coding-agent'
import { createNodeAgentRuntime } from '../../../../src/host/agent-runtime'
import { selectNodeExecutable } from '../../../../src/host/node-runtime-paths'

beforeEach(() => { mock.starts = 0; mock.stops = 0; mock.hashStream = undefined; (RpcClient as typeof RpcClient & { pionHostVersion?: number }).pionHostVersion = 1 })

it('defers filesystem checks to start, binds selected paths and forwards the private pipe', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'pion-node-runtime-'))
  try {
    const entry = join(dir, 'entry.mjs')
    let selections = 0
    const runtime = createNodeAgentRuntime(() => { selections++; return { nodeExecutable: process.execPath, cliPath: entry } })
    expect(selections).toBe(0)
    const onHostPipe = vi.fn()
    const env = { PI_CODING_AGENT_DIR: '/fixture/sdk', CUSTOM_PROVIDER_TOKEN: 'fixture-only',
      HTTPS_PROXY: 'http://fixture.invalid', WAYLAND_DISPLAY: 'wayland-fixture' }
    const client = runtime.createClient({ cwd: dir, cliPath: '/ignored', onHostPipe, env })
    expect(mock.options).toMatchObject({ nodeExecutable: process.execPath, cliPath: entry, onHostPipe, env })
    expect((mock.options as { env: unknown }).env).toBe(env)
    await expect(client.start()).rejects.toThrow()
    expect(mock.starts).toBe(0)
    await writeFile(entry, '')
    expect(runtime.didNotSpawn?.(client)).toBe(true)
    await client.start()
    expect(mock.starts).toBe(1)
    expect(runtime.didNotSpawn?.(client)).toBe(false)
    expect(runtime.cliPath()).toBe(entry)
  } finally { await rm(dir, { recursive: true, force: true }) }
})

it('normalizes only Pi’s no-model sentinel before send admission', async () => {
  const client = createNodeAgentRuntime({ nodeExecutable: process.execPath, cliPath: process.execPath }).createClient({})
  const receipt = { sessionId: 'session', isStreaming: false, isCompacting: false }
  const model = { id: 'unknown', name: 'unknown', provider: 'unknown', api: 'unknown', baseUrl: '',
    reasoning: false, input: [], cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: 0, maxTokens: 0 }
  const raw = Object.freeze({ ...receipt, model })
  mock.getState.mockResolvedValueOnce(raw)
  expect(await client.getState()).toStrictEqual({ ...receipt, model: undefined })
  expect(raw.model).toBe(model)
  const configured = { ...receipt, model: { ...model, api: 'openai-completions', baseUrl: 'http://127.0.0.1:1/v1', contextWindow: 4096, maxTokens: 512 } }
  mock.getState.mockResolvedValueOnce(configured)
  expect(await client.getState()).toBe(configured)
  const failure = new Error('state receipt missing')
  mock.getState.mockRejectedValueOnce(failure)
  await expect(client.getState()).rejects.toBe(failure)
})

it('selects explicit development or packaged resources paths without probing', () => {
  expect(selectNodeExecutable({ packaged: false, developmentExecutable: '/opt/node' })).toBe('/opt/node')
  expect(() => selectNodeExecutable({ packaged: false })).toThrow('PION_NODE_EXECUTABLE')
  expect(() => selectNodeExecutable({ packaged: false, developmentExecutable: 'node' })).toThrow()
  expect(selectNodeExecutable({ packaged: true, resourcesPath: '/resources', developmentExecutable: '/ignored', platform: 'linux' })).toBe(join('/resources', 'node/bin/node'))
  expect(selectNodeExecutable({ packaged: true, resourcesPath: '/resources', platform: 'win32' })).toBe(join('/resources', 'node/node.exe'))
  expect(() => selectNodeExecutable({ packaged: true, resourcesPath: 'relative' })).toThrow()
})

it('verifies an explicitly supplied executable hash only at start', async () => {
  const hash = createHash('sha256').update(await readFile(process.execPath)).digest('hex')
  const paths = { nodeExecutable: process.execPath, cliPath: process.execPath }
  await createNodeAgentRuntime({ ...paths, nodeSha256: hash }).createClient({}).start()
  expect(mock.starts).toBe(1)
  await expect(createNodeAgentRuntime({ ...paths, nodeSha256: '0'.repeat(64) }).createClient({}).start()).rejects.toThrow('sha256 mismatch')
  await expect(createNodeAgentRuntime({ ...paths, nodeSha256: 'bad' }).createClient({}).start()).rejects.toThrow('Invalid Node sha256')
  expect(mock.starts).toBe(1)
})

it('retires during asynchronous hash preflight without spawning and preserves the receipt', async () => {
  const bytes = Buffer.from('controlled preflight')
  const stream = new PassThrough()
  mock.hashStream = stream
  const runtime = createNodeAgentRuntime({
    nodeExecutable: process.execPath,
    cliPath: process.execPath,
    nodeSha256: createHash('sha256').update(bytes).digest('hex')
  })
  const client = runtime.createClient({})
  const other = runtime.createClient({})
  expect(runtime.didNotSpawn?.(client)).toBe(true)
  const start = client.start()
  const rejected = expect(start).rejects.toThrow('retired during preflight')
  await client.stop()
  expect(mock.stops).toBe(1)
  expect(runtime.didNotSpawn?.(client)).toBe(true)
  stream.end(bytes)
  await rejected
  expect(mock.starts).toBe(0)
  expect(runtime.didNotSpawn?.(client)).toBe(true)
  await expect(client.start()).rejects.toThrow('retired before start')
  expect(runtime.didNotSpawn?.(other)).toBe(true)
  mock.hashStream = undefined
})

it('rejects unpatched SDK, relative paths and non-files before spawning', async () => {
  const marker = RpcClient as unknown as { pionHostVersion: number | undefined }
  marker.pionHostVersion = undefined
  await expect(createNodeAgentRuntime({ nodeExecutable: process.execPath, cliPath: process.execPath }).createClient({}).start()).rejects.toThrow('capability')
  marker.pionHostVersion = 1
  for (const paths of [
    { nodeExecutable: 'node', cliPath: process.execPath },
    { nodeExecutable: process.execPath, cliPath: '/invalid\0entry' },
    { nodeExecutable: tmpdir(), cliPath: process.execPath }
  ]) await expect(createNodeAgentRuntime(paths).createClient({}).start()).rejects.toThrow()
  expect(mock.starts).toBe(0)
})
