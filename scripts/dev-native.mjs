#!/usr/bin/env node
// Development-only launcher. Uses an explicit Node executable, never Electron.
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { dirname, isAbsolute, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { nativeBuildRuntime, nativeCatalogArguments, nativeRuntimeConfig } from './native-dev-runtime.mjs'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const args = process.argv.slice(2)
const probe = args.includes('--probe-only')
const binaryIndex = args.indexOf('--binary')
const binary = binaryIndex < 0 ? undefined : args[binaryIndex + 1]
const allowed = new Set(['--probe-only', '--binary', binary])
if (args.some(arg => !allowed.has(arg)) || (binaryIndex >= 0 && (!binary || !isAbsolute(binary)))) {
  throw new Error('Usage: node scripts/dev-native.mjs [--binary ABSOLUTE_BINARY] [--probe-only]')
}
const manifest = join(root, 'native/gpui/Cargo.toml')
const sidecar = join(root, 'src/host/dev-sidecar.mjs')
const node = process.execPath
function run(file, argv, env = process.env, cwd = root) {
  return new Promise((resolve, reject) => {
    const child = spawn(file, argv, { cwd, env, stdio: 'inherit', shell: false })
    child.once('error', reject)
    child.once('close', (code, signal) => code === 0 ? resolve() : reject(new Error(`${file} exited: ${signal ?? code}`)))
  })
}
try {
  const runtimeConfig = nativeRuntimeConfig(root)
  const catalogArgs = nativeCatalogArguments(runtimeConfig)
  let executable = binary
  if (!executable) {
    const build = nativeBuildRuntime(root, process.env, runtimeConfig)
    console.error(`[pion-native] offline Cargo cache: ${build.env.CARGO_HOME ?? 'default'}`)
    await run(build.cargo, ['build', '--offline', '--locked', '--manifest-path', manifest], build.env, join(root, 'native/gpui'))
    executable = join(build.target, 'debug/pion-native-dev')
  }
  if (!existsSync(executable)) throw new Error('Native binary missing; build it first or supply --binary')
  console.error('[pion-native] diagnostics-only development build; existing profiles and credentials are untouched')
  // Preserve only platform connection/rendering settings. No SDK/auth or NODE_OPTIONS.
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => [
    'HOME', 'PATH', 'LANG', 'LC_ALL', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR',
    'XDG_DATA_DIRS', 'XDG_CONFIG_DIRS', 'FONTCONFIG_PATH', 'FONTCONFIG_FILE',
    'VK_ICD_FILENAMES', 'VK_DRIVER_FILES', 'DRI_PRIME', 'LIBGL_DRIVERS_PATH'
  ].includes(key)))
  await run(executable, ['--node', node, '--sidecar', sidecar, ...catalogArgs, ...(probe ? ['--probe-only'] : [])], env)
} catch (error) {
  console.error(`[pion-native] ${error.message}`)
  process.exitCode = 1
}
