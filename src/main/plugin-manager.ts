import { execFile } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { accessSync, constants, statSync } from 'node:fs'
import { homedir } from 'node:os'
import { delimiter, isAbsolute, join, resolve, win32 } from 'node:path'
import {
  DefaultPackageManager,
  getAgentDir,
  SettingsManager
} from '@earendil-works/pi-coding-agent'
import type {
  PluginCatalogItem,
  PluginInstallResult,
  PluginUninstallResult
} from '../shared/types'
import { piCliPath } from './pi-runtime'

const PI_PLUGIN_STORE_URL = 'https://pi.dev/packages'
const CATALOG_TTL_MS = 5 * 60 * 1000
const CATALOG_MAX_BYTES = 4 * 1024 * 1024
const CATALOG_MAX_ITEMS = 2_000
const CLI_TIMEOUT_MS = 5 * 60 * 1000
const MAX_BUFFER = 4 * 1024 * 1024

interface CatalogCache {
  loadedAt: number
  items: PluginCatalogItem[]
}

export type PluginMutationGuard = (phase?: 'admit' | 'dispatch') => void

class ClosedPluginCliFailure extends Error {}

/** The CLI callback and child close both arrived; package state may still have changed. */
export function isClosedPluginCliFailure(error: unknown): boolean {
  return error instanceof ClosedPluginCliFailure
}

export interface PluginManagerDependencies {
  fetch?: typeof fetch
  homeDir?: () => string
  createPackageManager?: (options: ConstructorParameters<typeof DefaultPackageManager>[0]) => Pick<DefaultPackageManager, 'installAndPersist' | 'removeAndPersist'>
  getAgentDir?: () => string
  createSettingsManager?: (cwd: string, agentDir: string) => SettingsManager
  findExecutable?: (command: string) => string | null
  nodeExecutable?: () => string
}

function safeCodePoint(code: number): string {
  return Number.isInteger(code) && code >= 0 && code <= 0x10ffff && !(code >= 0xd800 && code <= 0xdfff)
    ? String.fromCodePoint(code) : '\ufffd'
}

function decodeHtml(value: string): string {
  return value
    .replace(/&#(\d+);/g, (_match, code: string) => safeCodePoint(Number(code)))
    .replace(/&#x([\da-f]+);/gi, (_match, code: string) => safeCodePoint(Number.parseInt(code, 16)))
    .replace(/&quot;/g, '"')
    .replace(/&#39;|&apos;/g, "'")
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&amp;/g, '&')
}

function stripHtml(value: string): string {
  return decodeHtml(value.replace(/<[^>]*>/g, ' ').replace(/\s+/g, ' ').trim())
}

function attribute(block: string, name: string): string | undefined {
  const value = block.match(new RegExp(`${name}="([^"]*)"`, 'i'))?.[1]
  return value ? decodeHtml(value) : undefined
}

function classText(block: string, className: string): string {
  const match = block.match(new RegExp(`<[^>]*class="[^"]*\\b${className}\\b[^"]*"[^>]*>([\\s\\S]*?)<\\/[^>]+>`, 'i'))
  return match ? stripHtml(match[1]) : ''
}

function parseInstallSource(block: string, name: string): string {
  const command = block.match(/<code[^>]*>\s*\$?\s*pi install\s+([^<\s]+)[^<]*<\/code>/i)?.[1]
  return decodeHtml(command ?? `npm:${name}`)
}

async function readCatalogHtml(response: Response, signal: AbortSignal): Promise<string> {
  if (Number(response.headers.get('content-length')) > CATALOG_MAX_BYTES) {
    throw new Error('插件目录响应超过 4 MiB')
  }
  if (!response.body) throw new Error('插件目录返回了空响应')
  const reader = response.body.getReader()
  const bytes = Buffer.allocUnsafe(CATALOG_MAX_BYTES)
  let used = 0
  try {
    while (true) {
      const { done, value } = await reader.read()
      signal.throwIfAborted()
      if (done) return bytes.subarray(0, used).toString('utf8')
      if (value.byteLength > CATALOG_MAX_BYTES - used) {
        throw new Error('插件目录响应超过 4 MiB')
      }
      bytes.set(value, used)
      used += value.byteLength
    }
  } finally {
    reader.releaseLock()
  }
}

export function parsePackageCatalog(html: string): PluginCatalogItem[] {
  const items: PluginCatalogItem[] = []
  const cards = html.matchAll(/<article\b[^>]*data-package-card="true"[^>]*>[\s\S]*?<\/article>/gi)
  for (const match of cards) {
    const block = match[0]
    const name = attribute(block, 'data-package-name')
    const path = attribute(block, 'data-package-path')
    const description = classText(block, 'packages-desc')
    const type = attribute(block, 'data-package-types') || 'package'
    if (!type.split(/[\s,]+/).every(value => ['extension', 'skill', 'theme', 'prompt', 'package'].includes(value))) {
      throw new Error('插件目录包含无效类型')
    }
    if (!name?.trim() || name.length > 256 || !path || path.length > 2_048
      || description.length > 8_192 || type.length > 128 || items.length >= CATALOG_MAX_ITEMS) {
      throw new Error('插件目录包含无效或过大的包信息')
    }

    const source = normalizePackageSource(parseInstallSource(block, name))
    const packageUrl = new URL(path, PI_PLUGIN_STORE_URL)
    const npmLink = block.match(/href="(https:\/\/www\.npmjs\.com\/package\/[^"]+)"/i)?.[1]
    const npmUrl = npmLink ? decodeHtml(npmLink) : undefined
    if (source.length > 2_048 || (npmUrl && !isOfficialPluginUrl(npmUrl, 'npm'))
      || !isOfficialPluginUrl(packageUrl.toString(), 'package')) {
      throw new Error('插件目录包含无效的包链接或安装源')
    }
    const downloads = Number(attribute(block, 'data-package-downloads'))
    items.push({
      name,
      description,
      type,
      source,
      packageUrl: packageUrl.toString(),
      npmUrl,
      downloads: Number.isSafeInteger(downloads) && downloads > 0 ? downloads : undefined
    })
  }
  if (items.length === 0) throw new Error('插件目录暂时没有可用包')
  return items
}

export function normalizePackageSource(source: string): string {
  const value = source.trim()
  if (!value || value.length > 2048 || value.startsWith('-') || /[\s\u0000-\u001f\u007f]/.test(value)
    || /[?]/.test(value) || /(?:token|password|secret|credential|authorization)=/i.test(value)) {
    throw new Error('请输入有效的 npm: 包名、Git 地址或本地路径')
  }
  if (!isAbsolute(value) && !/^(npm:|git:|https?:\/\/|ssh:\/\/|git:\/\/|\.?\.?(?:\/|$)|\/)/i.test(value)) {
    throw new Error('插件源必须以 npm:、git:、URL 或本地路径开头')
  }
  if (/^npm:/i.test(value) && !/^npm:(?:@[a-z0-9][a-z0-9._-]*\/)?[a-z0-9][a-z0-9._-]*(?:@[a-z0-9*~^<>=][a-z0-9.*+~^<>=|_-]*)?$/i.test(value)) {
    throw new Error('无效 npm 插件源')
  }
  const urlValue = value.replace(/^git:(?=[a-z]+:\/\/)/i, '')
  if (/^[a-z]+:\/\//i.test(urlValue)) {
    const url = new URL(urlValue)
    if (!['http:', 'https:', 'ssh:', 'git:'].includes(url.protocol) || url.username || url.password || url.search) {
      throw new Error('插件源需要无内嵌凭据的地址')
    }
  } else if (/^git:/i.test(value) && !/^git:(?:(?:github|gitlab|bitbucket):)?[a-z0-9][a-z0-9._-]*\/[a-z0-9][a-z0-9._/-]*(?:[@#][a-z0-9][a-z0-9._/-]*)?$/i.test(value)) {
    throw new Error('无效 Git 插件源')
  }
  return value
}

export function isOfficialPluginUrl(value: string, kind: 'package' | 'npm'): boolean {
  try {
    if (value.length > 2048 || /[\u0000-\u0020\u007f]/.test(value)) return false
    const url = new URL(value)
    return url.protocol === 'https:' && !url.username && !url.password && !url.search && !url.hash
      && url.origin === (kind === 'package' ? 'https://pi.dev' : 'https://www.npmjs.com')
      && url.pathname.startsWith(kind === 'package' ? '/packages/' : '/package/')
  } catch { return false }
}

function findExecutable(command: string, pathValue = process.env.PATH ?? ''): string | null {
  const extensions = process.platform === 'win32'
    ? (process.env.PATHEXT ?? '.EXE;.CMD;.BAT;.COM').split(';')
    : ['']
  const candidates = isAbsolute(command)
    ? [command]
    : pathValue.split(delimiter).filter(Boolean).flatMap((directory) => (
        extensions.map((extension) => join(directory, `${command}${extension}`))
      ))
  for (const candidate of candidates) {
    try {
      accessSync(candidate, process.platform === 'win32' ? constants.F_OK : constants.X_OK)
      return candidate
    } catch {
      // Continue through PATH candidates.
    }
  }
  return null
}

function withPackageManagerCommand(settings: SettingsManager, command: string): SettingsManager {
  return new Proxy(settings, {
    get(target, property) {
      if (property === 'getNpmCommand') return () => [command]
      const value = Reflect.get(target, property, target) as unknown
      return typeof value === 'function' ? value.bind(target) : value
    }
  })
}

/** Fetches the official catalog and installs packages through pi's own manager. */
export class PluginManager {
  private catalogCache: CatalogCache | null = null
  private catalogPending: Promise<PluginCatalogItem[]> | null = null
  private readonly pending = new Set<Promise<unknown>>()
  private readonly catalogControllers = new Set<AbortController>()
  private closing = false
  private shutdownPromise: Promise<void> | null = null
  private agentDir: string | null = null
  private home: string | null = null
  private node: string | null = null
  private readonly scopeId = randomUUID()
  private installedPending: Promise<string[]> | null = null
  private mutationTail: Promise<unknown> = Promise.resolve()

  constructor(private readonly dependencies: PluginManagerDependencies = {}) {}

  private run<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closing) return Promise.reject(new Error('插件管理器正在关闭'))
    const promise = Promise.resolve().then(operation)
    this.pending.add(promise)
    void promise.then(() => this.pending.delete(promise), () => this.pending.delete(promise))
    return promise
  }

  shutdown(): Promise<void> {
    if (this.shutdownPromise) return this.shutdownPromise
    this.closing = true
    this.shutdownPromise = Promise.allSettled([...this.pending]).then(() => undefined)
    for (const controller of this.catalogControllers) controller.abort(new Error('插件管理器正在关闭'))
    return this.shutdownPromise
  }

  private getAgentDir(): string {
    if (this.agentDir === null) {
      const agentDir = (this.dependencies.getAgentDir ?? getAgentDir)()
      if (!agentDir || !isAbsolute(agentDir)) throw new Error('SDK agentDir 必须是绝对路径')
      this.agentDir = agentDir
    }
    return this.agentDir
  }

  /** Cache-only handoff: no fetch, settings read, SDK construction or root capture. */
  getCachedCatalog(): { items: PluginCatalogItem[]; stale: boolean } | null {
    return this.catalogCache ? { items: this.catalogCache.items.map(item => ({ ...item })), stale: Date.now() - this.catalogCache.loadedAt >= CATALOG_TTL_MS } : null
  }

  /** Native composition requires explicit fixed runtime and configuration roots. No probing. */
  get nativeRuntimeAvailable(): boolean {
    return !!this.dependencies.nodeExecutable && !!this.dependencies.getAgentDir
  }

  getUserScope(): { kind: 'agent-user'; id: string; label: string } {
    if (!this.dependencies.getAgentDir) throw new Error('原生插件作用域需要显式 Agent 根')
    this.getAgentDir()
    this.getHome()
    return { kind: 'agent-user', id: this.scopeId, label: '当前 Agent 用户级包配置' }
  }

  private getHome(): string {
    if (this.home === null) {
      const home = (this.dependencies.homeDir ?? homedir)()
      if (!isAbsolute(home)) throw new Error('插件 home 必须是绝对路径')
      this.home = home
    }
    return this.home
  }

  getCatalog(refresh = false): Promise<PluginCatalogItem[]> {
    if (this.closing) return Promise.reject(new Error('插件管理器正在关闭'))
    if (this.catalogPending) return this.catalogPending
    if (!refresh && this.catalogCache && Date.now() - this.catalogCache.loadedAt < CATALOG_TTL_MS) {
      return Promise.resolve(this.catalogCache.items)
    }
    const pending = this.fetchCatalog().finally(() => {
      this.pending.delete(pending)
      this.catalogPending = null
    })
    this.catalogPending = pending
    this.pending.add(pending)
    return pending
  }

  private async fetchCatalog(): Promise<PluginCatalogItem[]> {
    if (this.closing) throw new Error('插件管理器正在关闭')
    const controller = new AbortController()
    this.catalogControllers.add(controller)
    const timeout = setTimeout(() => controller.abort(new Error('插件目录请求超时（20 秒）')), 20_000)
    let response: Response | undefined
    try {
      let url = PI_PLUGIN_STORE_URL
      for (let redirects = 0; ; redirects++) {
        response = await (this.dependencies.fetch ?? fetch)(url, {
          headers: { accept: 'text/html', 'user-agent': 'Pion/0.1' },
          signal: controller.signal, redirect: 'manual', credentials: 'omit'
        })
        if (![301, 302, 303, 307, 308].includes(response.status)) break
        const location = response.headers.get('location')
        await response.body?.cancel()
        if (redirects >= 3 || !location) throw new Error('插件目录重定向无效')
        const next = new URL(location, url)
        if (next.origin !== 'https://pi.dev' || next.username || next.password || next.search || next.hash
          || !/^\/packages(?:\/|$)/.test(next.pathname)) throw new Error('插件目录重定向来源无效')
        url = next.toString()
      }
      if (!response.ok) throw new Error(`插件目录请求失败（HTTP ${response.status}）`)
      const items = parsePackageCatalog(await readCatalogHtml(response, controller.signal))
      this.catalogCache = { loadedAt: Date.now(), items }
      return items
    } catch (error) {
      controller.abort(error)
      await response?.body?.cancel().catch(() => {})
      throw controller.signal.reason
    } finally {
      clearTimeout(timeout)
      this.catalogControllers.delete(controller)
    }
  }

  getInstalled(): Promise<string[]> {
    if (this.closing) return Promise.reject(new Error('插件管理器正在关闭'))
    if (this.installedPending) return this.installedPending
    const pending = this.run(async () => {
      await this.mutationTail
      return this.readInstalled()
    }).finally(() => { if (this.installedPending === pending) this.installedPending = null })
    this.installedPending = pending
    return pending
  }

  private readInstalled(): string[] {
    const agentDir = this.getAgentDir()
    const settings = this.createSettingsManager(agentDir)
    const errors = settings.drainErrors()
    if (errors.length) throw new Error('插件用户级配置读取失败')
    return [...new Set((settings.getGlobalSettings().packages ?? []).map((entry) => {
      const source = typeof entry === 'string' ? entry : entry.source
      const normalized = normalizePackageSource(source)
      if (isAbsolute(normalized)) return normalized
      if (normalized.startsWith('./') || normalized.startsWith('../')) return resolve(agentDir, normalized)
      return normalized
    }))]
  }

  private mutate<T>(operation: () => Promise<T>, beforeDispatch?: PluginMutationGuard): Promise<T> {
    const previous = this.mutationTail
    const pending = this.run(async () => { await previous; beforeDispatch?.('admit'); return operation() })
    this.mutationTail = pending.then(() => undefined, () => undefined)
    return pending
  }

  install(source: string, beforeDispatch?: PluginMutationGuard): Promise<PluginInstallResult> {
    return this.mutate(async () => {
      const normalized = normalizePackageSource(source)
      const output = await this.runPackageAction('install', normalized, beforeDispatch)
      return { source: normalized, output }
    }, beforeDispatch)
  }

  uninstall(source: string, beforeDispatch?: PluginMutationGuard): Promise<PluginUninstallResult> {
    return this.mutate(async () => {
      const normalized = normalizePackageSource(source)
      const output = await this.runPackageAction('remove', normalized, beforeDispatch)
      return { source: normalized, output }
    }, beforeDispatch)
  }

  private async runPackageAction(action: 'install' | 'remove', source: string, beforeDispatch?: PluginMutationGuard): Promise<string> {
    const agentDir = this.getAgentDir()
    const settings = this.createSettingsManager(agentDir)
    const readErrors = settings.drainErrors()
    if (readErrors.length) throw new Error('插件用户级配置读取失败', { cause: readErrors[0].error })
    const completed = '插件命令已完成，请刷新实际已安装列表。'
    const configuredCommand = settings.getNpmCommand()
    const npmAvailable = configuredCommand?.length ? true : this.resolveExecutable('npm') !== null
    if (npmAvailable) {
      await this.runPiCommand([action, source], agentDir, beforeDispatch)
      return completed
    }

    const fallbackCommand = this.resolveExecutable('bun') ?? this.resolveExecutable('pnpm')
    if (!fallbackCommand) {
      if (!source.toLocaleLowerCase().startsWith('npm:')) {
        await this.runPiCommand([action, source], agentDir, beforeDispatch)
        return completed
      }
      throw new Error('未找到 npm、bun 或 pnpm，无法管理 npm 插件。请安装任一包管理器，或在 Pi 设置中配置 npmCommand。')
    }

    let manager: Pick<DefaultPackageManager, 'installAndPersist' | 'removeAndPersist'>
    try {
      manager = (this.dependencies.createPackageManager ?? ((options: ConstructorParameters<typeof DefaultPackageManager>[0]) => new DefaultPackageManager(options)))({
        cwd: this.getHome(),
        agentDir,
        settingsManager: withPackageManagerCommand(settings, fallbackCommand)
      })
    } catch (cause) {
      throw new Error('插件操作失败', { cause })
    }
    try {
      beforeDispatch?.('dispatch')
      try {
        // SDK promises expose no independent proof of their internal process or I/O closure.
        if (action === 'install') {
          await manager.installAndPersist(source)
        } else {
          const removed = await manager.removeAndPersist(source)
          if (!removed) throw new Error('插件源未匹配已安装配置')
        }
      } catch (cause) {
        throw new Error('插件操作失败', { cause })
      }
    } finally {
      try { await settings.flush() }
      catch (cause) { throw new Error('无法保存 Pi 插件设置', { cause }) }
    }
    const settingsErrors = settings.drainErrors()
    if (settingsErrors.length > 0) {
      throw new Error('无法保存 Pi 插件设置', { cause: settingsErrors[0].error })
    }
    return completed
  }

  private createSettingsManager(agentDir: string): SettingsManager {
    try {
      return this.dependencies.createSettingsManager?.(this.getHome(), agentDir)
        ?? SettingsManager.create(this.getHome(), agentDir)
    } catch (cause) {
      throw new Error('插件用户级配置读取失败', { cause })
    }
  }

  private resolveExecutable(command: string): string | null {
    return this.dependencies.findExecutable
      ? this.dependencies.findExecutable(command)
      : findExecutable(command)
  }

  private async runPiCommand(args: string[], agentDir: string, beforeDispatch?: PluginMutationGuard): Promise<void> {
    const cliPath = piCliPath()
    const node = this.node ?? this.dependencies.nodeExecutable?.()
    if (!node || !isAbsolute(node) || node.includes('\0') || !statSync(node).isFile()) {
      throw new Error('插件 CLI 需要显式的绝对 Node 可执行文件路径')
    }
    accessSync(node, process.platform === 'win32' ? constants.F_OK : constants.X_OK)
    this.node = node
    const home = this.getHome()
    const env: NodeJS.ProcessEnv = { ...process.env, PI_CODING_AGENT_DIR: agentDir, NO_COLOR: '1', HOME: home }
    if (process.platform === 'win32') {
      // Windows environment keys are case-insensitive; retire inherited home aliases.
      for (const key of Object.keys(env)) {
        if (/^(HOME|USERPROFILE|HOMEDRIVE|HOMEPATH)$/i.test(key)) delete env[key]
      }
      const drive = win32.parse(home).root.replace(/[\\/]$/, '')
      Object.assign(env, { HOME: home, USERPROFILE: home, HOMEDRIVE: drive, HOMEPATH: home.slice(drive.length) })
    }
    // execFile's callback may run on error before the child and its stdio close.
    return await new Promise<void>((resolvePromise, reject) => {
      let callbackDone = false
      let closed = false
      let failure: Error | null = null
      const finish = (): void => {
        if (!callbackDone || !closed) return
        if (failure) reject(new ClosedPluginCliFailure('插件操作失败', { cause: failure }))
        else resolvePromise()
      }
      beforeDispatch?.('dispatch')
      let child: ReturnType<typeof execFile>
      try {
        child = execFile(node, [cliPath, ...args], {
          cwd: home,
          env,
          encoding: 'utf8',
          maxBuffer: MAX_BUFFER,
          timeout: CLI_TIMEOUT_MS
        }, (error) => {
          callbackDone = true
          failure = error
          finish()
        })
      } catch (cause) {
        reject(new Error('插件操作失败', { cause }))
        return
      }
      child.once('close', () => {
        closed = true
        finish()
      })
    })
  }
}
