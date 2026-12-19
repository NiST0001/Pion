import { afterEach, expect, it, vi } from 'vitest'
import { resolve } from 'node:path'
import { realpath } from 'node:fs/promises'
import { TerminalService } from '../../../src/main/terminal-service'
import { IPC_EVENTS } from '../../../src/shared/ipc'

const mock = vi.hoisted(() => ({ spawn: vi.fn() }))
vi.mock('node-pty', () => ({ spawn: mock.spawn }))
vi.mock('node:fs/promises', () => ({
  realpath: vi.fn(async (path: string) => path),
  stat: vi.fn(async () => ({ isDirectory: () => true }))
}))
afterEach(() => { vi.useRealTimers(); vi.clearAllMocks(); vi.unstubAllGlobals() })

function desktop(platform: NodeJS.Platform, env: NodeJS.ProcessEnv) {
  vi.stubGlobal('process', Object.create(process, { platform: { value: platform }, env: { value: env } }))
}

function setup() {
  const processes: Array<{ data?: (data: string) => void; exit?: (event: { exitCode: number }) => void; write: ReturnType<typeof vi.fn>; resize: ReturnType<typeof vi.fn>; kill: ReturnType<typeof vi.fn>; disposeData: ReturnType<typeof vi.fn>; disposeExit: ReturnType<typeof vi.fn> }> = []
  mock.spawn.mockImplementation(() => {
    const process = { write: vi.fn(), resize: vi.fn(), kill: vi.fn(),
      disposeData: vi.fn(() => { process.data = undefined }),
      disposeExit: vi.fn(() => { process.exit = undefined }) } as typeof processes[number]
    processes.push(process)
    return { ...process,
      onData: (callback: (data: string) => void) => { process.data = callback; return { dispose: process.disposeData } },
      onExit: (callback: (event: { exitCode: number }) => void) => { process.exit = callback; return { dispose: process.disposeExit } }
    }
  })
  const service = new TerminalService()
  const send = vi.fn()
  let destroyed = false
  const bindOwner = (owner: number): void => service.bindOwner(owner, { send: vi.fn(), isDestroyed: () => false })
  service.bindOwner(1, { send, isDestroyed: () => destroyed })
  bindOwner(2)
  return { service, send, processes, bindOwner, closeWindow: () => {
    destroyed = true
    void service.disposeOwner(1)
  } }
}

it('retains a closing PTY and its exit listener until actual exit releases its cwd', async () => {
  const { service, processes, send } = setup()
  const cwd = resolve('/project/worktree')
  const terminal = await service.open(1, cwd, 80, 24)
  expect(() => service.assertWorktreeDeletionIdle(cwd)).toThrow(/终端/)
  expect(() => service.assertWorktreeDeletionIdle(resolve('/project'))).toThrow(/终端/)
  expect(() => service.assertWorktreeDeletionIdle(resolve('/project/worktree/nested'))).toThrow(/终端/)
  expect(() => service.assertWorktreeDeletionIdle(resolve('/project/worktree-other'))).not.toThrow()
  const lateData = processes[0].data!
  service.close(1, terminal.id)
  expect(processes[0].kill).toHaveBeenCalledOnce()
  expect(processes[0].disposeData).toHaveBeenCalledOnce()
  expect(processes[0].disposeExit).not.toHaveBeenCalled()
  expect(() => service.write(1, terminal.id, 'pwd\r')).toThrow(/不存在/)
  expect(() => service.assertWorktreeDeletionIdle(cwd)).toThrow(/未确认|尚未确认/)
  lateData('late output')
  processes[0].exit?.({ exitCode: 0 })
  expect(processes[0].disposeExit).toHaveBeenCalledOnce()
  expect(() => service.assertWorktreeDeletionIdle(cwd)).not.toThrow()
  expect(send).not.toHaveBeenCalled()
})

it('releases only the actual closing PTY, including shared cwd and owner destruction', async () => {
  const { service, processes, closeWindow } = setup()
  const cwd = resolve('/project/worktree')
  const otherCwd = resolve('/other')
  await service.open(1, cwd, 80, 24)
  const sameCwd = await service.open(2, cwd, 80, 24)
  const other = await service.open(2, otherCwd, 80, 24)
  closeWindow()
  service.close(2, sameCwd.id)
  processes[2].kill.mockImplementation(() => { throw new Error('exit unknown') })
  service.close(2, other.id)
  processes[0].exit?.({ exitCode: 0 })
  expect(() => service.assertWorktreeDeletionIdle(cwd)).toThrow(/尚未确认/)
  processes[1].exit?.({ exitCode: 0 })
  expect(() => service.assertWorktreeDeletionIdle(cwd)).not.toThrow()
  expect(() => service.assertWorktreeDeletionIdle(otherCwd)).toThrow(/尚未确认/)
})

it('joins owner opens and earlier closing PTYs while leaving future windows usable', async () => {
  const { service, processes, bindOwner } = setup()
  const first = await service.open(1, resolve('/project-first'), 80, 24)
  await service.open(1, resolve('/project-second'), 80, 24)
  service.close(1, first.id)
  let finishPath!: (cwd: string) => void
  vi.mocked(realpath).mockImplementationOnce(() => new Promise<string>((done) => { finishPath = done }))
  const opening = service.open(1, resolve('/opening'), 80, 24)
  const openRejected = expect(opening).rejects.toThrow(/窗口已关闭/)
  const disposal = service.disposeOwner(1)
  expect(service.disposeOwner(1)).toBe(disposal)
  let finished = false
  void disposal.then(() => { finished = true })
  expect(processes[0].kill).toHaveBeenCalledOnce()
  expect(processes[1].kill).toHaveBeenCalledOnce()
  await expect(service.open(1, resolve('/new'), 80, 24)).rejects.toThrow(/窗口已关闭/)
  await service.open(2, resolve('/other-window'), 80, 24)
  processes[0].exit?.({ exitCode: 0 })
  processes[1].exit?.({ exitCode: 0 })
  await Promise.resolve()
  expect(finished).toBe(false)
  expect(() => service.assertWorktreeDeletionIdle(resolve('/project-first'))).toThrow(/打开/)
  finishPath(resolve('/opening'))
  await openRejected
  await disposal
  expect(finished).toBe(true)
  expect(() => service.assertWorktreeDeletionIdle(resolve('/project-first'))).not.toThrow()
  expect(mock.spawn).toHaveBeenCalledTimes(3)
  bindOwner(3)
  await expect(service.open(3, resolve('/reopened-window'), 80, 24)).resolves.toMatchObject({ cwd: resolve('/reopened-window') })
})

it('shuts down permanently and joins prior owner disposal and manually closing PTYs', async () => {
  const { service, processes, bindOwner, closeWindow } = setup()
  const firstCwd = resolve('/first-owner')
  const secondCwd = resolve('/second-owner')
  await service.open(1, firstCwd, 80, 24)
  const second = await service.open(2, secondCwd, 80, 24)
  processes[0].kill.mockImplementation(() => { throw new Error('kill result unknown') })
  closeWindow()
  service.close(2, second.id)
  const shutdown = service.shutdown()
  expect(service.shutdown()).toBe(shutdown)
  let finished = false
  void shutdown.then(() => { finished = true })
  await expect(service.open(2, resolve('/late'), 80, 24)).rejects.toThrow(/服务已关闭/)
  expect(() => bindOwner(3)).toThrow(/服务已关闭/)
  expect(() => service.assertWorktreeDeletionIdle(firstCwd)).toThrow(/尚未确认/)
  processes[1].exit?.({ exitCode: 0 })
  await Promise.resolve()
  expect(finished).toBe(false)
  expect(() => service.assertWorktreeDeletionIdle(secondCwd)).not.toThrow()
  expect(() => service.assertWorktreeDeletionIdle(firstCwd)).toThrow(/尚未确认/)
  processes[0].exit?.({ exitCode: 0 })
  await shutdown
  expect(finished).toBe(true)
  expect(processes[0].kill).toHaveBeenCalledOnce()
  expect(processes[1].kill).toHaveBeenCalledOnce()
  expect(() => service.assertWorktreeDeletionIdle(firstCwd)).not.toThrow()
})

it('allows explicit terminals beyond eight while retaining closing PTYs', async () => {
  const { service, processes } = setup()
  for (let index = 0; index < 8; index += 1) {
    await service.open(1, resolve(`/exited-${index}`), 80, 24)
    processes[index].exit?.({ exitCode: 0 })
  }
  const live = []
  for (let index = 0; index < 8; index += 1) live.push(await service.open(1, resolve(`/live-${index}`), 80, 24))
  await expect(service.open(1, resolve('/next'), 80, 24)).resolves.toMatchObject({ cwd: resolve('/next') })
  service.close(1, live[0].id)
  await expect(service.open(1, resolve('/another'), 80, 24)).resolves.toMatchObject({ cwd: resolve('/another') })
  processes[8].exit?.({ exitCode: 0 })
  await expect(service.open(1, resolve('/next'), 80, 24)).resolves.toMatchObject({ cwd: resolve('/next') })
})

it('bounds exited snapshots independently and refreshes their replay LRU', async () => {
  const { service, processes } = setup()
  const snapshots = []
  for (let index = 0; index < 8; index += 1) {
    snapshots.push(await service.open(1, resolve(`/exited-${index}`), 80, 24))
    processes[index].exit?.({ exitCode: 0 })
  }
  expect((await service.open(1, snapshots[0].cwd, 80, 24)).id).toBe(snapshots[0].id)
  await service.open(1, resolve('/exited-next'), 80, 24)
  processes[8].exit?.({ exitCode: 0 })
  expect((await service.open(1, snapshots[0].cwd, 80, 24)).id).toBe(snapshots[0].id)
  expect((await service.open(1, snapshots[1].cwd, 80, 24)).id).not.toBe(snapshots[1].id)
  expect(mock.spawn).toHaveBeenCalledTimes(10)
})

it('allows terminals with an observed exit before disposal', async () => {
  const { service, processes } = setup()
  const cwd = resolve('/project')
  const terminal = await service.open(1, cwd, 80, 24)
  processes[0].exit?.({ exitCode: 0 })
  expect(() => service.assertWorktreeDeletionIdle(cwd)).not.toThrow()
  service.close(1, terminal.id)
  expect(() => service.assertWorktreeDeletionIdle(cwd)).not.toThrow()
})

it('reserves opens before realpath and rechecks the mutation guard before spawning', async () => {
  const { service } = setup()
  let finish!: (cwd: string) => void
  vi.mocked(realpath).mockImplementationOnce(() => new Promise<string>((done) => { finish = done }))
  let blocked = false
  service.setMutationGuard(() => { if (blocked) throw new Error('deletion active') })
  const opening = service.open(1, resolve('/project'), 80, 24)
  expect(() => service.assertWorktreeDeletionIdle(resolve('/unrelated'))).toThrow(/打开/)
  blocked = true
  finish(resolve('/project'))
  await expect(opening).rejects.toThrow('deletion active')
  expect(mock.spawn).not.toHaveBeenCalled()
  expect(() => service.assertWorktreeDeletionIdle(resolve('/project'))).not.toThrow()
  await expect(service.open(1, resolve('/project'), 80, 24)).rejects.toThrow('deletion active')
})

it('scopes an opening to its resolved worktree while project admission is pending', async () => {
  const { service } = setup()
  const directory = resolve('/project/worktree')
  vi.mocked(realpath).mockResolvedValueOnce(directory)
  let arrive!: () => void, release!: () => void
  const ready = new Promise<void>(done => { arrive = done })
  const pending = new Promise<void>(done => { release = done })
  const opening = service.open(1, resolve('/alias'), 80, 24, {
    assertCwd: () => { arrive(); return pending }, assertCurrent() {}
  })
  await ready
  expect(() => service.assertWorktreeDeletionIdle(directory)).toThrow(/打开/)
  expect(() => service.assertWorktreeDeletionIdle(resolve('/project'))).toThrow(/打开/)
  expect(() => service.assertWorktreeDeletionIdle(resolve('/project/worktree-other'))).not.toThrow()
  release()
  await expect(opening).resolves.toMatchObject({ cwd: directory })
})

it.each(['ComSpec', 'COMSPEC', undefined])('requests Windows ConPTY with %s or the default cmd and no AutoRun', async key => {
  const shell = key ? String.raw`C:\System Tools\cmd.exe` : 'cmd.exe'
  desktop('win32', { ...(key && { [key]: shell }), Path: 'C:\\Tools', Prompt: 'old', Term: 'old' })
  const { service, processes } = setup()
  const cwd = resolve('/project')
  const terminal = await service.open(1, cwd, 100, 32)
  expect(terminal.shell).toBe(shell)
  const options = mock.spawn.mock.calls[0][2]
  expect(mock.spawn).toHaveBeenCalledWith(shell, ['/d'], expect.objectContaining({ cwd, cols: 100, rows: 32, useConpty: true }))
  expect(options.env).toMatchObject({ Path: 'C:\\Tools', PROMPT: 'Oneiron $P $G ', TERM: 'xterm-256color' })
  expect(options.env).not.toHaveProperty('Prompt')
  expect(options.env).not.toHaveProperty('Term')
  service.close(1, terminal.id)
  expect(processes[0].kill).toHaveBeenCalledWith()
  processes[0].exit?.({ exitCode: 0 })
})

it('starts interactive macOS zsh without user rc files, inherited prompts or disk history', async () => {
  desktop('darwin', { SHELL: '/bin/bash', PATH: '/opt/homebrew/bin', LANG: 'zh_CN.UTF-8', PROMPT: 'old', RPROMPT: 'old',
    PS1: 'old', HISTFILE: '/home/old', SAVEHIST: '500' })
  const { service } = setup()
  const terminal = await service.open(1, resolve('/project'), 80, 24)
  const [shell, args, options] = mock.spawn.mock.calls[0]
  expect(terminal.shell).toBe('/bin/zsh')
  expect(shell).toBe(terminal.shell)
  expect(args).toEqual(['-f', '-i'])
  expect(options).not.toHaveProperty('useConpty')
  expect(options.env).toMatchObject({ SHELL: shell, PATH: '/opt/homebrew/bin', LANG: 'zh_CN.UTF-8', HISTFILE: '/dev/null',
    HISTSIZE: '1000', SAVEHIST: '0', PS1: expect.stringContaining('Oneiron') })
  expect(options.env.PS1).toContain('%3~')
  expect(options.env).not.toHaveProperty('PROMPT')
  expect(options.env).not.toHaveProperty('RPROMPT')
  expect(process.env.SHELL).toBe('/bin/bash')
})

it('uses the Linux Oneiron prompt and session history independently of caller shell settings', async () => {
  const settings = ['SHELL', 'PS1', 'PROMPT_COMMAND', 'BASH_ENV', 'ENV', 'BASH_FUNC_ls%%', 'INPUTRC',
    'SHELLOPTS', 'HISTFILE', 'LS_COLORS', 'COLUMNS', 'LINES']
  desktop('linux', { PATH: '/usr/bin', ...Object.fromEntries(settings.map(key => [key, 'external'])) })
  const { service } = setup()
  const terminal = await service.open(1, resolve('/project'), 80, 24)
  const [shell, args, { env }] = mock.spawn.mock.calls[0]
  expect(terminal.shell).toBe('/bin/bash')
  expect(shell).toBe(terminal.shell)
  expect(args).toEqual(['--noprofile', '--norc', '-i'])
  expect(env).toMatchObject({
    SHELL: shell, TERM_PROGRAM: 'Oneiron', TERM: 'xterm-256color', COLORTERM: 'truecolor',
    PATH: process.env.PATH, INPUTRC: '/dev/null', HISTFILE: '/dev/null', PS1: expect.stringContaining('Oneiron')
  })
  expect(env.PS1).toContain('\\w')
  expect(env.LS_COLORS).toContain('di=01;94')
  for (const key of ['PROMPT_COMMAND', 'BASH_ENV', 'ENV', 'SHELLOPTS', 'BASH_FUNC_ls%%', 'COLUMNS', 'LINES']) {
    expect(env).not.toHaveProperty(key)
  }
  expect(process.env.SHELL).toBe('external')
})

it('binds a shell to its opening project and reuses it without changing cwd', async () => {
  const { service, processes, closeWindow } = setup()
  const first = await service.open(1, resolve('/project-a'), 80, 24)
  const same = await service.open(1, resolve('/project-a'), 100, 30)
  const other = await service.open(1, resolve('/project-b'), 80, 24)
  expect(first.id).toBe(same.id)
  expect(other.id).not.toBe(first.id)
  expect(mock.spawn.mock.calls[0][2].cwd).toBe(resolve('/project-a'))
  expect(mock.spawn.mock.calls[1][2].cwd).toBe(resolve('/project-b'))
  service.write(1, first.id, 'pwd\r')
  expect(processes[0].write).toHaveBeenCalledWith('pwd\r')
  expect(() => service.write(2, first.id, 'bad')).toThrow(/不属于/)
  closeWindow()
  expect(processes.every((process) => process.kill.mock.calls.length === 1)).toBe(true)
})

it('deduplicates concurrent opens and retains the complete incremental output', async () => {
  vi.useFakeTimers()
  const { service, processes, send } = setup()
  const [first, second] = await Promise.all([
    service.open(1, resolve('/project-a'), 80, 24), service.open(1, resolve('/project-a'), 80, 24)
  ])
  expect(first.id).toBe(second.id)
  expect(mock.spawn).toHaveBeenCalledTimes(1)
  processes[0].data?.('x'.repeat(300_000))
  vi.advanceTimersByTime(32)
  const snapshot = await service.open(1, resolve('/project-a'), 80, 24)
  expect(snapshot.output).toBe('x'.repeat(300_000))
  expect(snapshot.sequence).toBe(1)
  expect(send).toHaveBeenCalledWith(IPC_EVENTS.TerminalData, expect.objectContaining({ id: first.id, sequence: 1, data: 'x'.repeat(300_000) }))
  processes[0].exit?.({ exitCode: 0 })
  expect(() => service.write(1, first.id, 'pwd\r')).toThrow(/退出/)
  service.dispose()
})

it('retains pulls across more than 128 journal segments without reset or lost output', async () => {
  vi.useFakeTimers()
  const { service, processes } = setup()
  const terminal = await service.open(1, resolve('/project-stream'), 80, 24)
  const segments = Array.from({ length: 150 }, (_, index) => `${index}:界\n`)
  for (const segment of segments) { processes[0].data?.(segment); vi.advanceTimersByTime(32) }
  expect(service.readSince(1, terminal.id, 1)).toEqual({ sequence: 150, data: segments.slice(1).join(''),
    reset: false, lostOutput: false, exitCode: undefined })
  expect(service.readSince(1, terminal.id, 0)).toMatchObject({ data: segments.join(''), reset: true, lostOutput: false })
  const input = 'y'.repeat(300_000)
  service.write(1, terminal.id, input)
  expect(processes[0].write).toHaveBeenCalledWith(input)
  let done = false
  const close = service.closeAndWait(1, terminal.id).then(() => { done = true })
  await Promise.resolve(); expect(done).toBe(false)
  processes[0].exit?.({ exitCode: 0 }); await close
})
