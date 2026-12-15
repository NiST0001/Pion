#!/usr/bin/env node
// Local production artifacts only. Candidate packaging and app launch have separate entrypoints.
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { lstatSync, realpathSync, renameSync, rmSync } from 'node:fs'
import { dirname, isAbsolute, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { buildNativeNode, createNativeNodeStage, ensureNativeOutputDirectory, nativeBuildRuntime,
  nativeCargoArguments, nativeCargoReport, nativeCreationArguments, nativeLocalDependency, nativeViteEntry, requireNativeNodeVersion } from './native-dev-runtime.mjs'

export function nativeBuildOptions(argv, { install = false } = {}) {
  const { creation = true, args } = nativeCreationArguments(argv)
  const options = { creation }
  for (let i = 0; i < args.length; i++) {
    const arg = args[i]
    if (install && arg === '--binary' && !options.binary) {
      const binary = args[++i]
      if (!binary || !isAbsolute(binary)) throw new Error('--binary 需要 GPUI 可执行文件的绝对路径')
      options.binary = binary
    } else if (!install && arg === '--node-only' && !options.nodeOnly) options.nodeOnly = true
    else throw new Error(`未知或重复的参数：${arg}，参见 --help`)
  }
  return options
}

async function buildBinary(root, creation) {
  const manifest = join(root, 'native/gpui/Cargo.toml')
  const { cargo, env } = nativeBuildRuntime(root)
  const report = nativeCargoReport(manifest)
  const child = spawn(cargo, [...nativeCargoArguments(manifest, { creation }), '--release', '--message-format=json-render-diagnostics'], {
    cwd: dirname(manifest), env, stdio: ['ignore', 'pipe', 'inherit']
  })
  createInterface({ input: child.stdout, crlfDelay: Infinity }).on('line', report.onLine)
  const [code, signal] = await once(child, 'close')
  if (code !== 0) throw new Error(`Cargo exited: ${signal ?? code}`)
  const { executable } = report.result()
  console.error(`[oneiron-build] Cargo release build ready: ${executable}`)
  return executable
}

/** Build the six entries together, so an installation never picks up old chunks from out/. */
export async function buildNativeArtifacts(root, stage, { nodeOnly = false, binary, creation = true } = {}) {
  requireNativeNodeVersion()
  nativeLocalDependency(root, nativeViteEntry)
  const executable = nodeOnly ? undefined : binary ?? await buildBinary(root, creation)
  process.env.NODE_ENV = 'production'
  process.env.npm_config_offline = 'true'
  const names = await buildNativeNode(root, stage, { production: true, creation })
  return { executable, names }
}

function publishNodeBuild(root, stage, names) {
  const main = join(root, 'out/main')
  ensureNativeOutputDirectory(main)
  for (const name of names) {
    const file = join(main, name)
    const stat = lstatSync(file, { throwIfNoEntry: false })
    if (stat && !stat.isFile()) throw new Error(`Unsafe build output: ${file}`)
  }
  // Replace only generated files. Keep old hashed chunks for existing consumers and leave other outputs alone.
  for (const name of names) renameSync(join(stage, 'main', name), join(main, name))
  console.error(`[oneiron-build] Node assets ready: ${main}`)
}

async function main(args) {
  if (args.length === 1 && ['--help', '-h'].includes(args[0])) {
    console.log(`Usage: node scripts/build-native.mjs [--node-only] [--with-creation | --without-creation]
Builds the local GPUI binary (Cargo release profile) and six Node entries with shared ESM in out/main.
Creation is included by default. --without-creation builds the base edition. --node-only skips Cargo.`)
  } else {
    const options = nativeBuildOptions(args)
    const root = realpathSync(join(dirname(fileURLToPath(import.meta.url)), '..'))
    const stage = createNativeNodeStage(root)
    try {
      const { names } = await buildNativeArtifacts(root, stage, options)
      publishNodeBuild(root, stage, names)
    } finally {
      rmSync(stage, { recursive: true, force: true })
    }
  }
}

if (import.meta.main ?? (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url))) {
  await main(process.argv.slice(2)).catch(error => {
    console.error(`[oneiron-build] ${error.message}`)
    process.exitCode = 1
  })
}
