#!/usr/bin/env node
// Local production artifacts only. Candidate packaging and app launch have separate entrypoints.
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { lstatSync, realpathSync, renameSync, rmSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildNativeNode, createNativeNodeStage, ensureNativeOutputDirectory, nativeBuildRuntime,
  nativeCargoArguments, nativeLocalDependency, nativeViteEntry, requireNativeNodeVersion } from './native-dev-runtime.mjs'

async function buildBinary(root) {
  const manifest = join(root, 'native/gpui/Cargo.toml')
  const { cargo, env, target } = nativeBuildRuntime(root)
  const child = spawn(cargo, [...nativeCargoArguments(manifest), '--release'], {
    cwd: dirname(manifest), env, stdio: ['ignore', 'inherit', 'inherit']
  })
  const [code, signal] = await once(child, 'close')
  if (code !== 0) throw new Error(`Cargo exited: ${signal ?? code}`)
  console.error(`[oneiron-build] Cargo release build ready (target directory: ${target})`)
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

try {
  const args = process.argv.slice(2)
  if (args.length === 1 && ['--help', '-h'].includes(args[0])) {
    console.log('Usage: node scripts/build-native.mjs [--node-only]\nBuilds the local GPUI binary (Cargo release profile) and six Node entries with shared ESM in out/main. --node-only skips Cargo.')
  } else {
    const nodeOnly = args.length === 1 && args[0] === '--node-only'
    if (args.length && !nodeOnly) throw new Error('Unknown argument; see --help')
    requireNativeNodeVersion()
    const root = realpathSync(join(dirname(fileURLToPath(import.meta.url)), '..'))
    nativeLocalDependency(root, nativeViteEntry)
    if (!nodeOnly) await buildBinary(root)
    process.env.NODE_ENV = 'production'
    process.env.npm_config_offline = 'true'
    const stage = createNativeNodeStage(root)
    try {
      const names = await buildNativeNode(root, stage, { production: true })
      publishNodeBuild(root, stage, names)
    } finally {
      rmSync(stage, { recursive: true, force: true })
    }
  }
} catch (error) {
  console.error(`[oneiron-build] ${error.message}`)
  process.exitCode = 1
}
