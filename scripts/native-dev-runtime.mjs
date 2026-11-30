import { existsSync, lstatSync, readFileSync, statSync } from 'node:fs'
import { isAbsolute, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { homedir } from 'node:os'

const keys = ['CARGO_HOME', 'RUSTUP_HOME', 'CARGO_TARGET_DIR']
const catalogKeys = ['catalogCodingRoot', 'catalogAiRoot']
const systemKeys = ['nodePtyRoot', 'notificationExecutable']
const assetKeys = ['backgroundImage', 'backgroundVideo', 'ffmpegPath', 'ffprobePath', 'uiPreferences']

/** Explicit development paths only; library roots never derive from profile/auth roots. */
export function nativeRuntimeConfig(root) {
  const path = join(root, 'native/gpui/dev-runtime.local.json')
  let local = {}
  try { local = JSON.parse(readFileSync(path, 'utf8')) } catch (error) {
    if (error.code !== 'ENOENT') throw new Error(`Invalid native development cache configuration: ${path}`, { cause: error })
  }
  if (!local || typeof local !== 'object' || Array.isArray(local) || Object.keys(local).some(key => !keys.includes(key) && !catalogKeys.includes(key) && !systemKeys.includes(key) && !assetKeys.includes(key))) {
    throw new Error(`Invalid native development cache configuration: ${path}`)
  }
  for (const [key, value] of Object.entries(local)) {
    if (typeof value !== 'string' || !isAbsolute(value) || value.includes('\0')) {
      throw new Error(`${key} must be an absolute path in ${path}`)
    }
  }
  if (catalogKeys.some(key => Object.hasOwn(local, key)) && !catalogKeys.every(key => Object.hasOwn(local, key))) {
    throw new Error(`catalogCodingRoot and catalogAiRoot must be paired in ${path}`)
  }
  if (local.backgroundImage !== undefined && local.backgroundVideo !== undefined) {
    throw new Error(`backgroundImage and backgroundVideo are mutually exclusive in ${path}`)
  }
  return local
}

/** Pure argv construction; preserve exact explicit lexical root strings. */
export function nativeCatalogArguments(config) {
  const values = catalogKeys.map(key => config[key])
  if (values.every(value => value === undefined)) return []
  if (values.some(value => typeof value !== 'string' || !isAbsolute(value) || value.includes('\0'))) {
    throw new Error('catalogCodingRoot and catalogAiRoot must be paired absolute paths')
  }
  return ['--catalog-coding-root', values[0], '--catalog-ai-root', values[1]]
}

/** Pure override argv. Missing keys preserve service defaults; no probe, addon require or ABI preparation. */
export function nativeSystemArguments(config) {
  return systemKeys.flatMap((key, index) => {
    const value = config[key]
    if (value === undefined) return []
    if (typeof value !== 'string' || !isAbsolute(value) || value.includes('\0')) throw new Error(`${key} must be an absolute path`)
    return [index === 0 ? '--node-pty-root' : '--notification-executable', value]
  })
}

// Match the Rust CLI: four explicit paths opt into read-only, and --interactive escalates it.
const requiredWorkspaceFlags = ['--read-only-entry', '--read-only-user-data', '--read-only-sdk-agent-dir', '--read-only-runtime-entry']
const workspaceFlags = new Set([...requiredWorkspaceFlags, '--read-only-cwd'])

function lstatIfPresent(path) {
  // Unlike existsSync/statSync, this treats even a dangling symlink as present.
  return lstatSync(path, { throwIfNoEntry: false })
}

const nodeEntries = ['agent-sidecar', 'agent-runtime', 'policy-client']
export const nativeNodeTools = ['node_modules/electron-vite/dist/index.js', 'node_modules/vite/dist/node/index.js']

/** Worker entry: reuse this checkout's electron-vite main presets and entry naming. */
export async function buildNativeNode(root, stage) {
  process.env.NODE_ENV_ELECTRON_VITE = 'production'
  // The preset chooses ESM using Electron's major version. Use local package metadata,
  // so an inherited Electron override cannot emit CommonJS into our .mjs entries.
  delete process.env.ELECTRON_MAJOR_VER
  const [electronVite, vite] = await Promise.all(nativeNodeTools.map(path => import(pathToFileURL(join(root, path)))))
  const outDir = join(stage, 'main')
  // electron-vite writes a timestamped ESM config beside its `root` while loading.
  // Use a private root for that file; the explicit config and Vite sources stay in the checkout.
  const { config } = await electronVite.resolveConfig({
    root: stage, configFile: join(root, 'electron.vite.config.ts'),
    cacheDir: join(stage, '.vite-cache'), build: { outDir: stage }
  }, 'build', 'production')
  const main = config?.main
  const options = main?.build?.rollupOptions
  const input = options?.input
  if (!input || typeof input !== 'object' || Array.isArray(input) || nodeEntries.some(name => typeof input[name] !== 'string')) {
    throw new Error('Current electron-vite main config must define agent-sidecar, agent-runtime and policy-client entries')
  }
  if (main.build.outDir !== outDir || [options.output].flat().some(output => output?.dir || output?.file)) {
    throw new Error('Native Node build must write only to its own stage')
  }
  options.input = Object.fromEntries(nodeEntries.map(name => [name, input[name]]))
  main.build.watch = null
  await vite.build(main)
}

export function nativeNodeOutputs(buildDir) {
  const main = join(buildDir, 'main')
  if (!lstatIfPresent(buildDir)?.isDirectory() || !lstatIfPresent(main)?.isDirectory()) {
    throw new Error(`Missing native Node build directory: ${main}`)
  }
  return nodeEntries.map(name => {
    const file = join(main, `${name}.mjs`)
    if (!lstatIfPresent(file)?.isFile()) throw new Error(`Missing or unsafe native Node build output: ${file}`)
    return file
  })
}

/** Resolve the local Electron install's Linux userData and the SDK's actual agent root. */
export function nativePionDirectories(getAgentDir) {
  const override = process.env.PION_USER_DATA_DIR?.trim()
  const config = process.env.XDG_CONFIG_HOME
  // install-local.sh launches package.json (`name: pion`) with Electron; XDG_DATA_HOME is for install files.
  const userData = override ? resolve(override) : join(config && isAbsolute(config) ? config : join(homedir(), '.config'), 'pion')
  const agentDir = getAgentDir()
  if (!agentDir || agentDir.includes('\0') || !isAbsolute(userData)) throw new Error('Invalid Pion workspace directories')
  return { userData, sdkAgentDir: isAbsolute(agentDir) ? agentDir : resolve(agentDir) }
}

export function nativeDefaultWorkspace([entry, runtime], { userData, sdkAgentDir }) {
  return [entry, userData, sdkAgentDir, runtime].flatMap((path, index) => [requiredWorkspaceFlags[index], path])
}

/** A launcher can opt into defaults; explicit business paths are always all-or-nothing. */
export function nativeWorkspaceArguments(args, config = {}, defaultWorkspace) {
  const mediaFlags = ['--background-image', '--background-video', '--ffmpeg', '--ffprobe']
  const values = new Map()
  let interactive = false, probe = false, diagnostics = false, binary, backgroundMode
  for (let index = 0; index < args.length; index++) {
    const flag = args[index]
    if (flag === '--background-mode' && backgroundMode === undefined) {
      backgroundMode = args[++index]
      if (!['dots', 'media', 'scene'].includes(backgroundMode)) throw new Error('--background-mode requires dots, media or scene')
    } else if (flag === '--interactive' && !interactive) interactive = true
    else if (flag === '--probe-only' && !probe) probe = true
    else if (flag === '--diagnostics' && !diagnostics) diagnostics = true
    else if ((workspaceFlags.has(flag) || flag === '--binary' || flag === '--ui-preferences' || mediaFlags.includes(flag)) && !values.has(flag)) {
      const value = args[++index]
      if (typeof value !== 'string' || !isAbsolute(value) || value.includes('\0')) throw new Error(`${flag} requires an explicit absolute path`)
      values.set(flag, value)
      if (flag === '--binary') binary = value
    } else throw new Error('Unsupported or duplicate native launch argument')
  }
  const businessRequested = interactive || [...workspaceFlags].some(flag => values.has(flag))
  if (probe && businessRequested) throw new Error('Diagnostic probe excludes business paths and --interactive')
  if (businessRequested) {
    const missing = requiredWorkspaceFlags.filter(flag => !values.has(flag))
    if (missing.length) throw new Error(`Complete explicit workspace paths required; missing ${missing.join(', ')}`)
  }
  if (diagnostics && (probe || businessRequested)) throw new Error('--diagnostics excludes --probe-only, business paths and --interactive')
  const useDefault = !!defaultWorkspace && !businessRequested && !diagnostics && !probe
  if (useDefault) interactive = true
  const mode = probe ? 'probe' : interactive ? 'interactive' : businessRequested ? 'read-only' : 'diagnostics'
  if (probe && mediaFlags.some(flag => values.has(flag))) throw new Error('Diagnostic probe excludes background media and helpers')
  if (probe && values.has('--ui-preferences')) throw new Error('Diagnostic probe excludes UI preferences')
  if (config.backgroundImage !== undefined && config.backgroundVideo !== undefined) throw new Error('backgroundImage and backgroundVideo are mutually exclusive')
  if (values.has('--background-image') && values.has('--background-video')) throw new Error('background image and video are mutually exclusive')
  const explicitMedia = mediaFlags.some(flag => values.has(flag))
  const selectedBackground = backgroundMode ?? (explicitMedia ? 'media' : 'dots')
  if (explicitMedia && selectedBackground !== 'media') throw new Error('Explicit background media and helpers require media mode')
  let media = []
  // Existing local wallpaper paths remain untouched; only media mode consumes them.
  if (!probe && selectedBackground === 'media') {
    const image = values.has('--background-video') ? undefined : values.get('--background-image') ?? config.backgroundImage
    const video = values.has('--background-image') ? undefined : values.get('--background-video') ?? config.backgroundVideo
    const ffmpeg = values.get('--ffmpeg') ?? config.ffmpegPath
    const ffprobe = values.get('--ffprobe') ?? config.ffprobePath
    if (!video && (values.has('--ffmpeg') || values.has('--ffprobe'))) throw new Error('video helpers require background video')
    const selected = image !== undefined ? [['--background-image', image]] : video !== undefined ? [['--background-video', video], ['--ffmpeg', ffmpeg], ['--ffprobe', ffprobe]] : []
    for (const [flag, value] of selected) {
      if (typeof value !== 'string' || !isAbsolute(value) || value.includes('\0')) throw new Error(`${flag} requires an absolute path`)
    }
    media = selected.flat()
  }
  const preferences = probe ? undefined : values.get('--ui-preferences') ?? config.uiPreferences
  if (preferences !== undefined && (typeof preferences !== 'string' || !isAbsolute(preferences) || preferences.includes('\0'))) throw new Error('uiPreferences must be an absolute path')
  const system = interactive ? nativeSystemArguments(config) : []
  // The branch launcher supplies this opt-in. Keep it as argv metadata, never probe the helper.
  if (interactive && config.externalOpener !== undefined) {
    const opener = config.externalOpener
    if (typeof opener !== 'string' || !isAbsolute(opener) || opener.includes('\0')) {
      throw new Error('PION_NATIVE_EXTERNAL_OPENER must be an absolute path')
    }
    system.push('--external-opener', opener)
  }
  const workspace = useDefault ? defaultWorkspace() : [...values].filter(([key]) => workspaceFlags.has(key)).flat()
  return { binary, probe, mode, argv: [
    ...(interactive ? ['--interactive'] : []),
    ...workspace,
    ...(backgroundMode === undefined || probe ? [] : ['--background-mode', backgroundMode]),
    ...media,
    ...(preferences === undefined ? [] : ['--ui-preferences', preferences]),
    ...system, ...(probe ? ['--probe-only'] : [])
  ] }
}

/** Local development cache locations only; no downloads or global configuration changes. */
export function nativeBuildRuntime(root, inherited = process.env, config = nativeRuntimeConfig(root)) {
  nativeCatalogArguments(config)
  nativeSystemArguments(config)
  const local = Object.fromEntries(keys.filter(key => Object.hasOwn(config, key)).map(key => [key, config[key]]))
  const env = { ...local, ...inherited, RUSTUP_AUTO_INSTALL: '0', CARGO_NET_OFFLINE: 'true' }
  for (const key of keys) {
    if (env[key]) env[key] = resolve(root, env[key])
  }
  for (const key of ['CARGO_HOME', 'RUSTUP_HOME']) {
    if (env[key] && !statSync(env[key]).isDirectory()) throw new Error(`${key} must point to an existing directory`)
  }
  env.CARGO_TARGET_DIR ||= join(root, 'native/gpui/target')
  const cachedCargo = env.CARGO_HOME && join(env.CARGO_HOME, 'bin/cargo')
  return { env, cargo: cachedCargo && existsSync(cachedCargo) ? cachedCargo : 'cargo', target: env.CARGO_TARGET_DIR }
}
