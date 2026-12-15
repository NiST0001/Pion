import { createHash } from 'node:crypto'
import { readFileSync, statSync } from 'node:fs'
import { basename, dirname, join, resolve } from 'node:path'
import {
  DefaultPackageManager, getAgentDir, loadSkills, SettingsManager, VERSION,
  type ResolvedPaths, type ResolvedResource
} from '@earendil-works/pi-coding-agent'
import {
  capabilityEnabled, DEFAULT_CAPABILITY_PREFERENCES, PI_CORE_TOOL_NAMES,
  type CapabilityItem, type CapabilityPreferences
} from '../shared/capability-settings'
import { parseCapabilityItem } from '../shared/capability-item'
import { CREATION_TOOL_NAME, ONEIRON_TOOLS } from '../shared/capabilities'
import { capabilityResourceId } from './capability-ids'
import { CAPABILITY_LEGACY_MCP_NOTICE, loadCapabilityMcpConfiguration } from './agent/capability-mcp'
import { expandCapabilityDefaultTools } from './agent/capability-policy'

const RESOURCE_TYPES = ['extensions', 'skills', 'prompts', 'themes'] as const
const BUILTINS = ['codemode', 'tool-search', 'mcp']
const DYNAMIC_NOTICE = '未执行扩展工厂或连接 MCP；动态工具和扩展登记的服务器仅由所属现有运行时补充，未登记项保持未知。'
const READ_NOTICE = '部分资源设置或元数据无法只读解析，目录可能不完整；未安装、修复或执行扩展。'

export interface ReadCapabilityResourcesOptions {
  cwd?: string
  agentDir?: string
  projectTrusted: boolean
  creationEnabled?: boolean
  preferences: CapabilityPreferences
  /** Already projected metadata from the caller's exact current runtime/cwd. */
  runtimeItems?: readonly CapabilityItem[]
}
export interface CapabilityResources {
  items: CapabilityItem[]
  notices: string[]
  catalogueRevision: string
  /** Main/runtime-private only; never spread this object into a renderer response. */
  extensionPaths: string[]
  skillPaths: string[]
  promptPaths: string[]
  themePaths: string[]
}

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** No locks or writes (SettingsManager.create acquires filesystem locks).
 * Report fixed notices, never JSON/parser/FS diagnostic text.
 */
function readJson(path: string): unknown {
  try { return JSON.parse(readFileSync(path, 'utf8').replace(/^\uFEFF/, '')) }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined
    throw error
  }
}

function settingsSnapshot(path: string): string | undefined {
  const parsed = readJson(path)
  if (parsed === undefined) return undefined
  if (!record(parsed)) throw new Error(READ_NOTICE)
  // Do not retain unrelated provider/auth/environment configuration in the scan.
  return JSON.stringify(Object.fromEntries([...RESOURCE_TYPES, 'packages', 'defaultTools'].flatMap((key) =>
    Object.hasOwn(parsed, key) ? [[key, parsed[key]]] : [])))
}

function sourceStamp(path: string): string {
  if (path.startsWith('builtin:')) return path
  try {
    const stat = statSync(path, { bigint: true })
    return `${stat.dev}:${stat.ino}:${stat.size}:${stat.mtimeNs}:${stat.ctimeNs}`
  } catch { return 'unknown-or-missing' }
}

function extensionId(resource: ResolvedResource): string {
  return capabilityResourceId('extension', resource.metadata.source, resource.metadata.scope, resource.path)
}

function extensionItem(resource: ResolvedResource): CapabilityItem {
  const builtin = resource.path.startsWith('builtin:')
  const name = builtin ? resource.path.slice('builtin:'.length)
    : /^index\.(?:ts|js)$/.test(basename(resource.path)) ? basename(dirname(resource.path)) : basename(resource.path)
  return {
    id: extensionId(resource), kind: 'extension', name: name, label: name,
    description: builtin ? 'Pi 内置扩展入口' : '扩展入口；扫描不执行工厂，动态能力可能尚未登记。',
    origin: builtin ? 'pi' : resource.metadata.scope === 'project' ? 'project' : 'user',
    enabled: resource.enabled, available: true
  }
}

function fixedTools(defaultTools: readonly string[], resources: ResolvedPaths): CapabilityItem[] {
  const defaults = expandCapabilityDefaultTools(defaultTools, [...PI_CORE_TOOL_NAMES, 'codemode', 'tool_search'])
  const tools: CapabilityItem[] = PI_CORE_TOOL_NAMES.map((name) => ({
    id: `tool:${name}`, kind: 'tool', name, label: name, description: 'Pi 内置编码工具',
    origin: 'pi', enabled: defaults.has(name), available: true
  }))
  for (const [name, label] of [
    [ONEIRON_TOOLS.task, 'Oneiron 任务'], [ONEIRON_TOOLS.askUser, 'Oneiron 提问'], [ONEIRON_TOOLS.subagents, 'Oneiron 子代理'],
    [ONEIRON_TOOLS.generateImage, 'Oneiron 生图']
  ]) tools.push({
    id: `tool:${name}`, kind: name === ONEIRON_TOOLS.subagents ? 'subagent' : 'tool', name, label,
    description: name === ONEIRON_TOOLS.generateImage ? 'Codex 订阅生图；开启偏好不代替登录、额度或工具批准。' : 'Oneiron 原生能力；执行仍受所属会话和权限约束。',
    origin: 'pion', enabled: true, available: true
  })
  for (const [name, extension] of [['codemode', 'codemode'], ['tool_search', 'tool-search']]) tools.push({
    id: `tool:${name}`, kind: 'tool', name, label: name, description: 'Pi 内置扩展工具；沿原生 defaultTools 或 MCP 曝光按需激活。',
    origin: 'pi', enabled: defaults.has(name), available: resources.extensions.some((entry) => entry.path === `builtin:${extension}`)
  })
  for (const name of ['list_mcp_resources', 'list_mcp_resource_templates', 'read_mcp_resource']) tools.push({
    id: `tool:${name}`, kind: 'tool', name, label: name, description: '原生 MCP 资源工具；目录不连接服务器。',
    origin: 'pi', enabled: true, available: false, unavailableReason: '需所属运行时实际登记 MCP 资源。'
  })
  return tools
}

/** Read-only catalogue: no ResourceLoader, extension factory, ModelRuntime,
 * session, temporary extension source, credential resolver or MCP manager.
 */
export async function readCapabilityResources(options: ReadCapabilityResourcesOptions): Promise<CapabilityResources> {
  const agentDir = resolve(options.agentDir ?? getAgentDir())
  // No selected project must not accidentally scan process.cwd() or its ancestors.
  const cwd = options.cwd === undefined ? agentDir : resolve(options.cwd)
  const projectTrusted = options.cwd !== undefined && options.projectTrusted
  const preferences = structuredClone(options.preferences)
  // The caller authenticates exact runtime/client/cwd/generation before this
  // metadata-only boundary. Catalogue scans skip malformed optional entries.
  const runtimeItems = options.runtimeItems?.map(parseCapabilityItem).filter((item): item is CapabilityItem => item !== undefined) ?? []
  const notices = new Set<string>([DYNAMIC_NOTICE, CAPABILITY_LEGACY_MCP_NOTICE])
  if (options.cwd !== undefined && !projectTrusted) notices.add('项目未信任，未读取项目设置、扩展或 Skill；开启偏好不授予信任。')
  const settings = SettingsManager.fromStorage({
    withLock(scope, callback) {
      const path = scope === 'global' ? join(agentDir, 'settings.json') : join(cwd, '.pi', 'settings.json')
      const next = callback(settingsSnapshot(path))
      if (next !== undefined) throw new Error('Capability catalogue settings are read-only')
    }
  }, { projectTrusted })
  if (settings.drainErrors().length) notices.add(READ_NOTICE)
  let settingsIdentity: [ReturnType<SettingsManager['getGlobalSettings']>, ReturnType<SettingsManager['getProjectSettings']>]
  let defaultTools: ReturnType<SettingsManager['getDefaultTools']>
  try {
    settingsIdentity = [settings.getGlobalSettings(), settings.getProjectSettings()]
    defaultTools = settings.getDefaultTools()
  } catch { throw new Error(READ_NOTICE) }
  // Audited SDK 1.10.0 resolve: npm version/range/tag checking reads installed
  // package.json only; missing installs/repairs go exclusively through onMissing.
  // BUT global legacy lookup calls npm/pnpm/bun through getNpmCommand even with
  // skip. Block that public getter on this scan-only manager BEFORE resolve.
  // Its legacy lookup catches this refusal and uses the managed (possibly absent)
  // path. Never execute a user npmCommand, probe global roots, or change PI_OFFLINE.
  settings.getNpmCommand = () => {
    notices.add('旧全局 npm 安装位置未探测（unknown）；目录不执行包管理器命令。')
    throw new Error('Capability catalogue cannot execute package-manager commands')
  }
  let resources: ResolvedPaths = { extensions: [], skills: [], prompts: [], themes: [] }
  if (VERSION === '1.10.0') {
    try {
      resources = await new DefaultPackageManager({ cwd, agentDir, settingsManager: settings, builtinExtensions: BUILTINS }).resolve(async () => {
        notices.add('部分包未安装或版本不匹配（unknown）；目录已跳过，不安装或修复。')
        return 'skip'
      })
    } catch { notices.add(READ_NOTICE) }
  } else notices.add('当前 SDK 版本尚未核对只读资源解析；包和扩展目录保持未知。')

  // The audited SDK resolver owns manifest patterns, object-form package
  // filters and project deltas, including its convention-directory fallback.
  // Capability preferences only select among those resolved resources.
  const raw = new Map<string, CapabilityItem>()
  const projected = new Map<string, CapabilityItem>()
  const add = (item: CapabilityItem): CapabilityItem => {
    const existing = projected.get(item.id)
    if (existing) return existing
    const desired = { ...item, enabled: capabilityEnabled(preferences, item.id, item.kind, item.enabled) }
    raw.set(item.id, item)
    projected.set(item.id, desired)
    return desired
  }
  for (const item of fixedTools(defaultTools ?? ['read', 'bash', 'edit', 'write'], resources)) add(item)
  if (options.creationEnabled) add({
    id: `tool:${CREATION_TOOL_NAME}`, kind: 'tool', name: CREATION_TOOL_NAME, label: 'Oneiron 创作', origin: 'pion',
    description: '编辑已获授权的创作工程；生成草案由用户确认提交。', enabled: true, available: true
  })
  const extensionPaths: string[] = []
  for (const resource of resources.extensions) {
    const item = add(extensionItem(resource))
    if (item.enabled && item.available) extensionPaths.push(resource.path)
  }
  for (const [name, path] of [['codemode', 'builtin:codemode'], ['tool_search', 'builtin:tool-search']]) {
    if (extensionPaths.includes(path)) continue
    const item = projected.get(`tool:${name}`)!
    item.available = false
    item.unavailableReason = '对应内置扩展入口未选中；替代工具须由所属运行时确认。'
  }
  const skillPaths: string[] = []
  const skillNames = new Set<string>()
  for (const resource of resources.skills) {
    try {
      const result = loadSkills({ cwd, agentDir, skillPaths: [resource.path], includeDefaults: false })
      if (result.diagnostics.length) notices.add('部分 Skill 元数据存在警告或无法读取；未透传原始诊断。')
      for (const skill of result.skills) {
        const item = add({
          id: capabilityResourceId('skill', skill.filePath), kind: 'skill', name: skill.name, label: skill.name,
          description: skill.description, origin: resource.metadata.scope === 'project' ? 'project' : 'user',
          enabled: resource.enabled, available: true
        })
        if (!item.enabled) continue
        if (skillNames.has(skill.name)) {
          item.available = false
          item.unavailableReason = '同名 Skill 已由更高优先级的选中资源提供。'
        } else { skillNames.add(skill.name); skillPaths.push(skill.filePath) }
      }
    } catch { notices.add(READ_NOTICE) }
  }
  try {
    const mcp = loadCapabilityMcpConfiguration({ cwd, agentDir, projectTrusted, preferences: DEFAULT_CAPABILITY_PREFERENCES })
    for (const item of mcp.items) add(item)
    for (const notice of mcp.notices) notices.add(notice)
  } catch { notices.add('原生 MCP 配置读取器不可用，服务器目录保持未知；未连接服务器。') }
  // Snapshot ORIGINAL settings/enablement, not desired preferences or their revision.
  const baseline = [...raw.values()]
  const runtime: CapabilityItem[] = []
  for (const item of runtimeItems) {
    if (item.id === `tool:${CREATION_TOOL_NAME}` && !options.creationEnabled) continue
    runtime.push(item)
    const known = projected.get(item.id)
    if (known) {
      // A receipt may narrow inherited settings, never reopen a disabled source
      // or explicit loadout. With no loadout, native MCP may activate helpers.
      const runtimeSelection = (known.kind === 'tool' || known.kind === 'subagent') && defaultTools === undefined
      const inherited = item.enabled && (runtimeSelection || raw.get(item.id)!.enabled)
      known.enabled = capabilityEnabled(preferences, known.id, known.kind, inherited)
      known.available = item.available
      if (item.available) delete known.unavailableReason
      else known.unavailableReason = item.unavailableReason ?? '所属运行时当前不可用。'
    } else add(item)
  }
  const sourceIdentity = RESOURCE_TYPES.flatMap((type) => resources[type].map((entry) => [type, entry.path, entry.enabled, entry.metadata, sourceStamp(entry.path)]))
  const catalogueRevision = createHash('sha256').update(JSON.stringify({
    version: VERSION, cwd: options.cwd === undefined ? null : cwd, agentDir, projectTrusted,
    settings: settingsIdentity, sources: sourceIdentity,
    settingsSources: [sourceStamp(join(agentDir, 'settings.json')), ...(projectTrusted ? [sourceStamp(join(cwd, '.pi', 'settings.json'))] : [])],
    mcpSources: [sourceStamp(join(agentDir, 'mcp.json')), ...(projectTrusted ? [sourceStamp(join(cwd, '.pi', 'mcp.json'))] : [])],
    items: baseline,
    // Runtime enabled AND available can reflect already-applied desired switches
    // (including final Skill filtering). Hash registration/source identity only.
    runtime: runtime.map(({ id, kind, name, origin }) => ({ id, kind, name, origin })).sort((a, b) => a.id.localeCompare(b.id))
  })).digest('hex')
  return {
    items: [...projected.values()], notices: [...notices], catalogueRevision, extensionPaths, skillPaths,
    promptPaths: resources.prompts.filter((entry) => entry.enabled).map((entry) => entry.path),
    themePaths: resources.themes.filter((entry) => entry.enabled).map((entry) => entry.path)
  }
}
