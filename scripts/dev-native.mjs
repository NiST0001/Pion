#!/usr/bin/env node
// Development-only launcher. Uses an explicit Node executable, never Electron.
import { execFile, spawn } from 'node:child_process'
import { existsSync, realpathSync, statSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { nativeBuildRuntime, nativeCargoArguments, nativeCargoReport, nativeCatalogArguments, nativeCreationArguments,
  nativeDefaultWorkspace, nativeDevCreation, nativeEsbuildOverride, nativeLocalDependency, nativeNodeBuildEnvironment, nativePionDirectories, nativeRuntimeConfig, nativeViteEntry,
  nativeWindowConfig, nativeWindowEnvironment, nativeWorkspaceArguments, requireNativeNodeVersion } from './native-dev-runtime.mjs'
import { nativeDevInputs, ownNativeDevStage, preparedNativeDevOutputs, restoreNativeDevCache } from './native-dev-cache.mjs'

const root = realpathSync(join(dirname(fileURLToPath(import.meta.url)), '..'))
const manifest = join(root, 'native/gpui/Cargo.toml')
const sidecar = join(root, 'src/host/dev-sidecar.mjs')
const node = process.execPath
const windows = process.platform === 'win32'
const log = message => console.error(`[oneiron-native] ${message}`)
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

// Build workers only: POSIX process groups or a Windows process tree. The app stays in the foreground.
function stopWindowsBuild(child, label) {
  return new Promise(resolve => {
    execFile('taskkill.exe', ['/PID', String(child.pid), '/T', '/F'], { windowsHide: true }, error => {
      if (error) {
        log(`${label}: process tree exit unconfirmed (${error.code})`)
        child.kill()
      }
      resolve(!error)
    })
  })
}

async function runBuild(label, file, argv, env, cwd, onLine, onClose) {
  checkInterrupted()
  log(`${label}: starting`)
  const child = spawn(file, argv, { cwd, env, detached: !windows, windowsHide: true, stdio: ['ignore', onLine ? 'pipe' : 'inherit', 'inherit'] })
  let escalation, spawnError, windowsStop
  function signalGroup(signal) {
    if (windows || !child.pid) return false
    try { process.kill(-child.pid, signal); return true } catch (error) {
      if (error.code === 'ESRCH') return false
      log(`${label}: process group status unknown (${error.code})`)
      return true
    }
  }
  function stop(signal = 'SIGTERM') {
    if (windows) {
      if (child.pid && child.exitCode === null && child.signalCode === null) windowsStop ??= stopWindowsBuild(child, label)
    } else if (!escalation && signalGroup(signal)) escalation = setTimeout(() => signalGroup('SIGKILL'), 1500)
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
  const closed = windowsStop ? await windowsStop : !groupAlive
  onClose?.(closed)
  if (spawnError || code !== 0 || !closed) {
    throw new Error(`${label}: ${spawnError?.message ?? (code !== 0 ? `exited ${signal ?? code}` : 'build tree exit unconfirmed')}`)
  }
  checkInterrupted()
}

async function cargoBinary(build, creation) {
  const report = nativeCargoReport(manifest)
  await runBuild('Cargo', build.cargo, [...nativeCargoArguments(manifest, { creation }), '--message-format=json-render-diagnostics'],
    build.env, dirname(manifest), report.onLine)
  const artifact = report.result()
  log(`Cargo: ready (${artifact.fresh ? 'incremental cache hit' : 'built'})`)
  return { executable: artifact.executable }
}

function localFile(path) {
  const file = nativeLocalDependency(root, path)
  if (!statSync(file).isFile()) throw new Error(`Expected a regular file: ${file}`)
  return file
}

function nodeInputSnapshot() {
  try { return nativeDevInputs(root) } catch (error) {
    log(`Node backend: cache unavailable (${error.message}); rebuilding`)
    return { skipReason: 'input snapshot unavailable' }
  }
}

async function checkLocalChatDependencies() {
  const sdkPath = 'node_modules/@earendil-works/pi-coding-agent'
  const reinstall = `From this worktree (${root}), run:\n  npm ci --include=dev --ignore-scripts=false\nThen retry your launch.`
  try { localFile(nativeViteEntry) } catch (error) {
    throw new Error(`Local build dependency unavailable: ${nativeViteEntry}. ${error.message}\n${reinstall}`)
  }

  // Runtime keeps the SDK's fourth pipe; startup only requires its actual files.
  for (const file of ['package.json', 'dist/modes/rpc/rpc-client.js']) localFile(`${sdkPath}/${file}`)
  return { inputs: nodeInputSnapshot(), configEntry: localFile(`${sdkPath}/dist/config.js`) }
}

let stage, directories, inputs, cacheKey, esbuild, stageQuiescent = true, launched = false, appClosed = false
const pending = []
try {
  const { creation = nativeDevCreation(), args } = nativeCreationArguments(process.argv.slice(2))
  const runtimeConfig = nativeRuntimeConfig(root)
  const catalogArgs = nativeCatalogArguments(runtimeConfig)
  const launchConfig = nativeWindowConfig(runtimeConfig, join(root, 'native/gpui/ui-preferences.local.json'))
  let usesDefaultWorkspace = false
  const launch = nativeWorkspaceArguments(args, launchConfig, () => { usesDefaultWorkspace = true; return [] })
  if (launch.binary && !existsSync(launch.binary)) throw new Error(`Explicit native binary missing: ${launch.binary}`)
  if (usesDefaultWorkspace || launch.mode === 'interactive' || launch.mode === 'read-only') requireNativeNodeVersion()
  if (usesDefaultWorkspace) {
    log('SDK dependencies: checking local files')
    const checked = await checkLocalChatDependencies()
    inputs = checked.inputs
    log('SDK dependencies: ready')
    try { esbuild = nativeEsbuildOverride(root, process.env.ESBUILD_BINARY_PATH) }
    catch (error) { log(`${error.message}; using the installed esbuild`) }
    const skipReason = esbuild ? 'explicit ESBUILD_BINARY_PATH' : inputs.skipReason
    if (skipReason) log(`Node backend: bypassing cache (${skipReason})`)
    else cacheKey = `${inputs.snapshot}:${creation ? 'creation' : 'base'}`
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
  const rust = build ? cargoBinary(build, creation) : Promise.resolve({ executable: launch.binary })
  pending.push(rust)
  const backend = stage && (async () => {
    const cacheHit = !!cacheKey && restoreNativeDevCache(stage, cacheKey)
    if (!cacheHit) {
      stage.check()
      const worker = 'await (await import(process.argv[1])).buildNativeDevStage(process.cwd(), process.argv[2])'
      stageQuiescent = false
      // Only a validated explicit esbuild override gets through the fixed build environment.
      const env = nativeNodeBuildEnvironment(stage.path, creation, esbuild)
      await runBuild('Node backend', node, ['--input-type=module', '--eval', worker,
        new URL('./native-dev-cache.mjs', import.meta.url).href, stage.path], env,
      root, undefined, closed => { stageQuiescent = closed })
    }
    return { cacheHit, ...preparedNativeDevOutputs(stage, cacheKey, cacheHit) }
  })()
  pending.push(backend)
  const [{ executable }, prepared] = await Promise.all(pending)
  checkInterrupted()
  if (prepared) {
    stage.check()
    let cacheUpdated = false
    if (prepared.publish) {
      try { cacheUpdated = prepared.publish() } catch { /* A private stage is already ready. */ }
    }
    log(`Node backend: ready (${prepared.cacheHit ? 'cache hit' : cacheUpdated ? 'built and cached' : cacheKey ? 'built, cache unavailable' : 'built, uncached'})`)
    log('Using the regular Oneiron profile and Pi agent directory.')
    launch.argv.splice(1, 0, ...nativeDefaultWorkspace(prepared.outputs, directories))
  }
  log(`starting ${launch.mode === 'interactive' ? 'Oneiron development window' : launch.mode}`)
  // Interactive workspaces inherit the ordinary desktop/agent environment, as main does.
  // Diagnostics and read-only launches retain their minimal environment.
  const env = nativeWindowEnvironment(launch, directories)
  checkInterrupted()
  stage?.check()
  await new Promise((resolve, reject) => {
    app = spawn(executable, ['--node', node, '--sidecar', sidecar, ...catalogArgs, ...launch.argv], { cwd: root, env, stdio: 'inherit' })
    app.once('spawn', () => { launched = true })
    app.once('error', reject)
    app.once('close', (code, signal) => {
      appClosed = code === 0
      appClosed ? resolve() : reject(new Error(`GPUI exited: ${signal ?? code}`))
    })
  })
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
    if (stageQuiescent && (!launched || appClosed)) {
      try { stage.remove() } catch (error) {
        log(`temporary build retained at ${stage.path}: ${error.message}`)
      }
    } else {
      log(`build or application exit unconfirmed; temporary build retained at ${stage.path}`)
    }
  }
}
