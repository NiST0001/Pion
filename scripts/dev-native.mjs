#!/usr/bin/env node
// Development-only launcher. Uses an explicit Node executable, never Electron.
import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { nativeBuildRuntime, nativeCatalogArguments, nativeRuntimeConfig, nativeWorkspaceArguments } from './native-dev-runtime.mjs'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const args = process.argv.slice(2)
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
  const launch = nativeWorkspaceArguments(args, runtimeConfig)
  let executable = launch.binary
  if (!executable) {
    const build = nativeBuildRuntime(root, process.env, runtimeConfig)
    console.error(`[pion-native] offline Cargo cache: ${build.env.CARGO_HOME ?? 'default'}`)
    await run(build.cargo, ['build', '--offline', '--locked', '--manifest-path', manifest], build.env, join(root, 'native/gpui'))
    executable = join(build.target, 'debug/pion-native-dev')
  }
  if (!existsSync(executable)) throw new Error('Native binary missing; build it first or supply --binary')
  console.error('[pion-native] local GPUI composer with ray-traced glass; business backend paused')
  // Preserve platform/rendering settings and explicit UI accessibility preferences.
  // No SDK/auth or NODE_OPTIONS.
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => [
    'HOME', 'PATH', 'LANG', 'LC_ALL', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR',
    'XDG_DATA_DIRS', 'XDG_CONFIG_DIRS', 'FONTCONFIG_PATH', 'FONTCONFIG_FILE',
    'VK_ICD_FILENAMES', 'VK_DRIVER_FILES', 'DRI_PRIME', 'LIBGL_DRIVERS_PATH',
    'PION_NATIVE_REDUCED_MOTION', 'PION_NATIVE_FORCED_COLORS', 'PION_NATIVE_BACKGROUND_DIAGNOSTICS'
  ].includes(key)))
  await run(executable, ['--node', node, '--sidecar', sidecar, ...catalogArgs, ...launch.argv], env)
} catch (error) {
  console.error(`[pion-native] ${error.message}`)
  process.exitCode = 1
}
