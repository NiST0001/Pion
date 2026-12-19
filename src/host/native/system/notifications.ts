import { randomUUID } from 'node:crypto'
import type { CommandRunner, CommandSpec } from '../../../main/command-runner'
import { desktopHelperPaths, isSystemHelperPath, NativeSystemHelperRunner } from './helper-runner'
import {
  formatSessionCompletionNotification, formatToolPermissionNotification,
  type NotificationSessionContext, type SessionCompletionNotice
} from '../../../main/system-notifications'
import type { ToolPermissionRequest } from '../../../shared/types'

export interface NativeNotificationOptions {
  /** Absolute overrides retain the notify-send argument contract on every desktop. */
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

type Notice = { title: string; body: string }
type NotificationCommand = (notice: Notice) => CommandSpec

const MAC_NOTIFICATION = `on run argv
  display notification (item 2 of argv) with title (item 1 of argv)
end run`

// The installer registers dev.pion.native on the per-user Start menu shortcut.
// Development launches without that shortcut use PowerShell's registered notifier.
// Unicode text travels through the Windows environment, outside the command and console code page.
const WINDOWS_NOTIFICATION = String.raw`$ErrorActionPreference = 'Stop'
$manager = [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType=WindowsRuntime]
$xml = $manager::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType, Windows.UI.Notifications, ContentType=WindowsRuntime]::ToastText02)
$text = $xml.GetElementsByTagName('text')
$text[0].InnerText = $env:PION_NOTIFICATION_TITLE
$text[1].InnerText = $env:PION_NOTIFICATION_BODY
$toast = [Windows.UI.Notifications.ToastNotification, Windows.UI.Notifications, ContentType=WindowsRuntime]::new($xml)
$appId = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'
$shortcut = [IO.Path]::Combine([Environment]::GetFolderPath('Programs'), 'Oneiron.lnk')
if ([IO.File]::Exists($shortcut)) { $appId = 'dev.pion.native' }
$manager::CreateToastNotifier($appId).Show($toast)`

function notificationCommand({ executable, platform = process.platform, environment = process.env }: NativeNotificationOptions): NotificationCommand | undefined {
  const defaults = desktopHelperPaths(platform, environment)
  if (!defaults || (executable !== undefined && !isSystemHelperPath(platform, executable))) return
  const env = { ...environment }
  const command = { executable: executable ?? defaults.notifier, cwd: defaults.cwd, inheritEnv: false, captureOutput: false }
  if (executable !== undefined || platform === 'linux') {
    return ({ title, body }) => ({ ...command, env: { ...env },
      args: ['--app-name=Oneiron', '--', escapePango(title), escapePango(body)] })
  }
  if (platform === 'darwin') {
    return ({ title, body }) => ({ ...command, env: { ...env }, args: ['-e', MAC_NOTIFICATION, title, body] })
  }
  return ({ title, body }) => ({ ...command, env: { ...env, PION_NOTIFICATION_TITLE: title, PION_NOTIFICATION_BODY: body },
    args: ['-NoProfile', '-NonInteractive', '-Command', WINDOWS_NOTIFICATION] })
}

/** Owner-fed sink. Construction/state never probes the OS or requests SDK data.
 * Success records local helper submission, with no desktop-display receipt.
 */
export class NativeNotificationService {
  private retired = false
  private lastDelivery: NativeNotificationSnapshot['lastDelivery'] = 'none'
  private readonly command?: NotificationCommand
  private readonly pending = new Set<Promise<void>>()
  private readonly runner: Pick<CommandRunner, 'run'>
  private readonly options: NativeNotificationOptions

  constructor(options: NativeNotificationOptions) {
    this.options = { ...options }
    this.command = notificationCommand(options)
    this.runner = options.runner ?? new NativeSystemHelperRunner()
  }

  snapshot(): NativeNotificationSnapshot {
    return { available: !!this.command && !this.retired, retired: this.retired,
      pending: this.pending.size, closeUnknown: false, activation: 'unavailable',
      lastDelivery: this.lastDelivery }
  }

  completion(info: SessionCompletionNotice, assertSource: () => void = () => {}): Promise<void> {
    return this.dispatch(formatSessionCompletionNotification(info), assertSource)
  }

  permission(request: ToolPermissionRequest, context: NotificationSessionContext = {}): Promise<void> {
    const notice = formatToolPermissionNotification(request, context)
    // The Electron formatter's activation hint requires a click bridge absent here.
    notice.body = notice.body.replace(/\n点击返回 Oneiron 确认$/, '')
    return this.dispatch(notice, () => {
      this.options.assertRequestCurrent?.(request, context)
      if (request.timeoutAt !== null && (!Number.isFinite(request.timeoutAt) || request.timeoutAt <= Date.now())) throw new Error(SAFE_ERROR)
    })
  }

  private check(assertSource: () => void): void {
    if (this.retired) throw new Error(SAFE_ERROR)
    this.options.assertCurrent()
    assertSource()
  }

  private dispatch(notice: Notice, assertSource: () => void): Promise<void> {
    const work = Promise.resolve().then(async () => {
      if (!this.command) throw new Error(SAFE_ERROR)
      try {
        this.check(assertSource)
      } catch { throw new Error(SAFE_ERROR) }
      try {
        await this.run(this.command(notice))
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

  private async run(command: CommandSpec): Promise<void> {
    const result = await this.runner.run(randomUUID(), command, () => {})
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
