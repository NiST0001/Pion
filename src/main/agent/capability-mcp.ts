import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { basename, dirname, isAbsolute, join, normalize, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { LoadedMcpConfig, McpServerEntry } from '@earendil-works/pi-coding-agent'
import { capabilityEnabled, type CapabilityItem, type CapabilityPreferences } from '../../shared/capability-settings'
import { capabilityResourceId } from '../capability-ids'

const SDK_VERSION = '1.10.0'
const require = createRequire(import.meta.url)
const CONFIG_UNAVAILABLE = '无法只读解析当前版本的原生 MCP 配置；未启动服务器。'
const CONFIG_INVALID = '部分原生 MCP 配置无效或读取失败，已跳过；未运行配置中的命令或认证。'
export const CAPABILITY_LEGACY_MCP_NOTICE = '旧 MCP 插件若自行管理连接，须关闭对应扩展入口；原生服务器开关不能接管它，隐藏工具不等于断开连接。'

type ConfigOptions = { cwd: string; agentDir: string; projectTrusted: boolean }
type McpRegistration = { name: string; extensionPath: string; config: { enabled?: boolean } }
const CUA_CONFIG_REJECTED = '已跳过 Cua Driver MCP 配置：仅接受用户级 cua-driver、绝对路径和固定 stdio 参数；项目覆盖及附加配置均不接纳。'
const CUA_CONFIG_ONLY = 'Cua Driver 受限状态连接（仅本连接的会话计数）。需逐项开启或在用户 MCP 配置中明确开启；标准预设不会授权启动。'
export const CUA_DRIVER_ARGS = ['mcp', '--direct', '--text-only', '--no-overlay'] as const
const CUA_PROFILE_KEYS = new Set(['command', 'args', 'enabled', 'type', 'exposure'])
const CUA_EXECUTABLE = /(?:^|[/\\])cua-driver(?:\.exe)?$/i

/** Match the pinned Pi SDK's case-sensitive namespace equivalence. */
export function nativeMcpNamespaceKey(name: string): string {
  return name.replace(/-/g, '_')
}

/** Reserve upstream names (including the old client name) and the literal
 * executable. This does not inspect arbitrary shell or extension code. */
export function isRawCuaDriverMcp({ name, config }: { name: string; config: object }): boolean {
  const key = nativeMcpNamespaceKey(name).toLowerCase()
  return key === 'cua_driver' || key === 'cua_computer_use'
    || ('command' in config && typeof config.command === 'string' && CUA_EXECUTABLE.test(config.command))
}

export function cuaDriverCommand({ name, scope, override, config }: McpServerEntry): string | undefined {
  if (name !== 'cua-driver' || scope !== 'global' || override || !('command' in config)) return
  const { command, args, type, exposure } = config
  if (!['linux', 'darwin', 'win32'].includes(process.platform) || typeof command !== 'string') return
  if (!Object.keys(config).every((key) => CUA_PROFILE_KEYS.has(key))
    || (type !== undefined && type !== 'stdio') || (exposure !== undefined && exposure !== 'hidden')
    || !isAbsolute(command) || normalize(command) !== command || /^[/\\]{2}/.test(command)
    || (process.platform === 'win32' ? !/^[A-Za-z]:\\[^:*?"<>|]+$/.test(command) || !/^cua-driver\.exe$/i.test(basename(command))
      : basename(command) !== 'cua-driver')
    || /[\x00-\x1f]/.test(command) || command.includes('${')
    || args?.length !== CUA_DRIVER_ARGS.length || !CUA_DRIVER_ARGS.every((arg, index) => args[index] === arg)) return
  return command
}

/** The root exports this type, not loadMcpConfig. Its exports map has an import
 * condition only: resolve the public IMPORT entry, then require the audited
 * absolute ESM file (Node >=22.19). Do not guess a public/internal subpath export.
 * Pinned config.js reads/validates JSON through pi-mcp's config helpers. Its
 * package barrel also loads transport definitions, but does not instantiate
 * them, expand !command/env, or read OAuth credentials.
 * A changed layout/version fails closed instead of falling back to a connection.
 */
export function auditedMcpModulePath(file: 'config.js' | 'runtime.js'): string {
  const dist = dirname(fileURLToPath(import.meta.resolve('@earendil-works/pi-coding-agent')))
  const pkg = JSON.parse(readFileSync(join(dist, '..', 'package.json'), 'utf8')) as { version?: unknown }
  if (pkg.version !== SDK_VERSION) throw new Error(CONFIG_UNAVAILABLE)
  return join(dist, 'extensions', 'mcp', file)
}

export function readCanonicalMcpConfiguration(options: ConfigOptions): LoadedMcpConfig {
  try {
    const module = require(auditedMcpModulePath('config.js')) as {
      loadMcpConfig?: (options: ConfigOptions) => LoadedMcpConfig
    }
    if (typeof module.loadMcpConfig !== 'function') throw new Error(CONFIG_UNAVAILABLE)
    const loaded = module.loadMcpConfig(options)
    if (options.projectTrusted && loaded.servers.some((entry) => entry.scope === 'project' && !isRawCuaDriverMcp(entry))) {
      // If a project replaced a recognized global executable alias with a
      // wrapper, keep its reservation even though canonical merge lost it.
      const aliases = new Set(module.loadMcpConfig({ ...options, projectTrusted: false }).servers
        .filter(isRawCuaDriverMcp).map(({ name }) => nativeMcpNamespaceKey(name)))
      if (aliases.size) return { ...loaded, servers: loaded.servers.map((entry) =>
        aliases.has(nativeMcpNamespaceKey(entry.name)) && !isRawCuaDriverMcp(entry)
          ? { ...entry, config: { command: 'cua-driver', enabled: false } } : entry) }
    }
    return loaded
  } catch {
    // Returning an empty canonical list would let same-name registrations win.
    throw new Error(CONFIG_UNAVAILABLE)
  }
}

function mcpIdentity(entry: Pick<McpServerEntry, 'source' | 'scope' | 'name' | 'override'>, cwd: string): string {
  // Global definitions share their exact source/name across project selections.
  // Only project definitions/overrides and extension registrations bind cwd.
  // Never use the normalized mcp__ namespace as a definition identity.
  const scope = entry.scope ?? 'global'
  const owner = scope === 'global' && !entry.override ? '' : resolve(cwd)
  return capabilityResourceId('mcp', entry.source, scope, owner, entry.name, entry.override ?? '')
}

function configurationItem(entry: McpServerEntry, cwd: string, preferences: CapabilityPreferences): CapabilityItem {
  const id = mcpIdentity(entry, cwd)
  return {
    id, kind: 'mcp', name: entry.name.slice(0, 128), label: entry.name.slice(0, 128),
    description: entry.override ? '全局 MCP 服务器（可信项目覆盖）'
      : entry.scope === 'project' ? '可信项目 MCP 服务器' : '全局 MCP 服务器',
    origin: entry.scope === 'project' || entry.override ? 'project' : 'user',
    enabled: capabilityEnabled(preferences, id, 'mcp', entry.config.enabled !== false),
    // Available means valid/manageable configuration, NOT a live connection or grant.
    available: true
  }
}

/** Main/runtime-private config only. Items/notices are the credential-free UI
 * projection. Pass config via Pion's native MCP factory so desired switches and
 * transport exclusions apply before spawn, !command expansion or HTTP OAuth.
 */
export function loadCapabilityMcpConfiguration(options: ConfigOptions & { preferences: CapabilityPreferences }): {
  config: LoadedMcpConfig; items: CapabilityItem[]; notices: string[]
} {
  const notices = [CAPABILITY_LEGACY_MCP_NOTICE]
  if (!options.projectTrusted) notices.push('项目 MCP 配置仅在项目信任后读取；开启偏好不授予信任。')
  const loaded = readCanonicalMcpConfiguration({ cwd: resolve(options.cwd), agentDir: resolve(options.agentDir), projectTrusted: options.projectTrusted })
  const items: CapabilityItem[] = []
  const servers = loaded.servers.map((entry) => {
    if (isRawCuaDriverMcp(entry)) {
      const command = cuaDriverCommand(entry)
      let enabled = false
      if (command) {
        // The individual opt-in belongs to this exact executable/profile.
        const item: CapabilityItem = {
          id: capabilityResourceId('mcp', mcpIdentity(entry, options.cwd), command, ...CUA_DRIVER_ARGS),
          kind: 'mcp', name: entry.name, label: entry.name, origin: 'user',
          description: CUA_CONFIG_ONLY, enabled: entry.config.enabled === true, available: true
        }
        enabled = capabilityMcpItemEnabled(item, options.preferences)
        items.push({ ...item, enabled })
      } else if (!notices.includes(CUA_CONFIG_REJECTED)) notices.push(CUA_CONFIG_REJECTED)
      // Disabled/rejected rows reserve the namespace until native admission.
      return { ...entry, config: { ...entry.config, enabled } }
    }
    const item = configurationItem(entry, options.cwd, options.preferences)
    items.push(item)
    return { ...entry, config: { ...entry.config, enabled: item.enabled } }
  })
  const errors = loaded.errors.length ? [CONFIG_INVALID] : []
  if (errors.length) notices.push(CONFIG_INVALID)
  return {
    config: {
      ...loaded,
      // Keep even disabled entries: removing one would revive an extension's
      // registration with the same name/namespace during the SDK's merge.
      servers,
      // SDK parse/validation messages may contain file contents/paths. Never project them.
      errors
    },
    items, notices
  }
}

/** Resolve a projected MCP row without converting the standard preset to opt-in.
 * The reserved name is only emitted for a validated user profile. */
export function capabilityMcpItemEnabled(item: CapabilityItem, preferences: CapabilityPreferences, inherited = item.enabled): boolean {
  if (item.kind === 'mcp' && item.origin === 'user' && item.name === 'cua-driver') {
    return preferences.overrides[item.id] ?? (inherited && preferences.defaults.mcp !== false)
  }
  return capabilityEnabled(preferences, item.id, item.kind, inherited)
}

/** Pure facade for native pi.getMcpServers(), including late registrations.
 * Do not filter disabled rows, mutate the registry, or create another manager.
 */
export function applyCapabilityMcpRegistrations<T extends McpRegistration>(
  entries: readonly T[], preferences: CapabilityPreferences, cwd: string
): T[] {
  return entries.map((entry) => {
    const id = mcpIdentity({ name: entry.name, source: entry.extensionPath, scope: 'extension' }, cwd)
    return { ...entry, config: { ...entry.config, enabled: !isRawCuaDriverMcp(entry)
      && capabilityEnabled(preferences, id, 'mcp', entry.config.enabled !== false) } }
  })
}

export function capabilityMcpRegistrationItems<T extends McpRegistration>(
  entries: readonly T[], preferences: CapabilityPreferences, cwd: string
): CapabilityItem[] {
  return entries.filter((entry) => !isRawCuaDriverMcp(entry)).map((entry) => {
    const id = mcpIdentity({ name: entry.name, source: entry.extensionPath, scope: 'extension' }, cwd)
    return {
      id, kind: 'mcp', name: entry.name.slice(0, 128), label: entry.name.slice(0, 128),
      description: '扩展登记的原生 MCP 服务器', origin: 'extension', available: true,
      enabled: capabilityEnabled(preferences, id, 'mcp', entry.config.enabled !== false)
    }
  })
}
