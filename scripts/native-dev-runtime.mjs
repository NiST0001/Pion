import { accessSync, constants, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, statSync, writeFileSync } from 'node:fs'
import { isBuiltin } from 'node:module'
import { isAbsolute, join, relative, resolve, sep } from 'node:path'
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

const nodeEntries = {
  'agent-sidecar': 'src/host/agent-sidecar.ts',
  'agent-runtime': 'src/main/agent-runtime.ts',
  'policy-client': 'src/host/policy-client.ts'
}
export const NATIVE_ENTRIES = Object.freeze({
  ...nodeEntries,
  'profile-sidecar': 'src/host/profile-sidecar.ts',
  'diagnostic-sidecar': 'src/host/dev-sidecar.mjs',
  'data-migration': 'src/host/native-data-migration-entry.ts'
})
export const NATIVE_NODE_ONLY_ENTRIES = Object.freeze(['profile-sidecar', 'diagnostic-sidecar', 'policy-client'])
export const NATIVE_ENTRY_EXPORTS = Object.freeze({
  'policy-client': Object.freeze(['recordPermissionIntent', 'takePermissionIntent']),
  'data-migration': Object.freeze(['createMigrationTool', 'createNativeDataMigration'])
})
const nodePackages = ['@earendil-works/pi-coding-agent', '@earendil-works/pi-ai', 'node-pty', 'typebox']
export const nativeRuntimePackage = id => nodePackages.find(name => id === name || id.startsWith(`${name}/`))
// Preserve the SDK's own import.meta.url, lazy package imports and worker URLs.
const external = id => isBuiltin(id) || nativeRuntimePackage(id) !== undefined
export const nativeNodeSupportsSdk = version => {
  const [major, minor] = version.replace(/^v/, '').split('.').map(Number)
  return major > 22 || (major === 22 && minor >= 19)
}
export const retiredUiSource = path => /(?:^|\/)src\/(?:(?:preload|renderer)(?:\/|$)|main\/index(?:\.[cm]?[jt]sx?)?$)/.test(path.replaceAll('\\', '/'))
const chunkName = /^pion-chunk-[\w-]+\.mjs$/
export const nativeViteEntry = 'node_modules/vite/dist/node/index.js'
export const nativeDevEntryFiles = Object.freeze(Object.keys(nodeEntries).map(name => `${name}.mjs`))
export const nativeDevOutputName = name => nativeDevEntryFiles.includes(name) || chunkName.test(name)
export const nativeDevSourceName = name => !name.startsWith('.') && /\.(?:[cm]?[jt]s|json)$/.test(name)
export const nativeDevExtraSource = 'scripts/native-node-pty.mjs'

function devSourceGuard(root) {
  const src = join(root, 'src')
  return {
    name: 'pion-native-dev-source', enforce: 'pre',
    load: { order: 'pre', handler(id) {
      // Enforce this boundary on every build, including builds with no reusable cache key.
      const path = relative(src, id)
      const local = isAbsolute(id) && path && !isAbsolute(path) && !path.includes('?') &&
        !path.split(sep).some(name => name.startsWith('.')) && nativeDevSourceName(path)
      if (!(local || id === join(root, nativeDevExtraSource)) || realpathSync(id) !== id || !lstatIfPresent(id)?.isFile()) {
        throw new Error(`Unexpected module outside the native dev source boundary: ${id}. Use a regular module under src.`)
      }
      return null
    } }
  }
}

function insideWorktree(root, absolute) {
  const path = relative(root, absolute)
  return path !== '..' && !path.startsWith(`..${sep}`) && !isAbsolute(path)
}

export function nativeWorktreeRealpath(root, absolute) {
  const path = realpathSync(absolute)
  if (!insideWorktree(root, path)) {
    throw new Error(`Path resolves outside this worktree: ${absolute}. Use a worktree-local file or link.`)
  }
  return path
}

export function nativeLocalDependency(root, path) {
  const absolute = join(root, path)
  nativeWorktreeRealpath(root, absolute)
  return absolute
}

export function nativeEsbuildOverride(root, value) {
  if (!value) return undefined
  try {
    const absolute = resolve(root, value)
    const path = realpathSync(absolute)
    // An explicit standalone executable may live elsewhere; a link may only target this worktree.
    if (path !== absolute && !insideWorktree(root, path)) throw new Error('link resolves outside this worktree')
    // esbuild itself treats this path as a sentinel and ignores it.
    if (path === '/usr/bin/esbuild') throw new Error('esbuild ignores /usr/bin/esbuild as an override')
    if (!lstatIfPresent(path)?.isFile()) throw new Error('not a regular file')
    accessSync(path, constants.X_OK)
    return path
  } catch (error) {
    throw new Error(`Invalid ESBUILD_BINARY_PATH ${JSON.stringify(value)}: ${error.message}. Set it to a local executable file or unset it.`)
  }
}

export function requireNativeNodeVersion() {
  if (!nativeNodeSupportsSdk(process.versions.node)) {
    throw new Error(`Native workspace requires Node >= 22.19 for the Pi SDK; found ${process.versions.node}`)
  }
}

export function ensureNativeOutputDirectory(path) {
  try { mkdirSync(path) } catch (error) { if (error.code !== 'EEXIST') throw error }
  if (!lstatIfPresent(path)?.isDirectory()) throw new Error(`Expected a local build directory without symlinks: ${path}`)
}

export function createNativeNodeStage(root) {
  const out = join(root, 'out')
  ensureNativeOutputDirectory(out)
  return mkdtempSync(join(out, '.pion-native-build-'))
}

/** Build the worktree's Node graph without importing or starting the built entries. */
export async function buildNativeNode(root, stage, { production = false, checkStageOwner } = {}) {
  const initialStage = lstatSync(stage, { bigint: true, throwIfNoEntry: false })
  if (!initialStage?.isDirectory() || (!production && realpathSync(stage) !== stage)) {
    throw new Error(`Invalid native Node build stage: ${stage}`)
  }
  const { build } = await import(pathToFileURL(nativeLocalDependency(root, nativeViteEntry)))
  checkStageOwner?.()
  const outDir = join(stage, 'main')
  const entries = production ? NATIVE_ENTRIES : nodeEntries
  const entryFiles = Object.keys(entries).map(name => `${name}.mjs`)
  const result = await build({
    root, mode: 'production', configFile: false, envFile: false, publicDir: false,
    cacheDir: join(stage, '.vite-cache'), ssr: { target: 'node' },
    // Dev output is a function of the named worktree inputs, never Vite env/config discovery.
    ...(!production && { envPrefix: [], css: { postcss: { plugins: [] } }, esbuild: { tsconfigRaw: '{}' }, plugins: [devSourceGuard(root)] }),
    build: {
      ssr: true, target: 'node22', outDir, write: false, watch: null, emptyOutDir: false,
      copyPublicDir: false, modulePreload: false, minify: false,
      rollupOptions: {
        input: Object.fromEntries(Object.entries(entries).map(([name, source]) => [name, join(root, source)])),
        external,
        // The generated gate imports policy-client by file URL and shares its state with the runtime.
        preserveEntrySignatures: 'strict',
        // Keep chunks next to entries: runtime lookup also uses the caller's import.meta.url.
        output: { format: 'es', entryFileNames: '[name].mjs', chunkFileNames: 'pion-chunk-[hash].mjs' }
      }
    }
  })
  const outputs = new Map(result.output.map(chunk => [chunk.fileName, chunk]))
  if (outputs.size !== result.output.length) throw new Error('Duplicate native Node output')
  if (entryFiles.some(name => !outputs.get(name)?.isEntry)) throw new Error('Missing native Node entry output')
  for (const [name, chunk] of outputs) {
    if (chunk.type !== 'chunk' || (!entryFiles.includes(name) && !chunkName.test(name))) {
      throw new Error(`Unexpected native Node output: ${name}`)
    }
    if (chunk.isEntry && (!entryFiles.includes(name) || (chunk.facadeModuleId &&
        resolve(chunk.facadeModuleId) !== join(root, entries[name.slice(0, -4)])))) {
      throw new Error(`Unexpected native Node entry source: ${name}`)
    }
    for (const id of chunk.moduleIds ?? []) {
      if (retiredUiSource(id) || /(?:^|[\\/])node_modules[\\/]/.test(relative(root, id))) {
        throw new Error(`Unexpected bundled native Node module: ${id}`)
      }
    }
    for (const id of [...chunk.imports, ...chunk.dynamicImports]) {
      if (!outputs.has(id) && !external(id)) throw new Error(`Unexpected native Node import: ${id}`)
    }
  }
  for (const [name, required] of Object.entries(NATIVE_ENTRY_EXPORTS)) {
    const chunk = outputs.get(`${name}.mjs`)
    if (chunk && required.some(exported => !chunk.exports.includes(exported))) {
      throw new Error(`Native Node build stripped ${name} exports`)
    }
  }
  // Keep lightweight endpoints and the generated permission gate SDK-free, even through lazy chunks.
  for (const entry of NATIVE_NODE_ONLY_ENTRIES) {
    const name = `${entry}.mjs`
    if (!outputs.has(name)) continue
    const reachable = new Set([name])
    for (const id of reachable) {
      const chunk = outputs.get(id)
      for (const dependency of [...chunk.imports, ...chunk.dynamicImports]) {
        if (outputs.has(dependency)) reachable.add(dependency)
        else if (!isBuiltin(dependency)) throw new Error(`${name} must remain independent of ${dependency}`)
      }
    }
  }
  if (!production) {
    const current = lstatSync(stage, { bigint: true })
    if (!current.isDirectory() || current.dev !== initialStage.dev || current.ino !== initialStage.ino || realpathSync(stage) !== stage) {
      throw new Error('Native Node build stage changed during build')
    }
    checkStageOwner?.()
  }
  mkdirSync(outDir)
  for (const [name, chunk] of outputs) writeFileSync(join(outDir, name), chunk.code, { flag: 'wx' })
  // Stable entry files can be published after their content-addressed dependencies.
  return [...outputs.keys()].filter(name => !entryFiles.includes(name)).concat(entryFiles)
}

export function nativeNodeOutputs(buildDir) {
  const main = join(buildDir, 'main')
  if (!lstatIfPresent(buildDir)?.isDirectory() || !lstatIfPresent(main)?.isDirectory()) {
    throw new Error(`Missing native Node build directory: ${main}`)
  }
  return Object.keys(nodeEntries).map(name => {
    const file = join(main, `${name}.mjs`)
    if (!lstatIfPresent(file)?.isFile()) throw new Error(`Missing or unsafe native Node build output: ${file}`)
    return file
  })
}

/** Resolve the existing Linux Pion profile and the SDK's actual agent root. */
export function nativePionDirectories(getAgentDir) {
  const override = process.env.PION_USER_DATA_DIR?.trim()
  const config = process.env.XDG_CONFIG_HOME
  // Preserve the established Linux profile location, separate from XDG_DATA_HOME.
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
      if (!['dots', 'media'].includes(backgroundMode)) throw new Error('--background-mode requires dots or media')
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
    if (image === undefined && video === undefined) throw new Error('media mode requires an explicit background image or video')
    const selected = image !== undefined ? [['--background-image', image]] : [['--background-video', video], ['--ffmpeg', ffmpeg], ['--ffprobe', ffprobe]]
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

export function nativeCargoArguments(manifest) {
  return ['build', '--offline', '--locked', '--manifest-path', manifest, '--bin', 'pion-native-dev']
}

/** Local build cache locations only; no downloads or global configuration changes. */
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
