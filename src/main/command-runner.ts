import { spawn } from 'node:child_process'
import type { ChildProcess } from 'node:child_process'
import { win32 } from 'node:path'
import { StringDecoder } from 'node:string_decoder'
import { getSystemErrorName } from 'node:util'

export interface CommandSpec {
  executable: string
  args: string[]
  cwd: string
  timeoutMs?: number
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
  /** Actual exit/stdio close (or proven failed spawn), with termination helpers joined. */
  closeConfirmed?: boolean
  /** A recognized Node validation/spawn failure proves execution never began. */
  spawnNotExecuted?: true
  /** Native host compatibility receipt, issued only for confirmed local closure. */
  closeReceipt?: { version: 1; boundary: 'child-and-stdio-closed' }
}

interface ActiveCommand {
  child: ChildProcess
  cancelled: boolean
  timedOut: boolean
  closed: Promise<void>
  closeObserved: boolean
  termination?: Promise<void>
  terminationUnknown?: boolean
}

type SpawnFailure = NodeJS.ErrnoException & { spawnargs?: unknown }

function knownSpawnErrno(error: SpawnFailure): boolean {
  if (!['ENOENT', 'EACCES', 'EINVAL'].includes(error.code ?? '') || typeof error.errno !== 'number' || error.errno >= 0) return false
  try { return getSystemErrorName(error.errno) === error.code } catch { return false }
}

function synchronousSpawnNotExecuted(error: unknown): boolean {
  if (!(error instanceof Error)) return false
  const failure = error as SpawnFailure
  return (error instanceof TypeError || error instanceof RangeError)
    && ['ERR_INVALID_ARG_TYPE', 'ERR_INVALID_ARG_VALUE', 'ERR_OUT_OF_RANGE'].includes(failure.code ?? '')
    || failure.syscall === 'spawn' && knownSpawnErrno(failure)
}

function spawnNotExecuted(
  child: ChildProcess, failure: SpawnFailure | undefined, executable: string, args: string[],
  code: number | null, signal: string | null, spawned: boolean, output: boolean
): boolean {
  return Boolean(failure && knownSpawnErrno(failure) && !spawned && !output && child.pid === undefined
    && signal === null && code === failure.errno && failure.path === executable && failure.syscall === `spawn ${executable}`
    && Array.isArray(failure.spawnargs) && failure.spawnargs.length === args.length
    && failure.spawnargs.every((arg, index) => arg === args[index])
    && child.spawnfile === executable && child.spawnargs.length === args.length + 1
    && child.spawnargs[0] === executable && child.spawnargs.slice(1).every((arg, index) => arg === args[index]))
}

/** Captured Windows environments are plain objects and lose case-insensitive lookups. */
export function windowsSystemDirectory(env: NodeJS.ProcessEnv = process.env): string {
  const keys = Object.keys(env)
  const root = keys.find(key => key.toUpperCase() === 'SYSTEMROOT' && env[key])
    ?? keys.find(key => key.toUpperCase() === 'WINDIR' && env[key])
  return win32.join(root ? env[root]! : 'C:\\Windows', 'System32')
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
    onChunk: (chunk: CommandChunk) => void,
    /** Opt in for byte-preserving stdout; stderr and close handling stay shared. */
    onStdoutBytes?: (chunk: Buffer) => void
  ): Promise<CommandResult> {
    if (this.active.has(id)) throw new Error(`命令 ${id} 已在运行`)
    if (spec.input !== undefined && typeof spec.input !== 'string' && !Buffer.isBuffer(spec.input)) throw new Error('Invalid command stdin')
    const startedAt = Date.now()
    let child: ChildProcess
    try {
      child = spawn(spec.executable, spec.args, {
        cwd: spec.cwd,
        shell: false,
        windowsHide: true,
        detached: process.platform !== 'win32',
        stdio: [spec.input === undefined ? 'ignore' : 'pipe', spec.captureOutput === false ? 'ignore' : 'pipe', spec.captureOutput === false ? 'ignore' : 'pipe'],
        env: {
          ...(spec.inheritEnv === false ? {} : { ...process.env, CI: '1', NO_COLOR: '1', FORCE_COLOR: '0' }),
          ...spec.env
        }
      })
    } catch (error) {
      return {
        spawnError: error instanceof Error ? error.message : String(error),
        spawnNotExecuted: synchronousSpawnNotExecuted(error) ? true : undefined,
        durationMs: Math.max(0, Date.now() - startedAt),
        cancelled: false,
        timedOut: false
      }
    }
    let confirmClose!: () => void
    const active: ActiveCommand = { child, cancelled: false, timedOut: false, closeObserved: false,
      closed: new Promise<void>((done) => { confirmClose = done }) }
    this.active.set(id, active)

    let output = false
    let spawnError: string | undefined
    const stdout = new StringDecoder('utf8')
    const stderr = new StringDecoder('utf8')
    const recordError = (error: unknown): void => {
      spawnError ??= error instanceof Error ? error.message : String(error)
    }
    const outputError = (error: unknown): void => {
      recordError(error)
      void this.terminate(active)
    }
    const emit = (stream: CommandChunk['stream'], text: string): void => {
      if (!text) return
      try { onChunk({ stream, text }) } catch (error) { outputError(error) }
    }
    child.stdout?.on('error', outputError)
    child.stderr?.on('error', outputError)
    child.stdout?.on('data', (data: Buffer) => {
      output ||= data.length > 0
      try {
        if (onStdoutBytes) onStdoutBytes(data)
        else emit('stdout', stdout.write(data))
      } catch (error) { outputError(error) }
    })
    child.stderr?.on('data', (data: Buffer) => {
      output ||= data.length > 0
      try { emit('stderr', stderr.write(data)) } catch (error) { outputError(error) }
    })

    // Native Git hash-only stdin retains its callback and actual pipe-close join.
    let inputCompletion: Promise<void> = Promise.resolve()
    const sendInput = (): void => {
      if (spec.input === undefined) return
      const stdin = child.stdin
      if (!stdin) { outputError(new Error('Command stdin pipe missing')); return }
      const closed = new Promise<void>(resolve => { stdin.once('close', resolve) })
      stdin.on('error', outputError)
      let resolveWrite!: () => void
      let resolveEnd!: () => void
      const written = new Promise<void>(resolve => { resolveWrite = resolve })
      const ended = new Promise<void>(resolve => { resolveEnd = resolve })
      inputCompletion = Promise.all([closed, written, ended]).then(() => {})
      try {
        stdin.write(spec.input, error => { if (error) outputError(error); resolveWrite() })
      } catch (error) { outputError(error); resolveWrite() }
      try {
        stdin.end((error?: Error | null) => { if (error) outputError(error); resolveEnd() })
      } catch (error) { outputError(error); resolveEnd() }
    }

    const completion = new Promise<CommandResult>((resolve) => {
      let settled = false
      let failure: SpawnFailure | undefined
      let errorCount = 0
      let spawned = false
      let exit: { code: number | null; signal: string | null } | undefined
      let timeout: ReturnType<typeof setTimeout> | undefined
      const finish = (result: Omit<CommandResult, 'durationMs'>): void => {
        if (settled) return
        settled = true
        if (timeout) clearTimeout(timeout)
        emit('stdout', stdout.end())
        emit('stderr', stderr.end())
        this.active.delete(id)
        resolve({ ...result, spawnError, durationMs: Math.max(0, Date.now() - startedAt) })
      }

      if (spec.timeoutMs !== undefined) timeout = setTimeout(() => {
        active.timedOut = true
        void this.terminate(active)
      }, spec.timeoutMs)

      // Error alone may describe a failed kill while the child still runs.
      child.once('spawn', () => { spawned = true })
      child.once('exit', (code, signal) => { exit = { code, signal } })
      child.on('error', (error: SpawnFailure) => {
        recordError(error)
        failure ??= error
        errorCount += 1
      })
      child.once('close', (code, signal) => {
        active.closeObserved = true
        confirmClose()
        if (timeout) clearTimeout(timeout)
        const notExecuted = !exit && errorCount === 1
          && spawnNotExecuted(child, failure, spec.executable, spec.args, code, signal, spawned, output)
        // Join stdin and taskkill before either host receives its close receipt.
        void Promise.resolve().then(async () => {
          await inputCompletion
          await active.termination
          const closeConfirmed = !active.terminationUnknown && (notExecuted || Boolean(exit && exit.code === code && exit.signal === signal))
          finish({
            closeConfirmed,
            closeReceipt: closeConfirmed ? { version: 1, boundary: 'child-and-stdio-closed' } : undefined,
            spawnNotExecuted: notExecuted && !active.terminationUnknown ? true : undefined,
            exitCode: code ?? undefined,
            signal: signal ?? undefined,
            cancelled: active.cancelled,
            timedOut: active.timedOut
          })
        })
      })
    })
    sendInput()
    return completion
  }

  async cancel(id: string): Promise<boolean> {
    const active = this.active.get(id)
    if (!active) return false
    active.cancelled = true
    await this.terminate(active)
    return true
  }

  private taskkill(pid: number, force = false): Promise<void> {
    const executable = win32.join(windowsSystemDirectory(), 'taskkill.exe')
    const args = ['/PID', String(pid), '/T', ...(force ? ['/F'] : [])]
    let killer: ChildProcess
    try { killer = spawn(executable, args, { shell: false, windowsHide: true, stdio: 'ignore' }) }
    catch (error) {
      return Promise.reject(Object.assign(new Error(String(error)), { closeUnknown: !synchronousSpawnNotExecuted(error) }))
    }
    return new Promise<void>((resolve, reject) => {
      let failure: SpawnFailure | undefined
      let spawned = false
      let exited = false
      killer.once('spawn', () => { spawned = true })
      killer.once('exit', () => { exited = true })
      killer.on('error', (error: SpawnFailure) => { failure ??= error })
      killer.once('close', (code, signal) => {
        if (!exited && !spawnNotExecuted(killer, failure, executable, args, code, signal, spawned, false)) {
          reject(Object.assign(new Error('taskkill 实际收尾尚未确认'), { closeUnknown: true }))
        } else if (failure || code !== 0) reject(failure ?? new Error(`taskkill exited with ${code}`))
        else resolve()
      })
    })
  }

  private terminate(active: ActiveCommand): Promise<void> {
    return active.termination ??= this.terminateReserved(active)
  }

  private async terminateReserved(active: ActiveCommand): Promise<void> {
    const { child } = active
    if (active.closeObserved) return
    const pid = child.pid
    const recordFailure = (error: unknown): void => {
      if ((error as { closeUnknown?: boolean } | null)?.closeUnknown) active.terminationUnknown = true
    }
    try {
      if (process.platform === 'win32' && pid) {
        await this.taskkill(pid)
      } else if (pid) {
        process.kill(-pid, 'SIGTERM')
      } else {
        child.kill('SIGTERM')
      }
    } catch (error) {
      recordFailure(error)
      try { child.kill('SIGTERM') } catch { /* The real close still owns completion. */ }
    }

    let grace: ReturnType<typeof setTimeout> | undefined
    await Promise.race([active.closed, new Promise<void>((done) => { grace = setTimeout(done, TERMINATION_GRACE_MS) })])
    if (grace) clearTimeout(grace)
    if (active.closeObserved) return
    if (child.exitCode != null || child.signalCode != null) { await active.closed; return }
    try {
      if (process.platform === 'win32' && pid) {
        await this.taskkill(pid, true)
      } else if (pid) {
        process.kill(-pid, 'SIGKILL')
      } else {
        child.kill('SIGKILL')
      }
    } catch (error) {
      recordFailure(error)
      try { child.kill('SIGKILL') } catch { /* The real close still owns completion. */ }
    }
    await active.closed
  }
}
