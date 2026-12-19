import { accessSync, constants, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, statSync, unlinkSync, writeFileSync } from 'node:fs'
import { isBuiltin } from 'node:module'
import { isAbsolute, join, posix, resolve, win32 } from 'node:path'
import { pathToFileURL } from 'node:url'
import { homedir } from 'node:os'

const windows = process.platform === 'win32'
const executableSuffix = windows ? '.exe' : ''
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
  if (!local || typeof local !== 'object' || Array.isArray(local)) {
    throw new Error(`Invalid native development cache configuration: ${path}`)
  }
  local = Object.fromEntries(Object.entries(local).filter(([key]) => [...keys, ...catalogKeys, ...systemKeys, ...assetKeys].includes(key)))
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

export function nativeWorktreeRealpath(_root, absolute) {
  return realpathSync(absolute)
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

// Build switches belong to the launcher, not the installed app or the GPUI argv.
export function nativeCreationArguments(argv) {
  const flags = argv.filter(arg => arg === '--with-creation' || arg === '--without-creation')
  if (flags.length > 1) throw new Error('--with-creation 和 --without-creation 只能指定一项、一次')
  return { creation: flags.length ? flags[0] === '--with-creation' : undefined, args: argv.filter(arg => arg !== flags[0]) }
}

// The dev launcher forwards its resolved choice through the isolated Vite worker environment.
export const nativeDevCreation = () => process.env.PION_NATIVE_DEV_CREATION !== '0'

/** Build the worktree's Node graph without importing or starting the built entries. */
export async function buildNativeNode(root, stage, { production = false, creation = production || nativeDevCreation(), checkStageOwner } = {}) {
  const initialStage = lstatSync(stage, { bigint: true, throwIfNoEntry: false })
  if (!initialStage?.isDirectory()) {
    throw new Error(`Invalid native Node build stage: ${stage}`)
  }
  const { build } = await import(pathToFileURL(nativeLocalDependency(root, nativeViteEntry)))
  checkStageOwner?.()
  const outDir = join(stage, 'main')
  const entries = production ? NATIVE_ENTRIES : nodeEntries
  const entryFiles = Object.keys(entries).map(name => `${name}.mjs`)
  const result = await build({
    root, mode: 'production', configFile: false, envFile: false, publicDir: false,
    define: {
      __PION_APP_VERSION__: JSON.stringify(JSON.parse(readFileSync(join(root, 'package.json'), 'utf8')).version),
      __PION_CREATION__: JSON.stringify(creation)
    },
    cacheDir: join(stage, '.vite-cache'), ssr: { target: 'node' },
    // Dev output is a function of the named worktree inputs, never Vite env/config discovery.
    ...(!production && { envPrefix: [], css: { postcss: { plugins: [] } }, esbuild: { tsconfigRaw: '{}' } }),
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

/** The desktop profile follows the host; the SDK owns its separate agent directory. */
export function nativePionDirectories(getAgentDir, { platform = process.platform, env = process.env, home = homedir() } = {}) {
  const path = platform === 'win32' ? win32 : posix
  const override = env.PION_USER_DATA_DIR?.trim()
  let config
  if (platform === 'win32') config = path.isAbsolute(env.APPDATA ?? '') ? env.APPDATA : path.join(home, 'AppData', 'Roaming')
  else if (platform === 'darwin') config = path.join(home, 'Library', 'Application Support')
  else config = path.isAbsolute(env.XDG_CONFIG_HOME ?? '') ? env.XDG_CONFIG_HOME : path.join(home, '.config')
  const userData = override ? path.resolve(override) : path.join(config, 'oneiron')
  const agentDir = getAgentDir()
  if (!agentDir || agentDir.includes('\0') || !path.isAbsolute(userData)) throw new Error('Invalid Oneiron workspace directories')
  return { userData, sdkAgentDir: path.isAbsolute(agentDir) ? agentDir : path.resolve(agentDir) }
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

export function nativeWindowConfig(runtimeConfig, uiPreferences) {
  return { ...runtimeConfig,
    // Optional overrides only: the interactive service owns ordinary PTY and PATH notification defaults.
    nodePtyRoot: process.env.PION_NATIVE_NODE_PTY_ROOT ?? runtimeConfig.nodePtyRoot,
    externalOpener: process.env.PION_NATIVE_EXTERNAL_OPENER,
    notificationExecutable: process.env.PION_NATIVE_NOTIFICATION_EXECUTABLE ?? runtimeConfig.notificationExecutable,
    uiPreferences: runtimeConfig.uiPreferences ?? uiPreferences
  }
}

// The development checkout may keep the prepared bundle in the original Bot worktree.
export function nativeBotRuntimeRoot(root, env = process.env) {
  if (env.PION_BOT_RUNTIME_ROOT) return resolve(env.PION_BOT_RUNTIME_ROOT)
  return [root, join(root, '.pion-worktrees/Pion-feature-bot')].find(base =>
    existsSync(join(base, `runtime-assets/stage2/postgres/bin/initdb${executableSuffix}`)))
}

// Called only by the default launchers, before either GPUI or its sidecar opens the profile.
function migrateProfile(profile) {
  const source = join(profile, '..', 'pion')
  const request = join(profile, '.migrate-pion.json')
  if (!existsSync(request)) return existsSync(source) ? 'ready' : 'missing'

  // Consume the explicit request once. Keep the current profile in place during the copy.
  let stage
  try {
    if (JSON.parse(readFileSync(request, 'utf8')).confirmed !== true) return 'failed'
    unlinkSync(request)
    if (!statSync(source, { throwIfNoEntry: false })?.isDirectory()) return 'missing'
    stage = mkdtempSync(profile + '.import-')
    cpSync(source, stage, { recursive: true, preserveTimestamps: true, verbatimSymlinks: true,
      filter: path => path !== join(source, '.migrate-pion.json') })
    const backup = profile + '.backup-' + stage.slice(-6)
    renameSync(profile, backup)
    try { renameSync(stage, profile) } catch (error) {
      renameSync(backup, profile)
      throw error
    }
    return 'done:' + backup
  } catch (error) {
    console.error('[Oneiron] 旧配置迁移失败：', error)
    if (stage) rmSync(stage, { recursive: true, force: true })
    return 'failed'
  }
}

// A plain object loses process.env's case-insensitive Windows lookups. Normalize only launcher-owned keys.
function copyEnvironment(source, managed) {
  if (!windows) return { ...source }
  return Object.fromEntries(Object.entries(source).map(([key, value]) => {
    const upper = key.toUpperCase()
    return [managed.includes(upper) ? upper : key, value]
  }))
}

const toolVariables = {
  'jimeng-novel': 'PION_CREATION_JIMENG', ffmpeg: 'PION_CREATION_FFMPEG', ffprobe: 'PION_CREATION_FFPROBE',
  ffplay: 'PION_CREATION_FFPLAY', git: 'PION_GIT_EXECUTABLE', python: 'PYTHON'
}

// Apply a profile only to its interactive child, including the Rust playback helpers.
export function applyExternalTools(env, profile, platform = process.platform) {
  const path = platform === 'win32' ? win32 : posix
  const pathKey = platform === 'win32' ? Object.keys(env).find(k => k.toUpperCase() === 'PATH') ?? 'PATH' : 'PATH'
  const dirs = (env[pathKey] ?? '').split(path.delimiter)
  if (platform === 'darwin') dirs.push('/opt/homebrew/bin', '/usr/local/bin')
  if (platform === 'win32') {
    for (const base of [env.ProgramFiles, env.LOCALAPPDATA && path.join(env.LOCALAPPDATA, 'Programs')]) {
      if (base) dirs.push(path.join(base, 'Git', 'cmd'))
    }
  }
  let saved
  if (profile) {
    try { saved = JSON.parse(readFileSync(path.join(profile, 'pion-external-tools.json'), 'utf8')) }
    catch (error) { if (error.code !== 'ENOENT') console.warn('外部工具配置读取失败，保留原文件。') }
  }
  for (const [tool, key] of Object.entries(toolVariables)) {
    const file = saved?.[tool]
    if (typeof file !== 'string' || !path.isAbsolute(file) || file.includes('\0')) continue
    env[`PION_DEFAULT_${key}`] = env[key] ?? ''
    env[key] = file
    if (tool === 'python') {
      env.PION_DEFAULT_TOOL_PATH = dirs.join(path.delimiter)
      dirs.unshift(path.dirname(file))
    }
  }
  env[pathKey] = [...new Set(dirs)].join(path.delimiter)
}

export function nativeWindowEnvironment(launch, directories) {
  if (launch.mode === 'interactive') {
    const env = copyEnvironment(process.env, ['PION_NATIVE_PROFILE_MIGRATION', 'PION_USER_DATA_DIR', 'PION_BOT_RUNTIME_ROOT'])
    delete env.PION_NATIVE_PROFILE_MIGRATION
    if (directories && !env.PION_USER_DATA_DIR?.trim()) {
      env.PION_NATIVE_PROFILE_MIGRATION = migrateProfile(directories.userData)
    }
    const index = launch.argv?.indexOf('--read-only-user-data') ?? -1
    applyExternalTools(env, directories?.userData ?? (index >= 0 ? launch.argv[index + 1] : undefined))
    const root = nativeBotRuntimeRoot(resolve(import.meta.dirname, '..'), env)
    if (root) env.PION_BOT_RUNTIME_ROOT = root
    return env
  }
  const hostKeys = windows ? ['SystemRoot', 'windir', 'USERPROFILE', 'LOCALAPPDATA', 'APPDATA', 'TEMP', 'TMP']
    : process.platform === 'darwin' ? ['TMPDIR']
      : ['WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR', 'XDG_DATA_DIRS', 'XDG_CONFIG_DIRS', 'FONTCONFIG_PATH', 'FONTCONFIG_FILE', 'DRI_PRIME', 'LIBGL_DRIVERS_PATH']
  const allowed = ['HOME', 'PATH', 'LANG', 'LC_ALL', ...hostKeys,
    ...(process.platform === 'darwin' ? [] : ['VK_ICD_FILENAMES', 'VK_DRIVER_FILES']),
    'PION_NATIVE_REDUCED_MOTION', 'PION_NATIVE_FORCED_COLORS', 'PION_FRAME_PROFILE',
    ...(!launch.probe ? ['PION_NATIVE_UI_LIGHTS', 'PION_NATIVE_GLASS_REFLECTIONS'] : [])]
  // Read from process.env directly so Windows also finds Path, SYSTEMROOT, etc.
  return Object.fromEntries(allowed.filter(key => process.env[key] !== undefined).map(key => [key, process.env[key]]))
}

/** Keep Vite/esbuild isolated from the interactive profile and credentials. */
export function nativeNodeBuildEnvironment(stage, creation, esbuild) {
  const env = { HOME: stage, TMPDIR: stage, NODE_ENV: 'production', npm_config_offline: 'true',
    PION_NATIVE_DEV_CREATION: creation ? '1' : '0' }
  if (windows) {
    const system = process.env.SystemRoot ?? process.env.windir
    Object.assign(env, { SystemRoot: system, windir: system, PATH: join(system, 'System32'),
      USERPROFILE: stage, APPDATA: stage, LOCALAPPDATA: stage, TEMP: stage, TMP: stage })
  } else env.PATH = '/usr/bin:/bin'
  if (esbuild) env.ESBUILD_BINARY_PATH = esbuild
  return env
}

export function nativeCargoArguments(manifest, { creation = true } = {}) {
  return ['build', '--offline', '--locked', '--manifest-path', manifest, '--bin', 'pion-native-dev',
    ...(creation ? [] : ['--no-default-features'])]
}

/** Use the executable Cargo actually emitted, including custom target layouts. */
export function nativeCargoReport(manifest) {
  let artifact, ambiguous = false, finished = false
  function onLine(line) {
    let message
    try { message = JSON.parse(line) } catch { console.error(line); return }
    if (message?.reason === 'compiler-message' && message.message?.rendered) process.stderr.write(message.message.rendered)
    if (message?.reason === 'build-finished') finished = message.success === true
    if (message?.reason === 'compiler-artifact' && typeof message.manifest_path === 'string' &&
        (windows ? win32.relative(win32.toNamespacedPath(message.manifest_path), win32.toNamespacedPath(manifest)) === ''
          : message.manifest_path === manifest) &&
        message.target?.name === 'pion-native-dev' && Array.isArray(message.target.kind) && message.target.kind.includes('bin') &&
        typeof message.executable === 'string' && isAbsolute(message.executable)) {
      ambiguous ||= !!artifact
      artifact = message
    }
  }
  function result() {
    if (!artifact || !finished || ambiguous || !statSync(artifact.executable).isFile()) {
      throw new Error('Cargo: no unique current pion-native-dev executable reported')
    }
    return artifact
  }
  return { onLine, result }
}

/** Local build cache locations only; no downloads or global configuration changes. */
export function nativeBuildRuntime(root, inherited = process.env, config = nativeRuntimeConfig(root)) {
  nativeCatalogArguments(config)
  nativeSystemArguments(config)
  const local = Object.fromEntries(keys.filter(key => Object.hasOwn(config, key)).map(key => [key, config[key]]))
  const env = { ...local, ...copyEnvironment(inherited, [...keys, 'RUSTUP_AUTO_INSTALL', 'CARGO_NET_OFFLINE']),
    RUSTUP_AUTO_INSTALL: '0', CARGO_NET_OFFLINE: 'true' }
  for (const key of keys) {
    if (env[key]) env[key] = resolve(root, env[key])
  }
  env.CARGO_TARGET_DIR ||= join(root, 'native/gpui/target')
  const binary = `cargo${executableSuffix}`
  const cachedCargo = env.CARGO_HOME && join(env.CARGO_HOME, 'bin', binary)
  return { env, cargo: cachedCargo && existsSync(cachedCargo) ? cachedCargo : binary, target: env.CARGO_TARGET_DIR }
}
