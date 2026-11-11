import { existsSync, readFileSync, statSync } from 'node:fs'
import { isAbsolute, join, resolve } from 'node:path'

const keys = ['CARGO_HOME', 'RUSTUP_HOME', 'CARGO_TARGET_DIR']
const catalogKeys = ['catalogCodingRoot', 'catalogAiRoot']

/** Explicit development paths only; library roots never derive from profile/auth roots. */
export function nativeRuntimeConfig(root) {
  const path = join(root, 'native/gpui/dev-runtime.local.json')
  let local = {}
  try { local = JSON.parse(readFileSync(path, 'utf8')) } catch (error) {
    if (error.code !== 'ENOENT') throw new Error(`Invalid native development cache configuration: ${path}`, { cause: error })
  }
  if (!local || typeof local !== 'object' || Array.isArray(local) || Object.keys(local).some(key => !keys.includes(key) && !catalogKeys.includes(key))) {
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

/** Local development cache locations only; no downloads or global configuration changes. */
export function nativeBuildRuntime(root, inherited = process.env, config = nativeRuntimeConfig(root)) {
  nativeCatalogArguments(config)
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
