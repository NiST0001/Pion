import { spawn, type ChildProcess } from 'node:child_process'
import { posix, win32 } from 'node:path'
import { StringDecoder } from 'node:string_decoder'
import { windowsSystemDirectory, type CommandChunk, type CommandResult, type CommandSpec } from '../../../main/command-runner'

/** Resolve the desktop commands lexically; only an actual request starts a helper. */
export function desktopHelperPaths(platform: NodeJS.Platform = process.platform, env: NodeJS.ProcessEnv = process.env) {
  if (platform === 'win32') {
    const cwd = windowsSystemDirectory(env)
    return { cwd, opener: win32.join(cwd, 'rundll32.exe'),
      notifier: win32.join(cwd, 'WindowsPowerShell', 'v1.0', 'powershell.exe') }
  }
  if (platform === 'darwin') return { cwd: '/', opener: '/usr/bin/open', notifier: '/usr/bin/osascript' }
  if (platform === 'linux') return { cwd: '/', opener: 'xdg-open', notifier: 'notify-send' }
}

export function isSystemHelperPath(platform: NodeJS.Platform, executable: string): boolean {
  return (platform === 'win32' ? win32 : posix).isAbsolute(executable) && !executable.includes('\0')
}

/** Desktop helpers have no host deadline. Their original child owns completion. */
export class NativeSystemHelperRunner {
  private readonly active = new Map<string, { child: ChildProcess; closed: Promise<void>; cancelled: boolean }>()

  run(id: string, spec: CommandSpec, onChunk: (chunk: CommandChunk) => void): Promise<CommandResult> {
    const started = Date.now()
    return new Promise((resolve, reject) => {
      let child: ChildProcess
      try {
        child = spawn(spec.executable, spec.args, { cwd: spec.cwd, shell: false,
          env: spec.inheritEnv === false ? spec.env : { ...process.env, ...spec.env },
          stdio: ['ignore', spec.captureOutput === false ? 'ignore' : 'pipe', spec.captureOutput === false ? 'ignore' : 'pipe'], windowsHide: true })
      } catch (error) { reject(error); return }
      let done!: () => void
      const entry = { child, closed: new Promise<void>(resolve => { done = resolve }), cancelled: false }
      this.active.set(id, entry)
      let spawnError: string | undefined
      let outputError: unknown
      const deliver = (stream: 'stdout' | 'stderr', text: string) => {
        if (!text || outputError) return
        try { onChunk({ stream, text }) } catch (error) { outputError = error; child.kill('SIGTERM') }
      }
      for (const stream of ['stdout', 'stderr'] as const) {
        const decoder = new StringDecoder('utf8')
        child[stream]?.on('data', (chunk: Buffer) => deliver(stream, decoder.write(chunk)))
        child[stream]?.on('end', () => deliver(stream, decoder.end()))
        child[stream]?.on('error', error => { outputError = error; child.kill('SIGTERM') })
      }
      child.on('error', error => { spawnError = error.message })
      child.on('close', (code, signal) => {
        this.active.delete(id)
        done()
        if (outputError) { reject(outputError); return }
        resolve({ exitCode: code ?? undefined, signal: signal ?? undefined,
          durationMs: Date.now() - started, cancelled: entry.cancelled, timedOut: false,
          ...(spawnError ? { spawnError } : {}), closeConfirmed: true,
          closeReceipt: { version: 1, boundary: 'child-and-stdio-closed' } })
      })
    })
  }

  async cancel(id: string): Promise<boolean> {
    const entry = this.active.get(id)
    if (!entry) return false
    entry.cancelled = true
    entry.child.kill('SIGTERM')
    await entry.closed
    return true
  }
}
