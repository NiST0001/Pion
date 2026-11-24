import { spawn as nodeSpawn } from 'node:child_process'
import type { ChildProcess, SpawnOptions } from 'node:child_process'
import { isAbsolute } from 'node:path'
import { getSystemErrorName } from 'node:util'
import {
  formatSessionCompletionNotification, formatToolPermissionNotification,
  type NotificationSessionContext, type SessionCompletionNotice
} from '../../../main/system-notifications'
import type { ToolPermissionRequest } from '../../../shared/types'

export type NativeNotificationSpawn = (
  executable: string, args: string[], options: SpawnOptions
) => ChildProcess

export interface NativeNotificationOptions {
  /** Explicit notify-send-compatible binary. Missing/invalid configuration remains unavailable. */
  executable?: string
  assertCurrent(): void
  /** Called with the original pending object immediately before dispatch. */
  assertRequestCurrent?(request: ToolPermissionRequest, context: NotificationSessionContext): void
  spawn?: NativeNotificationSpawn
  platform?: NodeJS.Platform
  environment?: NodeJS.ProcessEnv
  /** Marks the operation failed; never kills or releases a pending helper. */
  timeoutMs?: number
}

export interface NativeNotificationSnapshot {
  available: boolean
  retired: boolean
  pending: number
  closeUnknown: boolean
  activation: 'unavailable'
  lastDelivery: 'none' | 'submitted' | 'failed'
}

const SAFE_ERROR = 'Native notification helper request failed'

/** Pango text escaping is separate from the shared bounded display formatter. */
export function escapePango(value: string): string {
  return value.replace(/[&<>"']/g, character => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&apos;'
  })[character]!)
}

/**
 * Owner-fed notification sink; no SDK reads, source registration, or activation channel.
 * Success means submission to the local helper interface, with no desktop-display receipt.
 */
export class NativeNotificationService {
  private retired = false
  private lastDelivery: NativeNotificationSnapshot['lastDelivery'] = 'none'
  private readonly configured: boolean
  private readonly pending = new Set<Promise<void>>()
  private readonly unknown = new Set<object>()
  private readonly spawn: NativeNotificationSpawn
  private readonly env: NodeJS.ProcessEnv = {}
  private readonly timeoutMs: number
  private readonly options: NativeNotificationOptions

  constructor(options: NativeNotificationOptions) {
    this.options = { ...options }
    const executable = options.executable
    this.configured = (options.platform ?? process.platform) === 'linux'
      && typeof executable === 'string' && isAbsolute(executable) && !executable.includes('\0')
    this.spawn = options.spawn ?? nodeSpawn
    this.timeoutMs = Number.isFinite(options.timeoutMs) && options.timeoutMs! > 0
      ? options.timeoutMs! : 30_000
    const environment = options.environment ?? process.env
    for (const key of ['HOME', 'WAYLAND_DISPLAY', 'DISPLAY', 'XDG_RUNTIME_DIR', 'XDG_SESSION_TYPE',
      'XDG_CURRENT_DESKTOP', 'XDG_SESSION_DESKTOP', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_DATA_DIRS',
      'DBUS_SESSION_BUS_ADDRESS', 'LANG', 'LANGUAGE', 'LC_ALL', 'LC_CTYPE']) {
      if (environment[key] !== undefined) this.env[key] = environment[key]
    }
  }

  snapshot(): NativeNotificationSnapshot {
    return { available: this.configured && !this.retired, retired: this.retired,
      pending: this.pending.size, closeUnknown: this.unknown.size > 0, activation: 'unavailable',
      lastDelivery: this.lastDelivery }
  }

  completion(info: SessionCompletionNotice, assertSource: () => void = () => {}): Promise<void> {
    return this.dispatch(formatSessionCompletionNotification(info), assertSource)
  }

  permission(request: ToolPermissionRequest, context: NotificationSessionContext = {}): Promise<void> {
    const notice = formatToolPermissionNotification(request, context)
    // The Electron formatter's activation hint requires a click bridge absent here.
    notice.body = notice.body.replace(/\n点击返回 Pion 确认$/, '')
    return this.dispatch(notice, () => {
      this.options.assertRequestCurrent?.(request, context)
      if (!Number.isFinite(request.timeoutAt) || request.timeoutAt <= Date.now()) throw new Error(SAFE_ERROR)
    })
  }

  private check(assertSource: () => void): void {
    if (!this.configured || this.retired) throw new Error(SAFE_ERROR)
    this.options.assertCurrent()
    assertSource()
  }

  private dispatch(notice: { title: string; body: string }, assertSource: () => void): Promise<void> {
    const work = Promise.resolve().then(() => {
      // This microtask is the final owner/deadline boundary, immediately before spawn.
      try {
        if (this.unknown.size) throw new Error(SAFE_ERROR)
        this.check(assertSource)
      } catch { throw new Error(SAFE_ERROR) }
      return this.run(['--app-name=Pion', '--', escapePango(notice.title), escapePango(notice.body)]).then(
        () => { if (!this.retired) this.lastDelivery = 'submitted' },
        error => { if (!this.retired) this.lastDelivery = 'failed'; throw error }
      )
    }).then(() => {
      // Retired owners still join real closure, while late success is suppressed.
      try { this.check(assertSource) } catch { throw new Error(SAFE_ERROR) }
    })
    this.pending.add(work)
    void work.finally(() => { this.pending.delete(work) }).catch(() => {})
    return work
  }

  private run(args: string[]): Promise<void> {
    const token = {}
    return new Promise<void>((resolve, reject) => {
      const executable = this.options.executable!
      let child: ChildProcess
      try {
        child = this.spawn(executable, args, { cwd: '/', shell: false,
          stdio: ['pipe', 'pipe', 'pipe'], env: { ...this.env } })
      } catch {
        // An injected/unknown synchronous spawn failure supplies no local-close evidence.
        this.unknown.add(token)
        return
      }
      let failed = false
      let spawned = false
      let output = false
      let failure: NodeJS.ErrnoException | undefined
      let errorCount = 0
      let exit: { code: number | null; signal: NodeJS.Signals | null } | undefined
      let close: typeof exit
      let stdinEnded = false
      const streamsClosed = { stdin: false, stdout: false, stderr: false }
      let settled = false
      const timeout = setTimeout(() => {
        failed = true
        this.unknown.add(token)
        // No kill, retry, or logical-timeout release; actual events remain attached.
      }, this.timeoutMs)
      timeout.unref?.()
      const notExecuted = (): boolean => {
        if (!failure || errorCount !== 1 || spawned || output || child.pid !== undefined || exit || !close
          || !['ENOENT', 'EACCES', 'EINVAL'].includes(failure.code ?? '')
          || typeof failure.errno !== 'number' || failure.errno >= 0 || close.code !== failure.errno
          || close.signal !== null || failure.path !== executable || failure.syscall !== `spawn ${executable}`) return false
        try { if (getSystemErrorName(failure.errno) !== failure.code) return false } catch { return false }
        const spawnargs = (failure as NodeJS.ErrnoException & { spawnargs?: unknown }).spawnargs
        return Array.isArray(spawnargs) && spawnargs.length === args.length
          && spawnargs.every((arg, index) => arg === args[index])
          && child.spawnfile === executable && child.spawnargs.length === args.length + 1
          && child.spawnargs[0] === executable && child.spawnargs.slice(1).every((arg, index) => arg === args[index])
      }
      const finish = (): void => {
        if (settled || !close) return
        const neverExecuted = notExecuted()
        if ((!exit || exit.code !== close.code || exit.signal !== close.signal) && !neverExecuted) {
          this.unknown.add(token)
          return
        }
        if (!streamsClosed.stdin || !streamsClosed.stdout || !streamsClosed.stderr || !stdinEnded) {
          this.unknown.add(token)
          return
        }
        settled = true
        clearTimeout(timeout)
        this.unknown.delete(token)
        if (failed || neverExecuted || !spawned || close.code !== 0 || close.signal !== null) reject(new Error(SAFE_ERROR))
        else resolve()
      }
      const recordFailure = (): void => { failed = true }
      child.once('spawn', () => { spawned = true })
      child.on('error', (error: NodeJS.ErrnoException) => {
        failed = true; failure ??= error; errorCount += 1
      })
      child.once('exit', (code, signal) => { exit = { code, signal }; finish() })
      child.once('close', (code, signal) => { close = { code, signal }; finish() })
      for (const name of ['stdin', 'stdout', 'stderr'] as const) {
        const stream = child[name]
        if (!stream) { failed = true; this.unknown.add(token); continue }
        stream.on('error', recordFailure)
        stream.once('close', () => { streamsClosed[name] = true; finish() })
      }
      // Drain output without retaining or projecting raw helper text.
      for (const stream of [child.stdout, child.stderr]) {
        stream?.on('data', () => { output = true })
        stream?.resume()
      }
      if (child.stdin) {
        try {
          child.stdin.end((error?: Error | null) => { failed ||= Boolean(error); stdinEnded = true; finish() })
        } catch { failed = true; this.unknown.add(token) }
      }
    })
  }

  retire(): void { this.retired = true }

  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
  }
}
