import { randomUUID } from 'node:crypto'
import { isAbsolute, resolve, sep } from 'node:path'
import { realpath, stat } from 'node:fs/promises'
import type { IPty } from 'node-pty'
import { IPC_EVENTS } from '../shared/ipc'
import type { TerminalSnapshot, TerminalUpdate } from '../shared/terminal'

export interface TerminalOwnerPort {
  isDestroyed(): boolean
  send(channel: string, value: unknown): void
}

export interface TerminalOpenGuard {
  assertCwd(cwd: string): void | Promise<void>
  assertCurrent(): void
}

export interface TerminalReadResult {
  sequence: number
  data: string
  reset: boolean
  lostOutput: boolean
  exitCode?: number
}
interface Opening { directory?: string; done: Promise<void> }
const MAX_EXITED_SNAPSHOTS = 8
interface RecordEntry {
  owner: number
  snapshot: TerminalSnapshot
  pty: IPty
  pending: string
  /** Flush n is stored at n-1, including the final exit-only flush. */
  segments: string[]
  timer?: ReturnType<typeof setTimeout>
  dataSubscription?: { dispose(): void }
  exitSubscription?: { dispose(): void }
  closed: Promise<void>
  confirmClosed(): void
}

// Inherit the development environment (PATH, locale, toolchains), not the
// launching terminal's shell hooks, key bindings, history or colour scheme.
const shellSettings = new Set([
  'ELECTRON_RUN_AS_NODE', 'BASH_ENV', 'ENV', 'BASHOPTS', 'SHELLOPTS', 'BASH_COMPAT', 'POSIXLY_CORRECT',
  'PROMPT_COMMAND', 'PS0', 'PS3', 'PS4', 'CDPATH', 'GLOBIGNORE', 'FIGNORE',
  'HISTIGNORE', 'HISTTIMEFORMAT', 'HISTFILESIZE',
  'COLUMNS', 'LINES', 'TERMCAP', 'TERM_PROGRAM_VERSION', 'TMUX', 'TMUX_PANE', 'STY',
  'NO_COLOR', 'FORCE_COLOR', 'CLICOLOR', 'CLICOLOR_FORCE', 'GREP_COLORS', 'GREP_COLOR'
])

const windowsOverrides = new Set(['TERM', 'COLORTERM', 'TERM_PROGRAM', 'PROMPT'])
const zshPromptAliases = new Set(['PROMPT', 'PROMPT2', 'RPROMPT', 'RPROMPT2', 'RPS1', 'RPS2'])

function oneironShell() {
  const windows = process.platform === 'win32'
  const mac = process.platform === 'darwin'
  const env = {
    ...Object.fromEntries(Object.entries(process.env).filter(([name, value]) => {
      // node-pty serializes each key verbatim, including differently cased Windows duplicates.
      const key = windows ? name.toUpperCase() : name
      return value !== undefined && !shellSettings.has(key) && !key.startsWith('BASH_FUNC_')
        && !(windows && windowsOverrides.has(key)) && !(mac && zshPromptAliases.has(key))
    })),
    TERM: 'xterm-256color', COLORTERM: 'truecolor', TERM_PROGRAM: 'Oneiron'
  }
  if (windows) {
    const shell = process.env.ComSpec || process.env.COMSPEC || 'cmd.exe'
    return { shell, args: ['/d'], useConpty: true, env: { ...env, PROMPT: 'Oneiron $P $G ' } }
  }
  const shell = mac ? '/bin/zsh' : '/bin/bash'
  Object.assign(env, { SHELL: shell, HISTFILE: '/dev/null', HISTSIZE: '1000' })
  if (mac) {
    return { shell, args: ['-f', '-i'], env: { ...env, SAVEHIST: '0',
      PS1: '%B%F{11}Oneiron%f%b %3~ %F{11}❯%f ', PS2: '%F{11}…%f ' } }
  }
  // SGR 93 uses the terminal's signal orange. Readline excludes the colour
  // escapes from prompt width and Bash expands the path after each cd.
  Object.assign(env, {
    INPUTRC: '/dev/null', HISTCONTROL: 'ignoredups',
    PROMPT_DIRTRIM: '3',
    PS1: String.raw`\[\e[1;93m\]Oneiron\[\e[0m\] \w \[\e[93m\]❯\[\e[0m\] `,
    PS2: String.raw`\[\e[93m\]…\[\e[0m\] `,
    LS_COLORS: 'di=01;94:ln=36:ex=32:or=31:pi=33:so=35'
  })
  return { shell, args: ['--noprofile', '--norc', '-i'], env }
}

/** Terminals belong to a window and an initial real project directory, never to
 * the agent's currently selected session. Hiding the UI does not stop a shell. */
export class TerminalService {
  private readonly owners = new Map<number, TerminalOwnerPort>()
  private readonly entries = new Map<string, RecordEntry>()
  private readonly closing = new Map<string, RecordEntry>()
  private readonly opening = new Map<string, Promise<TerminalSnapshot>>()
  private readonly ownerOpenings = new Map<number, Set<Opening>>()
  private readonly ownerDisposals = new Map<number, Promise<void>>()
  private shutdownPromise?: Promise<void>
  private closed = false

  private mutationGuard?: () => void

  constructor(private readonly loadPty: () => Promise<typeof import('node-pty')> = () => import('node-pty')) {}

  setMutationGuard(guard: () => void): void { this.mutationGuard = guard }

  assertWorktreeDeletionIdle(cwd: string): void {
    const target = resolve(cwd)
    const related = (directory: string): boolean => {
      const bound = resolve(directory)
      return bound === target || bound.startsWith(`${target}${sep}`) || target.startsWith(`${bound}${sep}`)
    }
    for (const openings of this.ownerOpenings.values()) {
      for (const { directory } of openings) {
        // Until realpath resolves, the requested path may alias the target.
        if (!directory || related(directory)) throw new Error('终端正在打开，请稍后删除工作树')
      }
    }
    if ([...this.entries.values(), ...this.closing.values()].some((entry) => entry.snapshot.exitCode === undefined && related(entry.snapshot.cwd))) {
      throw new Error('相关终端尚未确认退出，请等待终端实际退出后删除工作树')
    }
  }

  /** Composition binds the owner and owns retirement. */
  bindOwner(owner: number, port: TerminalOwnerPort): void {
    if (this.closed) throw new Error('终端服务已关闭')
    if (!Number.isSafeInteger(owner) || owner < 0 || this.owners.has(owner) || this.ownerDisposals.has(owner)) throw new Error('终端 owner 已绑定或正在关闭')
    this.owners.set(owner, port)
  }

  ownedId(owner: number, id: string): string { return this.get(owner, id).snapshot.id }

  /** Pure owner-local replay; flushing pending output never starts a PTY. */
  snapshots(owner: number): TerminalSnapshot[] {
    this.assertOwner(owner)
    const entries = [...this.entries.values()].filter(entry => entry.owner === owner)
    for (const entry of entries) this.flush(entry)
    return entries.map(entry => ({ ...entry.snapshot }))
  }

  snapshot(owner: number, id: string): TerminalSnapshot {
    const entry = this.get(owner, id)
    this.flush(entry)
    if (entry.snapshot.exitCode !== undefined) this.cacheExited(entry)
    return { ...entry.snapshot }
  }

  /** Owner-local pull over real flush updates. Reading never loads/spawns a PTY. */
  readSince(owner: number, id: string, after: number): TerminalReadResult {
    const entry = this.get(owner, id)
    this.flush(entry)
    const { sequence, output, exitCode } = entry.snapshot
    if (!Number.isSafeInteger(after) || after < 0 || after > sequence) throw new Error('terminal.invalid-sequence')
    if (entry.snapshot.exitCode !== undefined) this.cacheExited(entry)
    if (after === 0) return { sequence, data: output, reset: true, lostOutput: false, exitCode }
    if (after === sequence) return { sequence, data: '', reset: false, lostOutput: false, exitCode }
    const data = after + 1 === sequence ? entry.segments[after]! : entry.segments.slice(after).join('')
    return { sequence, data, reset: false, lostOutput: false, exitCode }
  }

  /** Kill requests retain the original exit listener until onExit. */
  async closeAndWait(owner: number, id: string): Promise<void> {
    const entry = this.get(owner, id)
    this.disposeEntry(entry)
    await entry.closed
  }

  async open(owner: number, cwd: string, cols: number, rows: number, guard?: TerminalOpenGuard): Promise<TerminalSnapshot> {
    this.assertOwner(owner)
    this.mutationGuard?.()
    let finish!: () => void
    const opening: Opening = { done: new Promise<void>(resolve => { finish = resolve }) }
    const openings = this.ownerOpenings.get(owner) ?? new Set<Opening>()
    openings.add(opening)
    this.ownerOpenings.set(owner, openings)
    try {
      if (typeof cwd !== 'string' || !isAbsolute(cwd) || cwd.includes('\0')) throw new Error('终端需要有效的绝对项目路径')
      opening.directory = await realpath(cwd)
      return await this.openReserved(owner, opening.directory, cols, rows, guard)
    } finally {
      openings.delete(opening)
      if (!openings.size) this.ownerOpenings.delete(owner)
      finish()
    }
  }

  private async openReserved(owner: number, directory: string, cols: number, rows: number, guard?: TerminalOpenGuard): Promise<TerminalSnapshot> {
    if (!(await stat(directory)).isDirectory()) throw new Error('终端工作目录不存在')
    if (guard) await guard.assertCwd(directory)
    guard?.assertCurrent()
    this.assertOwner(owner)
    this.mutationGuard?.()
    const key = `${owner}\0${directory}`
    const inFlight = this.opening.get(key)
    if (inFlight) return inFlight
    const create = this.openDirectory(owner, directory, cols, rows, guard)
    this.opening.set(key, create)
    try { return await create } finally { this.opening.delete(key) }
  }

  private async openDirectory(owner: number, cwd: string, cols: number, rows: number, guard?: TerminalOpenGuard): Promise<TerminalSnapshot> {
    const existing = [...this.entries.values()].find((entry) => entry.owner === owner && entry.snapshot.cwd === cwd)
    if (existing) {
      this.flush(existing)
      if (existing.snapshot.exitCode !== undefined) this.cacheExited(existing)
      return { ...existing.snapshot }
    }
    const { spawn } = await this.loadPty()
    guard?.assertCurrent()
    this.assertOwner(owner)
    const { shell, args, ...options } = oneironShell()
    this.mutationGuard?.()
    const pty = spawn(shell, args, { cwd, cols: this.size(cols, 80), rows: this.size(rows, 24),
      name: options.env.TERM, ...options })
    let confirmClosed!: () => void
    const closed = new Promise<void>((done) => { confirmClosed = done })
    const entry: RecordEntry = {
      owner, pty, snapshot: { id: randomUUID(), cwd, shell, output: '', sequence: 0 },
      pending: '', segments: [], closed, confirmClosed
    }
    this.entries.set(entry.snapshot.id, entry)
    entry.dataSubscription = pty.onData((data) => {
      if (this.entries.get(entry.snapshot.id) !== entry || entry.snapshot.exitCode !== undefined) return
      entry.pending += data
      if (!entry.timer) entry.timer = setTimeout(() => this.flush(entry), 32)
    })
    entry.exitSubscription = pty.onExit(({ exitCode }) => {
      entry.snapshot.exitCode = exitCode
      entry.dataSubscription?.dispose()
      entry.dataSubscription = undefined
      entry.exitSubscription?.dispose()
      entry.exitSubscription = undefined
      entry.confirmClosed()
      if (this.closing.delete(entry.snapshot.id)) return
      this.flush(entry, true)
      this.cacheExited(entry)
    })
    return { ...entry.snapshot }
  }

  private flush(entry: RecordEntry, force = false): void {
    if (entry.timer) clearTimeout(entry.timer)
    entry.timer = undefined
    if (!entry.pending && !force) return
    const data = entry.pending
    entry.pending = ''
    entry.snapshot.output += data
    entry.segments.push(data)
    const update: TerminalUpdate = { id: entry.snapshot.id, sequence: ++entry.snapshot.sequence, data,
      exitCode: entry.snapshot.exitCode }
    const owner = this.owners.get(entry.owner)
    // A disappearing UI sink must leave the PTY lifecycle and exit accounting intact.
    try { if (owner && !owner.isDestroyed()) owner.send(IPC_EVENTS.TerminalData, update) } catch { /* private replay remains available */ }
  }

  write(owner: number, id: string, data: string): void {
    const entry = this.get(owner, id)
    if (typeof data !== 'string') throw new Error('终端输入无效')
    if (entry.snapshot.exitCode !== undefined) throw new Error('终端已经退出')
    entry.pty.write(data)
  }
  resize(owner: number, id: string, cols: number, rows: number): void {
    const entry = this.get(owner, id)
    if (entry.snapshot.exitCode === undefined) entry.pty.resize(this.size(cols, 80), this.size(rows, 24))
  }
  close(owner: number, id: string): void {
    this.disposeEntry(this.get(owner, id))
  }
  private disposeEntry(entry: RecordEntry): void {
    this.entries.delete(entry.snapshot.id)
    if (entry.timer) clearTimeout(entry.timer)
    entry.timer = undefined
    entry.pending = ''
    entry.dataSubscription?.dispose()
    entry.dataSubscription = undefined
    if (entry.snapshot.exitCode !== undefined) return
    // Keep the exit listener and owner until this PTY actually exits.
    this.closing.set(entry.snapshot.id, entry)
    try { entry.pty.kill() } catch { /* retain the unconfirmed closing entry */ }
  }
  private cacheExited(entry: RecordEntry): void {
    // Completion and replay both refresh this window's bounded snapshot LRU.
    this.entries.delete(entry.snapshot.id)
    this.entries.set(entry.snapshot.id, entry)
    const exited = [...this.entries.values()].filter((item) => item.owner === entry.owner && item.snapshot.exitCode !== undefined)
    for (const expired of exited.slice(0, -MAX_EXITED_SNAPSHOTS)) this.entries.delete(expired.snapshot.id)
  }
  /** Retire one window and join its admitted opens and real PTY exits. Reusable on macOS. */
  disposeOwner(owner: number): Promise<void> {
    const pending = this.ownerDisposals.get(owner)
    if (pending) return pending
    this.owners.delete(owner)
    for (const entry of this.entries.values()) if (entry.owner === owner) this.disposeEntry(entry)
    const disposal = (async () => {
      // An open may still be resolving its real cwd or importing node-pty. Owner
      // retirement blocks its spawn, while its original operation stays joined.
      await Promise.all(Array.from(this.ownerOpenings.get(owner) ?? [], opening => opening.done))
      await Promise.all([...this.closing.values()].filter((entry) => entry.owner === owner).map((entry) => entry.closed))
    })().finally(() => {
      if (this.ownerDisposals.get(owner) === disposal) this.ownerDisposals.delete(owner)
    })
    this.ownerDisposals.set(owner, disposal)
    return disposal
  }

  /** Application quit only: permanently close admission and join all owners, including prior closes. */
  shutdown(): Promise<void> {
    if (this.shutdownPromise) return this.shutdownPromise
    this.closed = true
    const owners = new Set([...this.owners.keys(), ...this.ownerOpenings.keys(), ...this.ownerDisposals.keys(),
      ...[...this.closing.values()].map((entry) => entry.owner)])
    return this.shutdownPromise = Promise.all([...owners].map((owner) => this.disposeOwner(owner))).then(() => undefined)
  }

  dispose(): void { for (const owner of this.owners.keys()) void this.disposeOwner(owner) }
  private assertOwner(owner: number): void {
    if (this.closed) throw new Error('终端服务已关闭')
    const contents = this.owners.get(owner)
    if (!contents || contents.isDestroyed()) throw new Error('终端窗口已关闭')
  }
  private get(owner: number, id: string): RecordEntry {
    this.assertOwner(owner)
    const entry = this.entries.get(id)
    if (!entry || entry.owner !== owner) throw new Error('终端不存在或不属于此窗口')
    return entry
  }
  private size(value: number, fallback: number): number {
    return Number.isFinite(value) ? Math.max(2, Math.floor(value)) : fallback
  }
}
