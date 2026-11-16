import { existsSync, readFileSync, statSync } from 'node:fs'
import { isAbsolute, join, resolve } from 'node:path'

const keys = ['CARGO_HOME', 'RUSTUP_HOME', 'CARGO_TARGET_DIR']
const catalogKeys = ['catalogCodingRoot', 'catalogAiRoot']
const systemKeys = ['nodePtyRoot', 'notificationExecutable']
const assetKeys = ['backgroundImage', 'backgroundVideo', 'ffmpegPath', 'ffprobePath']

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

/** Pure optional system-helper argv; no probe, addon require or ABI preparation. */
export function nativeSystemArguments(config) {
  return systemKeys.flatMap((key, index) => {
    const value = config[key]
    if (value === undefined) return []
    if (typeof value !== 'string' || !isAbsolute(value) || value.includes('\0')) throw new Error(`${key} must be an absolute path`)
    return [index === 0 ? '--node-pty-root' : '--notification-executable', value]
  })
}

/** Explicit workspace CLI only; helper configuration never enables business by itself. */
export function nativeWorkspaceArguments(args, config = {}) {
  const paths = new Set(['--read-only-entry', '--read-only-user-data', '--read-only-sdk-agent-dir', '--read-only-runtime-entry', '--read-only-cwd'])
  const required = [...paths].slice(0, 4)
  const mediaFlags = ['--background-image', '--background-video', '--ffmpeg', '--ffprobe']
  const values = new Map()
  let interactive = false, probe = false, binary
  for (let index = 0; index < args.length; index++) {
    const flag = args[index]
    if (flag === '--interactive' && !interactive) interactive = true
    else if (flag === '--probe-only' && !probe) probe = true
    else if ((paths.has(flag) || flag === '--binary' || mediaFlags.includes(flag)) && !values.has(flag)) {
      const value = args[++index]
      if (typeof value !== 'string' || !isAbsolute(value) || value.includes('\0')) throw new Error('Explicit absolute workspace path required')
      values.set(flag, value)
      if (flag === '--binary') binary = value
    } else throw new Error('Unsupported or duplicate native launch argument')
  }
  const configured = [...paths].some(flag => values.has(flag))
  if ((configured || interactive) && !required.every(flag => values.has(flag))) throw new Error('Complete isolated workspace paths required')
  if (probe && (configured || interactive)) throw new Error('Diagnostic probe excludes business paths')
  if (probe && mediaFlags.some(flag => values.has(flag))) throw new Error('Diagnostic probe excludes background media and helpers')
  if (config.backgroundImage !== undefined && config.backgroundVideo !== undefined) throw new Error('backgroundImage and backgroundVideo are mutually exclusive')
  if (values.has('--background-image') && values.has('--background-video')) throw new Error('background image and video are mutually exclusive')
  let media = []
  if (!probe) {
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
  return { binary, probe, argv: [
    ...(interactive ? ['--interactive'] : []),
    ...[...values].filter(([key]) => paths.has(key)).flat(),
    ...media,
    ...(interactive ? nativeSystemArguments(config) : []), ...(probe ? ['--probe-only'] : [])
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
