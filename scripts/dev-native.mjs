#!/usr/bin/env node
// Development-only launcher. Uses an explicit Node executable, never Electron.
import { spawn } from 'node:child_process'
import { existsSync, lstatSync, mkdirSync, mkdtempSync, realpathSync, rmSync, statSync } from 'node:fs'
import { dirname, isAbsolute, join, relative } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { nativeBuildRuntime, nativeCatalogArguments, nativeDefaultWorkspace, nativeNodeOutputs, nativeNodeTools, nativePionDirectories, nativeRuntimeConfig, nativeWorkspaceArguments } from './native-dev-runtime.mjs'

const root = realpathSync(join(dirname(fileURLToPath(import.meta.url)), '..'))
const args = process.argv.slice(2)
const manifest = join(root, 'native/gpui/Cargo.toml')
const sidecar = join(root, 'src/host/dev-sidecar.mjs')
const node = process.execPath
const log = message => console.error(`[pion-native] ${message}`)
const builds = new Set()
let interrupted, app
const interrupt = signal => {
  if (!interrupted) log(`收到 ${signal}，正在停止本次启动`)
  interrupted ??= signal
  for (const stop of builds) stop(signal)
  app?.kill(signal)
}
process.on('SIGINT', interrupt)
process.on('SIGTERM', interrupt)

function checkInterrupted() {
  if (interrupted) throw new Error(`Launch interrupted by ${interrupted}`)
}

// Separate Linux build groups so cancellation reaches Cargo/rustc, Vite/esbuild, etc.
// The native app keeps its original foreground/owner lifecycle.
async function runBuild(label, file, argv, env, cwd, onLine, onClose) {
  checkInterrupted()
  log(`${label}: starting`)
  const child = spawn(file, argv, { cwd, env, detached: true, stdio: ['ignore', onLine ? 'pipe' : 'inherit', 'inherit'] })
  let escalation, spawnError
  function signalGroup(signal) {
    if (!child.pid) return false
    try { process.kill(-child.pid, signal); return true } catch (error) {
      if (error.code === 'ESRCH') return false
      log(`${label}: process group status unknown (${error.code})`)
      return true
    }
  }
  function stop(signal = 'SIGTERM') {
    if (!escalation && signalGroup(signal)) escalation = setTimeout(() => signalGroup('SIGKILL'), 1500)
  }
  builds.add(stop)
  if (onLine) createInterface({ input: child.stdout, crlfDelay: Infinity }).on('line', onLine)
  child.once('error', error => { spawnError = error })
  child.once('exit', () => {
    // Build workers must not leave descendants holding an output pipe or writing the stage.
    if (signalGroup(0)) stop()
  })
  const [code, signal] = await new Promise(resolve => child.once('close', (...result) => resolve(result)))
  let groupAlive = signalGroup(0)
  if (groupAlive) {
    stop()
    for (let attempt = 0; groupAlive && attempt < 40; attempt++) {
      await delay(50)
      groupAlive = signalGroup(0)
    }
  }
  clearTimeout(escalation)
  builds.delete(stop)
  onClose?.(!groupAlive)
  if (spawnError || code !== 0 || groupAlive) {
    throw new Error(`${label}: ${spawnError?.message ?? (code !== 0 ? `exited ${signal ?? code}` : 'process group exit unconfirmed')}`)
  }
  checkInterrupted()
}

function binaryStamp(executable) {
  const info = statSync(executable, { bigint: true, throwIfNoEntry: false })
  return info?.isFile() ? `${info.dev}:${info.ino}:${info.size}:${info.mtimeNs}:${info.ctimeNs}` : undefined
}

async function cargoBinary(build) {
  let artifact, ambiguous = false, finished = false
  await runBuild('Cargo', build.cargo, ['build', '--offline', '--locked', '--manifest-path', manifest,
    '--bin', 'pion-native-dev', '--message-format=json-render-diagnostics'], build.env, dirname(manifest), line => {
    let message
    try { message = JSON.parse(line) } catch { console.error(line); return }
    if (message?.reason === 'compiler-message' && message.message?.rendered) process.stderr.write(message.message.rendered)
    if (message?.reason === 'build-finished') finished = message.success === true
    if (message?.reason === 'compiler-artifact' && message.manifest_path === manifest &&
        message.target?.name === 'pion-native-dev' && Array.isArray(message.target.kind) && message.target.kind.includes('bin') &&
        typeof message.executable === 'string' && isAbsolute(message.executable)) {
      ambiguous ||= !!artifact
      artifact = message
    }
  })
  const stamp = artifact && finished && !ambiguous && binaryStamp(artifact.executable)
  if (!stamp) throw new Error('Cargo: no unique current pion-native-dev executable reported')
  log(`Cargo: ready (${artifact.fresh ? 'incremental cache hit' : 'built'})`)
  return { executable: artifact.executable, stamp }
}

function localDependency(path) {
  const absolute = join(root, path)
  const resolved = relative(root, realpathSync(absolute))
  if (resolved === '..' || resolved.startsWith('../') || isAbsolute(resolved)) {
    throw new Error(`Expected dependency within this worktree: ${absolute}`)
  }
  return absolute
}

async function checkLocalChatDependencies() {
  const sdkPath = 'node_modules/@earendil-works/pi-coding-agent'
  const worktree = `'${root.replaceAll("'", "'\\''")}'`
  const reinstall = `From this worktree, run:\n  cd -- ${worktree} && npm ci --include=dev --ignore-scripts=false\nThen retry your launch.`
  for (const tool of nativeNodeTools) {
    try { localDependency(tool) } catch (error) { throw new Error(`Local build dependency unavailable: ${tool}. ${error.message}\n${reinstall}`) }
  }

  // Only the default sidecar uses this worktree's dependencies. Do not resolve through parent directories.
  const { checkSdkPatch } = await import('./apply-sdk-patches.mjs')
  try {
    const sdk = localDependency(sdkPath)
    // Keep the byte preflight local even if a file inside the package is linked out.
    for (const file of ['package.json', 'dist/modes/rpc/rpc-client.js', 'dist/modes/rpc/rpc-client.d.ts']) {
      localDependency(`${sdkPath}/${file}`)
    }
    await checkSdkPatch(sdk)
  } catch (error) {
    if (error.code === 'SDK_PATCH_PRISTINE') {
      throw new Error(`The Pi SDK host patch required for chat is missing. Apply it from this worktree:\n  cd -- ${worktree} && node scripts/apply-sdk-patches.mjs --sdk-dir ${sdkPath}\nThen retry your launch.`)
    }
    if (error.code === 'SDK_PATCH_MIXED') {
      throw new Error(`The Pi SDK host patch is incomplete. Reinstall the locked dependencies to restore both files.\n${reinstall}`)
    }
    if (error.code === 'ENOENT' || error.code === 'ENOTDIR') {
      throw new Error(`Local Pi SDK dependency missing or incomplete: ${error.path ?? sdkPath}.\n${reinstall}`)
    }
    throw new Error(`Pi SDK host patch check failed: ${error.message}`)
  }
}

function createBuildStage() {
  const out = join(root, 'out')
  try { mkdirSync(out) } catch (error) { if (error.code !== 'EEXIST') throw error }
  if (!lstatSync(out).isDirectory()) throw new Error(`Expected a local build directory without symlinks: ${out}`)
  return mkdtempSync(join(out, '.pion-native-build-'))
}

let stage, directories, stageQuiescent = true, launched = false, cleanExit = false
const pending = []
try {
  const runtimeConfig = nativeRuntimeConfig(root)
  const catalogArgs = nativeCatalogArguments(runtimeConfig)
  const launchConfig = { ...runtimeConfig,
    // Optional overrides only: the interactive service owns ordinary PTY and PATH notification defaults.
    nodePtyRoot: process.env.PION_NATIVE_NODE_PTY_ROOT ?? runtimeConfig.nodePtyRoot,
    externalOpener: process.env.PION_NATIVE_EXTERNAL_OPENER,
    notificationExecutable: process.env.PION_NATIVE_NOTIFICATION_EXECUTABLE ?? runtimeConfig.notificationExecutable,
    uiPreferences: runtimeConfig.uiPreferences ?? join(root, 'native/gpui/ui-preferences.local.json')
  }
  let usesDefaultWorkspace = false
  const launch = nativeWorkspaceArguments(args, launchConfig, () => { usesDefaultWorkspace = true; return [] })
  if (launch.binary && !existsSync(launch.binary)) throw new Error(`Explicit native binary missing: ${launch.binary}`)
  if (usesDefaultWorkspace || launch.mode === 'interactive' || launch.mode === 'read-only') {
    const [major, minor] = process.versions.node.split('.').map(Number)
    if (major < 22 || (major === 22 && minor < 19)) {
      throw new Error(`Native workspace requires Node >= 22.19 for the Pi SDK; found ${process.versions.node}`)
    }
  }
  if (usesDefaultWorkspace) {
    log('SDK preflight: checking local dependencies and host patch')
    await checkLocalChatDependencies()
    // Import only the SDK path helpers, not its entrypoint, settings manager or auth storage.
    const configEntry = localDependency('node_modules/@earendil-works/pi-coding-agent/dist/config.js')
    const { getAgentDir } = await import(pathToFileURL(configEntry))
    directories = nativePionDirectories(getAgentDir)
    log('SDK preflight: ready')
  }
  checkInterrupted()
  const build = launch.binary ? undefined : nativeBuildRuntime(root, process.env, runtimeConfig)
  if (usesDefaultWorkspace) stage = createBuildStage()
  if (build) log(`offline Cargo cache: ${build.env.CARGO_HOME ?? 'default'}`)
  const rust = build ? cargoBinary(build) : Promise.resolve({ executable: launch.binary })
  pending.push(rust)
  const backend = stage && (async () => {
    const worker = 'await (await import(process.argv[1])).buildNativeNode(process.cwd(), process.argv[2])'
    stageQuiescent = false
    await runBuild('Node backend', node, ['--input-type=module', '--eval', worker,
      new URL('./native-dev-runtime.mjs', import.meta.url).href, stage],
    { ...process.env, npm_config_offline: 'true' }, root, undefined, closed => { stageQuiescent = closed })
    const outputs = nativeNodeOutputs(stage)
    log('Node backend: ready')
    return outputs
  })()
  pending.push(backend)
  const [{ executable, stamp }, outputs] = await Promise.all(pending)
  checkInterrupted()
  if (outputs) {
    log('Using the regular Pion profile and Pi agent directory.')
    launch.argv.splice(1, 0, ...nativeDefaultWorkspace(outputs, directories))
  }
  console.error(`[pion-native] starting ${launch.mode === 'interactive' ? 'Pion development window' : launch.mode}`)
  // Interactive workspaces inherit the ordinary desktop/agent environment, as main does.
  // Diagnostics and read-only launches retain their minimal environment.
  const env = launch.mode === 'interactive' ? { ...process.env } : Object.fromEntries(Object.entries(process.env).filter(([key]) => [
    'HOME', 'PATH', 'LANG', 'LC_ALL', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR',
    'XDG_DATA_DIRS', 'XDG_CONFIG_DIRS', 'FONTCONFIG_PATH', 'FONTCONFIG_FILE',
    ...(usesDefaultWorkspace ? ['XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_CACHE_HOME', 'TMPDIR', 'SHELL'] : []),
    'VK_ICD_FILENAMES', 'VK_DRIVER_FILES', 'DRI_PRIME', 'LIBGL_DRIVERS_PATH',
    'PION_NATIVE_REDUCED_MOTION', 'PION_NATIVE_FORCED_COLORS', 'PION_FRAME_PROFILE'
  ].includes(key)))
  checkInterrupted()
  if (stamp && binaryStamp(executable) !== stamp) {
    throw new Error('Cargo: executable changed while preparing launch; use a separate CARGO_TARGET_DIR for each active worktree')
  }
  await new Promise((resolve, reject) => {
    app = spawn(executable, ['--node', node, '--sidecar', sidecar, ...catalogArgs, ...launch.argv], { cwd: root, env, stdio: 'inherit' })
    app.once('spawn', () => { launched = true })
    app.once('error', reject)
    app.once('close', (code, signal) => code === 0 ? resolve() : reject(new Error(`GPUI exited: ${signal ?? code}`)))
  })
  cleanExit = true
  checkInterrupted()
} catch (error) {
  log(error.message)
  if (builds.size) log('stopping remaining build processes')
  for (const stop of builds) stop()
  await Promise.allSettled(pending)
  process.exitCode = interrupted ? (interrupted === 'SIGINT' ? 130 : 143) : 1
} finally {
  process.off('SIGINT', interrupt)
  process.off('SIGTERM', interrupt)
  if (stage) {
    if (stageQuiescent && (!launched || cleanExit)) {
      try { rmSync(stage, { recursive: true, force: true }) } catch (error) {
        console.error(`[pion-native] temporary build retained at ${stage}: ${error.message}`)
      }
    } else {
      log(`build or application exit unconfirmed; temporary build retained at ${stage}`)
    }
  }
}
