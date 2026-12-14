import { createHash } from 'node:crypto'
import { readFile, writeFile } from 'node:fs/promises'
import { realpathSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

// Only the pinned published files are accepted. The script performs no downloads.
const sdkName = '@earendil-works/pi-coding-agent'
// The published 1.4.0, 1.5.2 and 1.10.0 RPC implementation and declaration are byte-identical.
export const isSupportedSdkVersion = (version) => version === '1.4.0' || version === '1.5.2' || version === '1.10.0'
const specs = [
  { name: 'rpc-client.js', hash: '6cbb7d183db13468af61af733013a97ee6f5547ccd44edb1f85647f8bd6f218c', edits: [
    ['export class RpcClient {\n', 'export class RpcClient {\n    static pionHostVersion = 1;\n'],
    ['const childProcess = spawn("node", [cliPath, ...args], {', 'const childProcess = spawn(this.options.nodeExecutable === undefined ? "node" : this.options.nodeExecutable, [cliPath, ...args], {'],
    ['            stdio: ["pipe", "pipe", "pipe"],\n', '            stdio: this.options.onHostPipe === undefined ? ["pipe", "pipe", "pipe"] : ["pipe", "pipe", "pipe", "pipe"],\n            shell: false,\n'],
    ['        // Set up strict JSONL reader for stdout.\n', '        if (this.options.onHostPipe !== undefined) {\n            const hostPipe = childProcess.stdio[3];\n            if (!hostPipe)\n                throw new Error("Agent host pipe missing");\n            this.options.onHostPipe(hostPipe);\n        }\n        // Set up strict JSONL reader for stdout.\n']
  ] },
  { name: 'rpc-client.d.ts', hash: '85ec53b3f019e0176bdbb8f843a213d8ae8aa0bba937dce40291e1315b762b1b', edits: [
    ['import type { AgentMessage, ThinkingLevel }', 'import type { Duplex } from "node:stream";\nimport type { AgentMessage, ThinkingLevel }'],
    ['    cliPath?: string;\n', '    cliPath?: string;\n    /** Node executable (default: resolves "node" via the inherited PATH) */\n    nodeExecutable?: string;\n    /** Receives the private fourth stdio pipe when explicitly requested. */\n    onHostPipe?: (stream: Duplex) => void;\n'],
    ['export declare class RpcClient {\n', 'export declare class RpcClient {\n    static readonly pionHostVersion = 1;\n']
  ] }
]
const digest = (value) => createHash('sha256').update(value).digest('hex')
const mixed = (message) => Object.assign(new Error(message), { code: 'SDK_PATCH_MIXED' })

async function inspectSdkPatch(sdkDir, expectedVersion, readBytes = readFile) {
  const pkg = JSON.parse((await readBytes(join(sdkDir, 'package.json'))).toString('utf8'))
  if (pkg?.name !== sdkName || !isSupportedSdkVersion(pkg.version) || (expectedVersion !== undefined && pkg.version !== expectedVersion)) {
    throw new Error('Unsupported SDK package or version')
  }
  const rpcDir = join(sdkDir, 'dist/modes/rpc')
  const files = await Promise.all(specs.map(async (spec) => {
    const path = join(rpcDir, spec.name)
    return { ...spec, path, bytes: await readBytes(path) }
  }))
  // Verify the pinned pristine hash, then compare the original bytes to both exact forms.
  const states = files.map((file) => {
    let pristine = file.bytes.toString('utf8')
    for (const [before, after] of file.edits) {
      if (pristine.split(after).length === 2) pristine = pristine.replace(after, before)
    }
    if (digest(pristine) !== file.hash) throw new Error(`Unknown SDK file: ${file.name}`)
    let patched = pristine
    for (const [before, after] of file.edits) {
      if (patched.split(before).length !== 2) throw new Error(`Unexpected SDK layout: ${file.name}`)
      patched = patched.replace(before, after)
    }
    if (file.bytes.equals(Buffer.from(pristine))) return { file, state: 'pristine', patched }
    if (file.bytes.equals(Buffer.from(patched))) return { file, state: 'patched', patched }
    throw mixed(`Partially patched SDK file: ${file.name}`)
  })
  if (states.some((entry) => entry.state !== states[0].state)) throw mixed('SDK files are partially patched')
  return states
}

// A packaging verifier can supply bytes from its already-verified file snapshots.
export async function checkSdkPatch(sdkDir, expectedVersion, readBytes) {
  const states = await inspectSdkPatch(sdkDir, expectedVersion, readBytes)
  if (states[0].state === 'pristine') {
    throw Object.assign(new Error('Oneiron SDK host patch is not applied'), { code: 'SDK_PATCH_PRISTINE' })
  }
}

async function main(args) {
  const usage = 'Usage: node scripts/apply-sdk-patches.mjs [--check] [--sdk-dir <package-directory>]'
  let check = false, sdkDir
  for (let i = 0; i < args.length; i++) {
    if (args[i] === '--check' && !check) check = true
    else if (args[i] === '--sdk-dir' && sdkDir === undefined && args[i + 1] && !args[i + 1].startsWith('--')) sdkDir = resolve(args[++i])
    else throw new Error(usage)
  }
  const resolveSdkDir = () => sdkDir ?? dirname(dirname(fileURLToPath(import.meta.resolve(sdkName))))
  if (check) {
    try {
      await checkSdkPatch(resolveSdkDir())
      console.log('Oneiron SDK host patch verified')
    } catch (error) {
      console.error(`[sdk-patch] ${error.message}`)
      process.exitCode = 1
    }
    return
  }

  const states = await inspectSdkPatch(resolveSdkDir())
  // Apply only to a fully pristine set; never repair a mixed set.
  if (states[0].state === 'pristine') {
    for (const entry of states) await writeFile(entry.file.path, entry.patched)
    console.log('Applied Oneiron SDK host patch')
  } else console.log('Oneiron SDK host patch already applied')
}

if (import.meta.main ?? (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url))) {
  await main(process.argv.slice(2))
}
