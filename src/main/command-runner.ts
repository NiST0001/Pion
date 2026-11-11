import { spawn } from 'node:child_process'
import type { ChildProcess } from 'node:child_process'
import { StringDecoder } from 'node:string_decoder'

export interface CommandSpec {
  executable: string
  args: string[]
  cwd: string
  timeoutMs: number
  env?: NodeJS.ProcessEnv
  /** Defaults to the legacy inherited environment. */
  inheritEnv?: boolean
  /** Defaults to piped output; false prevents descendants inheriting our output pipes. */
  captureOutput?: boolean
  /** Explicit, bounded pipe input; omitted commands retain ignored stdin. */
  input?: string | Buffer
}

export interface CommandChunk {
  stream: 'stdout' | 'stderr'
  text: string
}

export interface CommandResult {
  exitCode?: number
  signal?: string
  durationMs: number
  cancelled: boolean
  timedOut: boolean
  spawnError?: string
  /** Local Node child/stdio and any taskkill children have emitted close. */
  closeReceipt?: { version: 1; boundary: 'child-and-stdio-closed' }
}

interface ActiveCommand {
  child: ChildProcess
  cancelled: boolean
  timedOut: boolean
  closed: boolean
  childClosed: Promise<void>
  completion: Promise<CommandResult>
  termination?: Promise<void>
}

const TERMINATION_GRACE_MS = 2_000

/** Cancellable argv-only process runner shared by verification and workflows. */
export class CommandRunner {
  private readonly active = new Map<string, ActiveCommand>()

  isRunning(id: string): boolean {
    return this.active.has(id)
  }

  async run(
    id: string,
    spec: CommandSpec,
    onChunk: (chunk: CommandChunk) => void
  ): Promise<CommandResult> {
    if (this.active.has(id)) throw new Error(`命令 ${id} 已在运行`)
    if (spec.input !== undefined && (!(typeof spec.input === 'string' || Buffer.isBuffer(spec.input))
      || Buffer.byteLength(spec.input) > 4 * 1024 * 1024)) throw new Error('Command stdin exceeds supported bounds')
    const startedAt = Date.now()
    const child = spawn(spec.executable, spec.args, {
      cwd: spec.cwd,
      shell: false,
      detached: process.platform !== 'win32',
      stdio: [spec.input === undefined ? 'ignore' : 'pipe', spec.captureOutput === false ? 'ignore' : 'pipe', spec.captureOutput === false ? 'ignore' : 'pipe'],
      env: {
        ...(spec.inheritEnv === false ? {} : { ...process.env, CI: '1', NO_COLOR: '1', FORCE_COLOR: '0' }),
        ...spec.env
      }
    })
    let resolveClosed!: () => void
    const childClosed = new Promise<void>((resolve) => { resolveClosed = resolve })
    const active: ActiveCommand = {
      child, cancelled: false, timedOut: false, closed: false, childClosed,
      completion: undefined as unknown as Promise<CommandResult>
    }
    this.active.set(id, active)

    const stdout = new StringDecoder('utf8')
    const stderr = new StringDecoder('utf8')
    let spawnError: string | undefined
    const recordError = (error: unknown): void => {
      spawnError ??= error instanceof Error ? error.message : String(error)
    }
    const emit = (stream: CommandChunk['stream'], text: string): void => {
      if (!text) return
      try { onChunk({ stream, text }) } catch (error) {
        recordError(error)
        this.requestTermination(active)
      }
    }
    const outputError = (error: Error): void => {
      recordError(error)
      this.requestTermination(active)
    }
    child.stdout?.on('error', outputError)
    child.stderr?.on('error', outputError)
    child.stdout?.on('data', (data: Buffer) => {
      try { emit('stdout', stdout.write(data)) } catch (error) { outputError(error as Error) }
    })
    child.stderr?.on('data', (data: Buffer) => {
      try { emit('stderr', stderr.write(data)) } catch (error) { outputError(error as Error) }
    })

    // Callback completion and the actual stdin close are separate receipts.
    // Missing callbacks keep the operation held even after child close.
    let inputCompletion: Promise<void> = Promise.resolve()
    const sendInput = (): void => {
      if (spec.input === undefined) return
      const stdin = child.stdin
      if (!stdin) { recordError(new Error('Command stdin pipe missing')); this.requestTermination(active); return }
      const closed = new Promise<void>(resolve => { stdin.once('close', resolve) })
      stdin.on('error', outputError)
      let resolveWrite!: () => void
      let resolveEnd!: () => void
      const written = new Promise<void>(resolve => { resolveWrite = resolve })
      const ended = new Promise<void>(resolve => { resolveEnd = resolve })
      inputCompletion = Promise.all([closed, written, ended]).then(() => {})
      try {
        stdin.write(spec.input, error => { if (error) outputError(error); resolveWrite() })
      } catch (error) { outputError(error as Error); resolveWrite() }
      try {
        stdin.end((error?: Error | null) => { if (error) outputError(error); resolveEnd() })
      } catch (error) { outputError(error as Error); resolveEnd() }
    }

    active.completion = new Promise<CommandResult>((resolve) => {
      const timeout = setTimeout(() => {
        active.timedOut = true
        this.requestTermination(active)
      }, Math.max(1_000, spec.timeoutMs))

      child.on('error', recordError)
      child.once('close', (code, signal) => {
        active.closed = true
        clearTimeout(timeout)
        resolveClosed()
        try { emit('stdout', stdout.end()) } catch (error) { recordError(error) }
        try { emit('stderr', stderr.end()) } catch (error) { recordError(error) }
        void (async () => {
          await inputCompletion
          // Termination includes every taskkill child started for this command.
          if (active.termination) await active.termination
          this.active.delete(id)
          resolve({
            exitCode: code ?? undefined,
            signal: signal ?? undefined,
            cancelled: active.cancelled,
            timedOut: active.timedOut,
            spawnError,
            closeReceipt: { version: 1, boundary: 'child-and-stdio-closed' },
            durationMs: Math.max(0, Date.now() - startedAt)
          })
        })()
      })
    })
    sendInput()
    return active.completion
  }

  async cancel(id: string): Promise<boolean> {
    const active = this.active.get(id)
    if (!active) return false
    active.cancelled = true
    this.requestTermination(active)
    await active.completion
    return true
  }

  private requestTermination(active: ActiveCommand): void {
    if (active.closed || active.termination) return
    // Assign before dispatch so overlapping timeout/cancel/output failure shares one operation.
    active.termination = Promise.resolve().then(() => this.terminate(active))
  }

  private async terminate(active: ActiveCommand): Promise<void> {
    const { child } = active
    if (active.closed) return
    const pid = child.pid
    const killers: Promise<void>[] = []
    const signal = (force: boolean): void => {
      if (active.closed || child.exitCode != null || child.signalCode != null) return
      try {
        if (process.platform === 'win32' && pid) {
          const killer = spawn('taskkill', ['/PID', String(pid), '/T', ...(force ? ['/F'] : [])], {
            shell: false, stdio: 'ignore'
          })
          killers.push(new Promise<void>((resolve) => {
            // An error alone does not settle the spawned child or its stdio.
            killer.on('error', () => {})
            killer.once('close', () => resolve())
          }))
        } else if (pid) {
          process.kill(-pid, force ? 'SIGKILL' : 'SIGTERM')
        } else {
          child.kill(force ? 'SIGKILL' : 'SIGTERM')
        }
      } catch {
        try { child.kill(force ? 'SIGKILL' : 'SIGTERM') } catch { /* process already exited */ }
      }
    }
    signal(false)
    let timer: ReturnType<typeof setTimeout> | undefined
    await Promise.race([
      active.childClosed,
      new Promise<void>((resolve) => { timer = setTimeout(resolve, TERMINATION_GRACE_MS) })
    ])
    if (timer) clearTimeout(timer)
    signal(true)
    await Promise.all(killers)
    await active.childClosed
  }
}
