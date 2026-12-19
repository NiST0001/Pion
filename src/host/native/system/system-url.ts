import { randomUUID } from 'node:crypto'
import type { CommandRunner, CommandSpec } from '../../../main/command-runner'
import { desktopHelperPaths, isSystemHelperPath, NativeSystemHelperRunner } from './helper-runner'

/** Local helper request boundary only; browser/Portal/provider lifetime is independent. */
export class NativeSystemUrlOpener {
  private retired = false
  private readonly pending = new Map<string, Promise<void>>()
  private readonly cancelled = new Set<string>()
  private readonly command: CommandSpec
  constructor(executable: string | undefined, private readonly assertOwner: () => void,
    private readonly runner: Pick<CommandRunner, 'run' | 'cancel'> = new NativeSystemHelperRunner(),
    environment: NodeJS.ProcessEnv = process.env, platform: NodeJS.Platform = process.platform) {
    if (executable !== undefined && !isSystemHelperPath(platform, executable)) throw new Error('Explicit absolute external opener required')
    const defaults = desktopHelperPaths(platform, environment)
    const opener = executable ?? defaults?.opener
    if (!opener) throw new Error('System external opener unavailable')
    this.command = { executable: opener, cwd: defaults?.cwd ?? '/',
      args: executable === undefined && platform === 'win32' ? ['url.dll,FileProtocolHandler'] : [],
      inheritEnv: false, captureOutput: false, env: { ...environment } }
  }
  private check(preDispatch: () => void): void {
    if (this.retired) throw new Error('External opener retired')
    this.assertOwner(); preDispatch()
  }
  openExternal = (value: string, preDispatch: () => void): Promise<void> => {
    this.check(preDispatch)
    const url = new URL(value)
    if (!['http:', 'https:'].includes(url.protocol)) throw new Error('External URL invalid')
    const id = randomUUID()
    const work = Promise.resolve().then(async () => {
      this.check(preDispatch)
      if (this.cancelled.has(id)) throw new Error('External opener cancelled before dispatch')
      const result = await this.runner.run(id, { ...this.command, args: [...this.command.args, url.href] }, () => {})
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
