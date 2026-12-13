import { execFile } from 'node:child_process'
import { chmod, copyFile, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import { runInNewContext } from 'node:vm'
import { expect, it } from 'vitest'
import { preparePatchedRpcFixture } from '../support/sdk-rpc-patch-fixture'

it('applies the candidate to the locked SDK and passes the chosen executable directly to spawn', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-sdk-node-patch-'))
  try {
    const { target, version } = await preparePatchedRpcFixture(root)
    expect(version).toMatchObject({ name: '@earendil-works/pi-coding-agent', version: expect.stringMatching(/^(1\.4\.0|1\.5\.2|1\.10\.0)$/u) })

    const source = await readFile(join(target, 'rpc-client.js'), 'utf8')
    const declaration = await readFile(join(target, 'rpc-client.d.ts'), 'utf8')
    expect(declaration).toContain('nodeExecutable?: string;')
    expect(declaration).toContain('onHostPipe?: (stream: Duplex) => void;')
    expect(declaration).toContain('static readonly pionHostVersion = 1;')
    const childImport = 'import { spawn } from "node:child_process";'
    const jsonlImport = 'import { attachJsonlLineReader, serializeJsonLine } from "./jsonl.js";'
    expect(source).toContain(childImport)
    expect(source).toContain(jsonlImport)
    expect(source).toContain('export class RpcClient {')
    const executable = `${source.replace(childImport, '').replace(jsonlImport, '').replace('export class RpcClient {', 'class RpcClient {')}\n;globalThis.PatchedRpcClient = RpcClient;\n`
    const calls: Array<{ file: unknown; args: string[]; options: Record<string, unknown> }> = []
    const sandbox = {
      spawn: (file: unknown, args: string[], options: Record<string, unknown>) => {
        if (typeof file !== 'string' || file.length === 0) throw new TypeError('invalid executable')
        calls.push({ file, args, options })
        return { exitCode: null, signalCode: null, stderr: { on() {} }, stdin: { on() {} }, stdout: {}, stdio: [null, null, null, { fixture: true }], once() {} }
      },
      attachJsonlLineReader: () => () => undefined,
      serializeJsonLine: () => '',
      process: { env: { PATH: '/system/path', EXISTING: 'old' }, stderr: { write() {} } },
      setTimeout: (callback: () => void) => { callback(); return 1 },
      clearTimeout: () => undefined,
      PatchedRpcClient: undefined as unknown as new (options: Record<string, unknown>) => { start(): Promise<void> }
    }
    runInNewContext(executable, sandbox)
    const options = { cliPath: '/fixture/entry.mjs', cwd: '/fixture/work', provider: 'provider', model: 'model', args: ['--flag', 'value'], env: { EXISTING: 'new', EXTRA: 'value' } }
    await new sandbox.PatchedRpcClient(options).start()
    await new sandbox.PatchedRpcClient({ ...options, nodeExecutable: '/fixture/runtime dir/node-测试' }).start()
    await new sandbox.PatchedRpcClient({ ...options, nodeExecutable: 'C:\\Pion App\\node.exe' }).start()
    await expect(new sandbox.PatchedRpcClient({ ...options, nodeExecutable: null }).start()).rejects.toThrow('invalid executable')
    expect((sandbox.PatchedRpcClient as unknown as { pionHostVersion: number }).pionHostVersion).toBe(1)
    const received: unknown[] = []
    await new sandbox.PatchedRpcClient({ ...options, onHostPipe: (stream: unknown) => received.push(stream) }).start()
    expect(received).toEqual([{ fixture: true }])
    const failure = new sandbox.PatchedRpcClient({ ...options, onHostPipe: () => { throw new Error('host pipe failed') } })
    await expect(failure.start()).rejects.toThrow('host pipe failed')
    expect((failure as unknown as { process: unknown }).process).toBeTruthy()
    expect(calls.map((call) => call.file)).toEqual(['node', '/fixture/runtime dir/node-测试', 'C:\\Pion App\\node.exe', 'node', 'node'])
    for (const [index, call] of calls.entries()) {
      expect(Array.from(call.args)).toEqual(['/fixture/entry.mjs', '--mode', 'rpc', '--provider', 'provider', '--model', 'model', '--flag', 'value'])
      expect(call.options).toMatchObject({ cwd: '/fixture/work', env: { PATH: '/system/path', EXISTING: 'new', EXTRA: 'value' }, shell: false })
      expect(Array.from(call.options.stdio as string[])).toEqual(index < 3 ? ['pipe', 'pipe', 'pipe'] : ['pipe', 'pipe', 'pipe', 'pipe'])
    }
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})

it('preflights the pinned files, applies idempotently, and rejects mixed or unknown inputs', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-sdk-patch-script-'))
  try {
    const sdk = dirname(dirname(fileURLToPath(import.meta.resolve('@earendil-works/pi-coding-agent'))))
    const { target } = await preparePatchedRpcFixture(root)
    const packageDir = join(root, 'node_modules/@earendil-works/pi-coding-agent')
    await copyFile(join(sdk, 'package.json'), join(packageDir, 'package.json'))
    // copyFile preserves a read-only SDK's mode; only this fresh private copy is mutable.
    await chmod(join(packageDir, 'package.json'), 0o600)
    await promisify(execFile)('git', ['apply', '--reverse', '--', join(process.cwd(), 'patches/pi-coding-agent-1.4.0-node-executable.patch')], { cwd: root })
    const pristineDeclaration = await readFile(join(target, 'rpc-client.d.ts'), 'utf8')
    const run = () => promisify(execFile)(process.execPath, [join(process.cwd(), 'scripts/apply-sdk-patches.mjs'), '--sdk-dir', packageDir])
    expect((await run()).stdout).toContain('Applied')
    expect((await run()).stdout).toContain('already applied')
    const js = await readFile(join(target, 'rpc-client.js'), 'utf8')
    const ts = await readFile(join(target, 'rpc-client.d.ts'), 'utf8')
    await writeFile(join(target, 'rpc-client.d.ts'), pristineDeclaration)
    await expect(run()).rejects.toThrow('SDK files are partially patched')
    expect(await readFile(join(target, 'rpc-client.js'), 'utf8')).toBe(js)
    await writeFile(join(target, 'rpc-client.d.ts'), ts)
    await writeFile(join(packageDir, 'package.json'), JSON.stringify({ name: '@earendil-works/pi-coding-agent', version: 'unknown' }))
    await expect(run()).rejects.toThrow('Unsupported SDK package or version')
    expect(await readFile(join(target, 'rpc-client.d.ts'), 'utf8')).toBe(ts)
  } finally { await rm(root, { recursive: true, force: true }) }
})
