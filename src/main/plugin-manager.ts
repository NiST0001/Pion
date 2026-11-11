import { execFile } from 'node:child_process'
import { accessSync, constants, statSync } from 'node:fs'
import { homedir } from 'node:os'
import { basename, delimiter, isAbsolute, join, resolve } from 'node:path'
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
const CLI_TIMEOUT_MS = 5 * 60 * 1000
const MAX_BUFFER = 4 * 1024 * 1024

interface CatalogCache {
  loadedAt: number
  items: PluginCatalogItem[]
}

interface PluginManagerDependencies {
  getAgentDir?: () => string
  createSettingsManager?: (cwd: string, agentDir: string) => SettingsManager
  findExecutable?: (command: string) => string | null
  nodeExecutable?: () => string
}

function decodeHtml(value: string): string {
  return value
    .replace(/&#(\d+);/g, (_match, code: string) => String.fromCodePoint(Number(code)))
    .replace(/&#x([\da-f]+);/gi, (_match, code: string) => String.fromCodePoint(Number.parseInt(code, 16)))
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

function parsePackageCatalog(html: string): PluginCatalogItem[] {
  const items: PluginCatalogItem[] = []
  const cards = html.matchAll(/<article\b[^>]*data-package-card="true"[^>]*>[\s\S]*?<\/article>/gi)
  for (const match of cards) {
    const block = match[0]
    const name = attribute(block, 'data-package-name')
    const path = attribute(block, 'data-package-path')
    if (!name || !path) continue

    const source = parseInstallSource(block, name)
    const packageUrl = new URL(path, PI_PLUGIN_STORE_URL).toString()
    const npmUrl = block.match(/href="(https:\/\/www\.npmjs\.com\/package\/[^"]+)"/i)?.[1]
    const downloads = Number(attribute(block, 'data-package-downloads'))
    items.push({
      name,
      description: classText(block, 'packages-desc'),
      type: attribute(block, 'data-package-types') || 'package',
      source,
      packageUrl,
      npmUrl,
      downloads: Number.isFinite(downloads) && downloads > 0 ? downloads : undefined
    })
  }
  return items
}

function normalizePackageSource(source: string): string {
  const value = source.trim()
  if (!value || value.startsWith('-') || /\s/.test(value)) {
    throw new Error('请输入有效的 npm: 包名、Git 地址或本地路径')
  }
  if (!/^(npm:|git:|https?:\/\/|ssh:\/\/|git:\/\/|\.?\.?(?:\/|$)|\/)/i.test(value)) {
    throw new Error('插件源必须以 npm:、git:、URL 或本地路径开头')
  }
  return value
}

function formatCommandOutput(stdout: string, stderr: string): string {
  return [stdout.trim(), stderr.trim()].filter(Boolean).join('\n').trim()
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
  private readonly pending = new Set<Promise<unknown>>()
  private readonly catalogControllers = new Set<AbortController>()
  private closing = false
  private shutdownPromise: Promise<void> | null = null
  private agentDir: string | null = null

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
    for (const controller of this.catalogControllers) controller.abort()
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

  getCatalog(): Promise<PluginCatalogItem[]> {
    return this.run(() => this.loadCatalog())
  }

  private async loadCatalog(): Promise<PluginCatalogItem[]> {
    if (this.closing) throw new Error('插件管理器正在关闭')
    const now = Date.now()
    if (this.catalogCache && now - this.catalogCache.loadedAt < CATALOG_TTL_MS) {
      return this.catalogCache.items
    }

    const controller = new AbortController()
    this.catalogControllers.add(controller)
    const timeout = setTimeout(() => controller.abort(), 20_000)
    try {
      const response = await fetch(PI_PLUGIN_STORE_URL, {
        headers: { accept: 'text/html', 'user-agent': 'Pion/0.1' },
        signal: controller.signal
      })
      if (!response.ok) throw new Error(`插件目录请求失败（HTTP ${response.status}）`)
      const items = parsePackageCatalog(await response.text())
      if (items.length === 0) throw new Error('插件目录暂时没有可用包')
      if (this.closing) throw new Error('插件管理器正在关闭')
      this.catalogCache = { loadedAt: now, items }
      return items
    } finally {
      clearTimeout(timeout)
      this.catalogControllers.delete(controller)
    }
  }

  getInstalled(): Promise<string[]> {
    return this.run(async () => this.readInstalled())
  }

  private readInstalled(): string[] {
    const agentDir = this.getAgentDir()
    const settings = this.createSettingsManager(agentDir)
    return [...new Set(settings.getPackages().map((entry) => {
      const source = typeof entry === 'string' ? entry : entry.source
      if (isAbsolute(source)) return source
      if (source.startsWith('./') || source.startsWith('../')) return resolve(agentDir, source)
      return source
    }))]
  }

  install(source: string): Promise<PluginInstallResult> {
    return this.run(async () => {
      const normalized = normalizePackageSource(source)
      const output = await this.runPackageAction('install', normalized)
      return { source: normalized, output }
    })
  }

  uninstall(source: string): Promise<PluginUninstallResult> {
    return this.run(async () => {
      const normalized = normalizePackageSource(source)
      const output = await this.runPackageAction('remove', normalized)
      return { source: normalized, output }
    })
  }

  private async runPackageAction(action: 'install' | 'remove', source: string): Promise<string> {
    const agentDir = this.getAgentDir()
    const settings = this.createSettingsManager(agentDir)
    const configuredCommand = settings.getNpmCommand()
    const npmAvailable = configuredCommand?.length ? true : this.resolveExecutable('npm') !== null
    if (npmAvailable) {
      const result = await this.runPiCommand([action, source], agentDir)
      return formatCommandOutput(result.stdout, result.stderr)
    }

    const fallbackCommand = this.resolveExecutable('bun') ?? this.resolveExecutable('pnpm')
    if (!fallbackCommand) {
      if (!source.toLocaleLowerCase().startsWith('npm:')) {
        const result = await this.runPiCommand([action, source], agentDir)
        return formatCommandOutput(result.stdout, result.stderr)
      }
      throw new Error('未找到 npm、bun 或 pnpm，无法管理 npm 插件。请安装任一包管理器，或在 Pi 设置中配置 npmCommand。')
    }

    const manager = new DefaultPackageManager({
      cwd: homedir(),
      agentDir,
      settingsManager: withPackageManagerCommand(settings, fallbackCommand)
    })
    try {
      // SDK promises expose no independent proof of their internal process or I/O closure.
      if (action === 'install') {
        await manager.installAndPersist(source)
      } else {
        const removed = await manager.removeAndPersist(source)
        if (!removed) throw new Error(`No matching package found for ${source}`)
      }
    } finally {
      await settings.flush()
    }
    const settingsErrors = settings.drainErrors()
    if (settingsErrors.length > 0) {
      const details = settingsErrors.map(({ scope, path, error }) => (
        `${scope}${path ? ` (${path})` : ''}: ${error.message}`
      )).join('\n')
      throw new Error(`无法保存 Pi 插件设置：${details}`)
    }
    // Windows 上解析到的是 bun.cmd / pnpm.exe，展示时去掉可执行扩展名
    const label = basename(fallbackCommand).replace(/\.(exe|cmd|bat|com)$/i, '')
    return `系统未提供 npm，已使用 ${label} ${action === 'install' ? '安装' : '卸载'} ${source}`
  }

  private createSettingsManager(agentDir: string): SettingsManager {
    return this.dependencies.createSettingsManager?.(homedir(), agentDir)
      ?? SettingsManager.create(homedir(), agentDir)
  }

  private resolveExecutable(command: string): string | null {
    return this.dependencies.findExecutable
      ? this.dependencies.findExecutable(command)
      : findExecutable(command)
  }

  private async runPiCommand(args: string[], agentDir: string): Promise<{ stdout: string; stderr: string }> {
    const cliPath = piCliPath()
    const node = this.dependencies.nodeExecutable?.()
    if (!node || !isAbsolute(node) || node.includes('\0') || !statSync(node).isFile()) {
      throw new Error('插件 CLI 需要显式的绝对 Node 可执行文件路径')
    }
    accessSync(node, process.platform === 'win32' ? constants.F_OK : constants.X_OK)
    // execFile's callback may run on error before the child and its stdio close.
    return await new Promise((resolvePromise, reject) => {
      let callbackDone = false
      let closed = false
      let result: { stdout: string; stderr: string } | undefined
      let failure: Error | null = null
      const finish = (): void => {
        if (!callbackDone || !closed) return
        if (failure) reject(failure)
        else if (result) resolvePromise(result)
        else reject(new Error('插件操作结果未知'))
      }
      const child = execFile(node, [cliPath, ...args], {
        cwd: homedir(),
        env: { ...process.env, PI_CODING_AGENT_DIR: agentDir, NO_COLOR: '1' },
        encoding: 'utf8',
        maxBuffer: MAX_BUFFER,
        timeout: CLI_TIMEOUT_MS
      }, (error, stdout, stderr) => {
        callbackDone = true
        const output = formatCommandOutput(String(stdout ?? ''), String(stderr ?? ''))
        if (error) failure = new Error(output || error.message || '插件操作失败')
        else result = { stdout, stderr }
        finish()
      })
      child.once('close', () => {
        closed = true
        finish()
      })
    })
  }
}
