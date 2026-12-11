import { randomUUID } from 'node:crypto'
import { isAbsolute } from 'node:path'
import type { CommandRunner, CommandResult } from '../../../main/command-runner'
import { NativeSystemHelperRunner } from './helper-runner'
import {
  formatSessionCompletionNotification, formatToolPermissionNotification,
  type NotificationSessionContext, type SessionCompletionNotice
} from '../../../main/system-notifications'
import type { ToolPermissionRequest } from '../../../shared/types'

export interface NativeNotificationOptions {
  /** Optional absolute override; ordinary Linux delivery resolves notify-send through PATH. */
  executable?: string
  assertCurrent(): void
  /** Called with the original pending object immediately before dispatch. */
  assertRequestCurrent?(request: ToolPermissionRequest, context: NotificationSessionContext): void
  runner?: Pick<CommandRunner, 'run'>
  platform?: NodeJS.Platform
  environment?: NodeJS.ProcessEnv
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

/** Owner-fed sink. Construction/state never probes the OS or requests SDK data.
 * Success records local helper submission, with no desktop-display receipt.
 */
export class NativeNotificationService {
  private retired = false
  private lastDelivery: NativeNotificationSnapshot['lastDelivery'] = 'none'
  private readonly configured: boolean
  private readonly pending = new Set<Promise<void>>()
  private readonly runner: Pick<CommandRunner, 'run'>
  private readonly executable: string
  private readonly env: NodeJS.ProcessEnv
  private readonly options: NativeNotificationOptions

  constructor(options: NativeNotificationOptions) {
    this.options = { ...options }
    const executable = options.executable
    this.configured = (options.platform ?? process.platform) === 'linux'
      && (executable === undefined || (isAbsolute(executable) && !executable.includes('\0')))
    this.executable = executable ?? 'notify-send'
    this.runner = options.runner ?? new NativeSystemHelperRunner()
    this.env = { ...(options.environment ?? process.env) }
  }

  snapshot(): NativeNotificationSnapshot {
    return { available: this.configured && !this.retired, retired: this.retired,
      pending: this.pending.size, closeUnknown: false, activation: 'unavailable',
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
      if (request.timeoutAt !== null && (!Number.isFinite(request.timeoutAt) || request.timeoutAt <= Date.now())) throw new Error(SAFE_ERROR)
    })
  }

  private check(assertSource: () => void): void {
    if (!this.configured || this.retired) throw new Error(SAFE_ERROR)
    this.options.assertCurrent()
    assertSource()
  }

  private dispatch(notice: { title: string; body: string }, assertSource: () => void): Promise<void> {
    const work = Promise.resolve().then(async () => {
      try {
        this.check(assertSource)
      } catch { throw new Error(SAFE_ERROR) }
      try {
        await this.run(['--app-name=Pion', '--', escapePango(notice.title), escapePango(notice.body)])
        this.check(assertSource)
        this.lastDelivery = 'submitted'
      } catch {
        if (!this.retired) this.lastDelivery = 'failed'
        throw new Error(SAFE_ERROR)
      }
    })
    this.pending.add(work)
    void work.finally(() => { this.pending.delete(work) }).catch(() => {})
    return work
  }

  private async run(args: string[]): Promise<void> {
    let result: CommandResult
    try {
      result = await this.runner.run(randomUUID(), {
        executable: this.executable, args, cwd: '/', timeoutMs: 0,
        inheritEnv: false, captureOutput: false, env: { ...this.env }
      }, () => {})
    } catch {
      throw new Error(SAFE_ERROR)
    }
    if (result.closeReceipt?.version !== 1 || result.closeReceipt.boundary !== 'child-and-stdio-closed') {
      throw new Error(SAFE_ERROR)
    }
    if (result.spawnError || result.cancelled || result.timedOut || result.exitCode !== 0) throw new Error(SAFE_ERROR)
  }

  retire(): void { this.retired = true }

  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
  }
}
