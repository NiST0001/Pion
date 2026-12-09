#!/usr/bin/env node
// Development-only launcher. Uses an explicit Node executable, never Electron.
import { spawn } from 'node:child_process'
import { existsSync, realpathSync, statSync } from 'node:fs'
import { dirname, isAbsolute, join } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { nativeBuildRuntime, nativeCargoArguments, nativeCatalogArguments, nativeDefaultWorkspace,
  nativeEsbuildOverride, nativeLocalDependency, nativePionDirectories, nativeRuntimeConfig, nativeViteEntry,
  nativeWorkspaceArguments, requireNativeNodeVersion } from './native-dev-runtime.mjs'
import { nativeDevInputs, ownNativeDevStage, preparedNativeDevOutputs, restoreNativeDevCache } from './native-dev-cache.mjs'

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
  await runBuild('Cargo', build.cargo, [...nativeCargoArguments(manifest), '--message-format=json-render-diagnostics'],
    build.env, dirname(manifest), line => {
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

function localFile(path) {
  const file = nativeLocalDependency(root, path)
  if (!statSync(file).isFile()) throw new Error(`Expected a regular file: ${file}`)
  return file
}

function nodeInputSnapshot() {
  try { return nativeDevInputs(root) } catch (error) {
    throw new Error(`Native Node build input check failed: ${error.message}`)
  }
}

async function checkLocalChatDependencies() {
  const sdkPath = 'node_modules/@earendil-works/pi-coding-agent'
  const worktree = `'${root.replaceAll("'", "'\\''")}'`
  const reinstall = `From this worktree, run:\n  cd -- ${worktree} && npm ci --include=dev --ignore-scripts=false\nThen retry your launch.`
  try { localFile(nativeViteEntry) } catch (error) {
    throw new Error(`Local build dependency unavailable: ${nativeViteEntry}. ${error.message}\n${reinstall}`)
  }

  function sdkCheckError(error) {
    if (error.code === 'SDK_PATCH_PRISTINE') {
      return new Error(`The Pi SDK host patch required for chat is missing. Apply it from this worktree:\n  cd -- ${worktree} && node scripts/apply-sdk-patches.mjs --sdk-dir ${sdkPath}\nThen retry your launch.`)
    }
    if (error.code === 'SDK_PATCH_MIXED') {
      return new Error(`The Pi SDK host patch is incomplete. Reinstall the locked dependencies to restore both files.\n${reinstall}`)
    }
    if (error.code === 'ENOENT' || error.code === 'ENOTDIR') {
      return new Error(`Local Pi SDK dependency missing or incomplete: ${error.path ?? sdkPath}.\n${reinstall}`)
    }
    return new Error(`Pi SDK host patch check failed: ${error.message}`)
  }

  // Only the default sidecar uses this worktree's dependencies. Do not resolve through parent directories.
  let sdk, patchEntry, configEntry
  try {
    sdk = nativeLocalDependency(root, sdkPath)
    // Keep the byte preflight local even if a file inside the package is linked out.
    for (const file of ['package.json', 'dist/modes/rpc/rpc-client.js', 'dist/modes/rpc/rpc-client.d.ts']) {
      localFile(`${sdkPath}/${file}`)
    }
    patchEntry = localFile('scripts/apply-sdk-patches.mjs')
    configEntry = localFile(`${sdkPath}/dist/config.js`)
  } catch (error) { throw sdkCheckError(error) }

  // Capture the inputs before the asynchronous patch check; report snapshot errors separately.
  const inputs = nodeInputSnapshot()
  try {
    const { checkSdkPatch } = await import(pathToFileURL(patchEntry))
    await checkSdkPatch(sdk)
  } catch (error) { throw sdkCheckError(error) }
  return { inputs, configEntry }
}

let stage, directories, inputs, cacheKey, esbuild, stageQuiescent = true, launched = false, cleanExit = false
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
  if (usesDefaultWorkspace || launch.mode === 'interactive' || launch.mode === 'read-only') requireNativeNodeVersion()
  if (usesDefaultWorkspace) {
    log('SDK preflight: checking local dependencies and host patch')
    const checked = await checkLocalChatDependencies()
    inputs = checked.inputs
    log('SDK preflight: ready')
    esbuild = nativeEsbuildOverride(root, process.env.ESBUILD_BINARY_PATH)
    const skipReason = esbuild ? 'explicit ESBUILD_BINARY_PATH' : inputs.skipReason
    if (skipReason) log(`Node backend: bypassing cache (${skipReason})`)
    else cacheKey = inputs.snapshot
    // Import only the SDK path helpers, not its entrypoint, settings manager or auth storage.
    const { getAgentDir } = await import(pathToFileURL(checked.configEntry))
    directories = nativePionDirectories(getAgentDir)
  }
  checkInterrupted()
  const build = launch.binary ? undefined : nativeBuildRuntime(root, process.env, runtimeConfig)
  if (usesDefaultWorkspace) {
    stage = ownNativeDevStage(root)
    if (stage.fallback) log(`Node backend: using private staging under ${stage.out}`)
  }
  if (build) log(`offline Cargo cache: ${build.env.CARGO_HOME ?? 'default'}`)
  const rust = build ? cargoBinary(build) : Promise.resolve({ executable: launch.binary })
  pending.push(rust)
  const backend = stage && (async () => {
    const cacheHit = !!cacheKey && restoreNativeDevCache(stage, cacheKey)
    if (!cacheHit) {
      stage.check()
      const worker = 'await (await import(process.argv[1])).buildNativeDevStage(process.cwd(), process.argv[2], process.argv[3])'
      stageQuiescent = false
      // Only a validated explicit esbuild override gets through the fixed build environment.
      const env = { PATH: '/usr/bin:/bin', HOME: stage.path, TMPDIR: stage.path, NODE_ENV: 'production', npm_config_offline: 'true' }
      if (esbuild) env.ESBUILD_BINARY_PATH = esbuild
      await runBuild('Node backend', node, ['--input-type=module', '--eval', worker,
        new URL('./native-dev-cache.mjs', import.meta.url).href, stage.path, stage.identity], env,
      root, undefined, closed => { stageQuiescent = closed })
    }
    return { cacheHit, ...preparedNativeDevOutputs(stage, cacheKey, cacheHit) }
  })()
  pending.push(backend)
  const [{ executable, stamp }, prepared] = await Promise.all(pending)
  checkInterrupted()
  if (prepared) {
    stage.check()
    const checkInputs = () => {
      if (nodeInputSnapshot().snapshot !== inputs.snapshot) throw new Error('Native Node inputs changed while preparing launch; retry')
    }
    checkInputs()
    let cacheUpdated = false
    if (prepared.publish) {
      try { cacheUpdated = prepared.publish() } catch { /* A private stage is already ready. */ }
      checkInputs()
    }
    log(`Node backend: ready (${prepared.cacheHit ? 'cache hit' : cacheUpdated ? 'built and cached' : cacheKey ? 'built, cache unavailable' : 'built, uncached'})`)
    log('Using the regular Pion profile and Pi agent directory.')
    launch.argv.splice(1, 0, ...nativeDefaultWorkspace(prepared.outputs, directories))
  }
  console.error(`[pion-native] starting ${launch.mode === 'interactive' ? 'Pion development window' : launch.mode}`)
  // Interactive workspaces inherit the ordinary desktop/agent environment, as main does.
  // Diagnostics and read-only launches retain their minimal environment.
  const env = launch.mode === 'interactive' ? { ...process.env } : Object.fromEntries(Object.entries(process.env).filter(([key]) => [
    'HOME', 'PATH', 'LANG', 'LC_ALL', 'WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR',
    'XDG_DATA_DIRS', 'XDG_CONFIG_DIRS', 'FONTCONFIG_PATH', 'FONTCONFIG_FILE',
    ...(usesDefaultWorkspace ? ['XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_CACHE_HOME', 'TMPDIR', 'SHELL'] : []),
    'VK_ICD_FILENAMES', 'VK_DRIVER_FILES', 'DRI_PRIME', 'LIBGL_DRIVERS_PATH',
    'PION_NATIVE_REDUCED_MOTION', 'PION_NATIVE_FORCED_COLORS', 'PION_FRAME_PROFILE',
    ...(!launch.probe ? ['PION_NATIVE_UI_LIGHTS', 'PION_NATIVE_GLASS_REFLECTIONS'] : [])
  ].includes(key)))
  checkInterrupted()
  stage?.check()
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
      try { stage.remove() } catch (error) {
        log(`temporary build retained at ${stage.path}: ${error.message}`)
      }
    } else {
      log(`build or application exit unconfirmed; temporary build retained at ${stage.path}`)
    }
  }
}
