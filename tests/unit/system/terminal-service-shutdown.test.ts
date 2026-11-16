import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { BrowserWindow } from 'electron'

const mocks = vi.hoisted(() => ({ spawn: vi.fn(), realpath: vi.fn(), stat: vi.fn() }))
vi.mock('node-pty', () => ({ spawn: mocks.spawn }))
vi.mock('node:fs/promises', () => ({ realpath: mocks.realpath, stat: mocks.stat }))

import { TerminalService } from '../../../src/main/terminal-service'

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => { resolve = done })
  return { promise, resolve }
}

function setup() {
  const processes: Array<{
    exit?: (event: { exitCode: number }) => void
    kill: ReturnType<typeof vi.fn>
    write: ReturnType<typeof vi.fn>
    resize: ReturnType<typeof vi.fn>
    exitDispose: ReturnType<typeof vi.fn>
  }> = []
  mocks.spawn.mockImplementation(() => {
    const process = {
      exit: undefined as ((event: { exitCode: number }) => void) | undefined,
      kill: vi.fn(), write: vi.fn(), resize: vi.fn(), exitDispose: vi.fn()
    }
    process.exitDispose.mockImplementation(() => { process.exit = undefined })
    processes.push(process)
    return {
      ...process,
      onData: () => ({ dispose: vi.fn() }),
      onExit: (callback: (event: { exitCode: number }) => void) => {
        process.exit = callback
        return { dispose: process.exitDispose }
      }
    }
  })
  const service = new TerminalService()
  const contents = { id: 1, isDestroyed: vi.fn(() => false), send: vi.fn() }
  let closed: () => void = () => {}
  service.bind({ webContents: contents, once: (_event: string, callback: () => void) => { closed = callback } } as unknown as BrowserWindow)
  return { service, processes, contents, closeWindow: () => closed() }
}

beforeEach(() => {
  vi.resetAllMocks()
  mocks.realpath.mockImplementation(async (path: string) => path)
  mocks.stat.mockResolvedValue({ isDirectory: () => true })
})

describe('TerminalService shutdown', () => {
  it('closes admission synchronously and waits for each PTY exit after kill', async () => {
    const { service, processes, contents } = setup()
    expect(contents.isDestroyed).not.toHaveBeenCalled()
    const first = await service.open(1, '/first', 80, 24)
    const second = await service.open(1, '/second', 80, 24)
    const shutdown = service.shutdown()
    expect(service.shutdown()).toBe(shutdown)
    expect(processes.map((process) => process.kill.mock.calls.length)).toEqual([1, 1])
    expect(processes.every((process) => process.exitDispose.mock.calls.length === 0)).toBe(true)
    await expect(service.open(1, '/third', 80, 24)).rejects.toThrow('关闭')
    expect(() => service.write(1, first.id, 'x')).toThrow('关闭')
    expect(() => service.resize(1, second.id, 80, 24)).toThrow('关闭')
    let done = false
    void shutdown.then(() => { done = true })
    processes[0].exit?.({ exitCode: 0 })
    await Promise.resolve()
    expect(done).toBe(false)
    processes[1].exit?.({ exitCode: 1 })
    await shutdown
    expect(done).toBe(true)
    expect(processes.every((process) => process.exitDispose.mock.calls.length === 1)).toBe(true)
  })

  it('waits for an accepted opening to settle and prevents a late spawn', async () => {
    const { service } = setup()
    const path = deferred<string>()
    mocks.realpath.mockReturnValueOnce(path.promise)
    const opening = service.open(1, '/project', 80, 24)
    const openingResult = expect(opening).rejects.toThrow()
    const shutdown = service.shutdown()
    let done = false
    void shutdown.then(() => { done = true })
    await Promise.resolve()
    expect(done).toBe(false)
    path.resolve('/project')
    await openingResult
    await shutdown
    expect(mocks.spawn).not.toHaveBeenCalled()
  })

  it('reserves opening before a reentrant shutdown during path resolution', async () => {
    const { service } = setup()
    const path = deferred<string>()
    let shutdown!: Promise<void>
    mocks.realpath.mockImplementationOnce(() => {
      shutdown = service.shutdown()
      return path.promise
    })
    const opening = service.open(1, '/project', 80, 24)
    const openingResult = expect(opening).rejects.toThrow('关闭')
    let done = false
    void shutdown.then(() => { done = true })
    await Promise.resolve()
    expect(done).toBe(false)
    path.resolve('/project')
    await openingResult
    await shutdown
    expect(mocks.spawn).not.toHaveBeenCalled()
  })

  it('retains an exit listener across close, window disposal and kill failure', async () => {
    const { service, processes, closeWindow } = setup()
    const first = await service.open(1, '/project', 80, 24)
    await service.open(1, '/other', 80, 24)
    processes[0].kill.mockImplementation(() => { throw new Error('unknown') })
    service.close(1, first.id)
    closeWindow()
    expect(() => service.assertWorktreeDeletionIdle('/project')).toThrow()
    const shutdown = service.shutdown()
    let done = false
    void shutdown.then(() => { done = true })
    // A failed kill provides no onExit receipt; the other PTY can finish first.
    processes[1].exit?.({ exitCode: 0 })
    await Promise.resolve()
    expect(done).toBe(false)
    expect(processes[0].exitDispose).not.toHaveBeenCalled()
    processes[0].exit?.({ exitCode: 0 })
    await shutdown
    expect(processes[0].exitDispose).toHaveBeenCalledOnce()
    expect(() => service.assertWorktreeDeletionIdle('/project')).not.toThrow()
  })

  it('counts closing PTYs against the live quota until their actual exit', async () => {
    const { service, processes } = setup()
    const terminals = []
    // open() reuses a PTY per owner/real cwd; admit eight distinct projects.
    for (let index = 0; index < 8; index += 1) {
      const cwd = `/project-${index}`
      const terminal = await service.open(1, cwd, 80, 24)
      expect(terminal.cwd).toBe(cwd)
      expect(mocks.spawn).toHaveBeenNthCalledWith(index + 1, expect.any(String), [], expect.objectContaining({ cwd }))
      terminals.push(terminal)
    }
    expect(new Set(terminals.map(({ id }) => id)).size).toBe(8)
    service.close(1, terminals[0].id)
    await expect(service.open(1, '/replacement', 80, 24)).rejects.toThrow('最多运行 8 个')
    expect(processes).toHaveLength(8)
    expect(() => service.assertWorktreeDeletionIdle('/project-0')).toThrow()
    processes[0].exit?.({ exitCode: 0 })
    expect(() => service.assertWorktreeDeletionIdle('/project-0')).not.toThrow()
    await expect(service.open(1, '/replacement', 80, 24)).resolves.toMatchObject({ cwd: '/replacement' })
    const shutdown = service.shutdown()
    processes.slice(1).forEach(process => process.exit?.({ exitCode: 0 }))
    await shutdown
  })

  it('does not wait again for an exit observed before dispose', async () => {
    const { service, processes } = setup()
    const terminal = await service.open(1, '/project', 80, 24)
    processes[0].exit?.({ exitCode: 0 })
    service.close(1, terminal.id)
    await service.shutdown()
    expect(processes[0].exitDispose).toHaveBeenCalledOnce()
    expect(() => service.assertWorktreeDeletionIdle('/project')).not.toThrow()
  })
})
