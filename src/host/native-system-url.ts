import { randomUUID } from 'node:crypto'
import { isAbsolute } from 'node:path'
import { CommandRunner } from '../main/command-runner'

/** Local helper request boundary only; browser/Portal/provider lifetime is independent. */
export class NativeSystemUrlOpener {
  private retired = false
  private readonly pending = new Map<string, Promise<void>>()
  private readonly cancelled = new Set<string>()
  private readonly env: NodeJS.ProcessEnv
  constructor(private readonly executable: string, private readonly assertOwner: () => void,
    private readonly runner = new CommandRunner(), environment: NodeJS.ProcessEnv = process.env) {
    if (!isAbsolute(executable) || executable.includes('\0')) throw new Error('Explicit absolute external opener required')
    this.env = { PATH: '/usr/bin:/bin' }
    for (const key of ['HOME', 'WAYLAND_DISPLAY', 'DISPLAY', 'XDG_RUNTIME_DIR', 'XDG_SESSION_TYPE',
      'XDG_CURRENT_DESKTOP', 'XDG_SESSION_DESKTOP', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_DATA_DIRS',
      'DBUS_SESSION_BUS_ADDRESS', 'LANG', 'LANGUAGE', 'LC_ALL', 'LC_CTYPE']) {
      if (environment[key] !== undefined) this.env[key] = environment[key]
    }
  }
  private check(preDispatch: () => void): void {
    if (this.retired) throw new Error('External opener retired')
    this.assertOwner(); preDispatch()
  }
  openExternal = (value: string, preDispatch: () => void): Promise<void> => {
    this.check(preDispatch)
    if (this.pending.size) throw new Error('External opener operation pending')
    let url: URL
    try { url = new URL(value) } catch { throw new Error('External URL invalid') }
    if (value.length > 8192 || value.includes('\0') || !['https:', 'http:'].includes(url.protocol)
      || url.username || url.password) throw new Error('External URL invalid')
    const id = randomUUID()
    const work = Promise.resolve().then(async () => {
      this.check(preDispatch)
      if (this.cancelled.has(id)) throw new Error('External opener cancelled before dispatch')
      const result = await this.runner.run(id, { executable: this.executable, args: [url.href], cwd: '/',
        timeoutMs: 30_000, inheritEnv: false, captureOutput: false, env: this.env }, () => {})
      this.check(preDispatch)
      if (result.closeReceipt?.version !== 1 || result.closeReceipt.boundary !== 'child-and-stdio-closed' || result.spawnError || result.cancelled || result.timedOut || result.exitCode !== 0) {
        throw new Error('External opener helper request failed')
      }
    })
    this.pending.set(id, work)
    void work.finally(() => { this.pending.delete(id); this.cancelled.delete(id) }).catch(() => {})
    return work
  }
  cancelCurrent(): void {
    for (const id of this.pending.keys()) {
      if (this.cancelled.has(id)) continue
      this.cancelled.add(id)
      void this.runner.cancel(id).catch(() => {})
    }
  }
  retire(): void {
    this.retired = true
    this.cancelCurrent()
  }
  async shutdown(): Promise<void> {
    this.retire()
    // Operation failure is distinct from local helper close. Every original Promise is retained.
    await Promise.allSettled([...this.pending.values()])
  }
}
