import { createHash } from 'node:crypto'
import { readFile, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

// Only the pinned published files are accepted. The script performs no downloads.
const args = process.argv.slice(2)
if (args.length !== 0 && (args.length !== 2 || args[0] !== '--sdk-dir')) {
  throw new Error('Usage: node scripts/apply-sdk-patches.mjs [--sdk-dir <package-directory>]')
}
const sdkDir = args.length ? resolve(args[1]) : dirname(dirname(fileURLToPath(import.meta.resolve('@earendil-works/pi-coding-agent'))))
const pkg = JSON.parse(await readFile(join(sdkDir, 'package.json'), 'utf8'))
if (pkg.name !== '@earendil-works/pi-coding-agent' || pkg.version !== '1.4.0') throw new Error('Unsupported SDK package or version')
const rpcDir = join(sdkDir, 'dist/modes/rpc')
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
const files = await Promise.all(specs.map(async (spec) => ({ ...spec, path: join(rpcDir, spec.name), contents: await readFile(join(rpcDir, spec.name), 'utf8') })))
// Transform either fully pristine or fully patched content; never repair a mixed set.
const states = files.map((file) => {
  let pristine = file.contents
  for (const [before, after] of file.edits) {
    if (pristine.split(after).length === 2) pristine = pristine.replace(after, before)
  }
  if (digest(pristine) !== file.hash) throw new Error(`Unknown SDK file: ${file.name}`)
  let patched = pristine
  for (const [before, after] of file.edits) {
    if (patched.split(before).length !== 2) throw new Error(`Unexpected SDK layout: ${file.name}`)
    patched = patched.replace(before, after)
  }
  if (file.contents === pristine) return { file, state: 'pristine', patched }
  if (file.contents === patched) return { file, state: 'patched', patched }
  throw new Error(`Partially patched SDK file: ${file.name}`)
})
if (states.some((entry) => entry.state !== states[0].state)) throw new Error('SDK files are partially patched')
if (states[0].state === 'pristine') {
  for (const entry of states) await writeFile(entry.file.path, entry.patched)
  console.log('Applied Pion SDK host patch')
} else console.log('Pion SDK host patch already applied')
