import { EventEmitter } from 'node:events'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ spawn: vi.fn() }))
vi.mock('node:child_process', () => ({ spawn: mocks.spawn }))

import { CommandRunner } from '../../../src/main/command-runner'

class FakeChild extends EventEmitter {
  stdout = new EventEmitter()
  stderr = new EventEmitter()
  pid: number | undefined = 4321
  exitCode: number | null = null
  signalCode: string | null = null
  kill = vi.fn(() => true)
}

const spec = { executable: 'tool', args: ['a b', '--flag'], cwd: '/project', timeoutMs: 10_000, env: { CUSTOM: 'yes' } }
const closeReceipt = { version: 1, boundary: 'child-and-stdio-closed' }
const platform = Object.getOwnPropertyDescriptor(process, 'platform')!
const tick = async () => { for (let i = 0; i < 8; i++) await Promise.resolve() }

beforeEach(() => {
  vi.useFakeTimers()
  mocks.spawn.mockReset()
  vi.spyOn(process, 'kill').mockImplementation(() => true)
})
afterEach(() => {
  Object.defineProperty(process, 'platform', platform)
  vi.restoreAllMocks()
  vi.unstubAllEnvs()
  vi.useRealTimers()
})

describe('CommandRunner lifecycle', () => {
  it('supports explicitly isolated environment and ignored output while retaining close ownership', async () => {
    const child = new FakeChild()
    mocks.spawn.mockReturnValue(child)
    const runner = new CommandRunner()
    const run = runner.run('isolated', { ...spec, inheritEnv: false, captureOutput: false, env: { PATH: '/usr/bin:/bin' } }, () => {})
    expect(mocks.spawn).toHaveBeenCalledWith('tool', spec.args, expect.objectContaining({
      shell: false, stdio: ['ignore', 'ignore', 'ignore'], env: { PATH: '/usr/bin:/bin' }
    }))
    child.emit('exit', 0, null)
    await tick()
    expect(runner.isRunning('isolated')).toBe(true)
    child.emit('close', 0, null)
    await expect(run).resolves.toMatchObject({ exitCode: 0, closeReceipt })
  })

  it('preserves argv, env and output while leaving unproven closure without a receipt', async () => {
    Object.defineProperty(process, 'platform', { ...platform, value: 'linux' })
    const child = new FakeChild()
    mocks.spawn.mockReturnValue(child)
    const runner = new CommandRunner()
    const chunks: unknown[] = []
    const run = runner.run('one', spec, (chunk) => chunks.push(chunk))
    let done = false
    void run.then(() => { done = true })
    expect(mocks.spawn).toHaveBeenCalledWith('tool', spec.args, expect.objectContaining({
      cwd: '/project', shell: false, detached: true, stdio: ['ignore', 'pipe', 'pipe'],
      env: expect.objectContaining({ CI: '1', NO_COLOR: '1', FORCE_COLOR: '0', CUSTOM: 'yes' })
    }))
    child.stdout.emit('data', Buffer.from('ok'))
    child.emit('error', new Error('spawn failed'))
    await tick()
    expect(done).toBe(false)
    expect(runner.isRunning('one')).toBe(true)
    await expect(runner.run('one', spec, () => {})).rejects.toThrow()
    child.emit('close', -2, null)
    const result = await run
    expect(result).toMatchObject({ spawnError: 'spawn failed', closeConfirmed: false })
    expect(result.closeReceipt).toBeUndefined()
    expect(chunks).toEqual([{ stream: 'stdout', text: 'ok' }])
    expect(runner.isRunning('one')).toBe(false)
  })

  it('shares cancellation and waits past grace and kill for the original close', async () => {
    Object.defineProperty(process, 'platform', { ...platform, value: 'linux' })
    const child = new FakeChild()
    mocks.spawn.mockReturnValue(child)
    const runner = new CommandRunner()
    const run = runner.run('one', spec, () => {})
    const a = runner.cancel('one')
    const b = runner.cancel('one')
    let done = false
    void a.then(() => { done = true })
    await tick()
    expect(process.kill).toHaveBeenCalledWith(-4321, 'SIGTERM')
    await vi.advanceTimersByTimeAsync(2000)
    expect(process.kill).toHaveBeenCalledWith(-4321, 'SIGKILL')
    expect(process.kill).toHaveBeenCalledTimes(2)
    expect(done).toBe(false)
    expect(runner.isRunning('one')).toBe(true)
    child.emit('exit', null, 'SIGKILL')
    child.emit('close', null, 'SIGKILL')
    await expect(run).resolves.toMatchObject({ cancelled: true, closeConfirmed: true, closeReceipt })
    await expect(a).resolves.toBe(true)
    await expect(b).resolves.toBe(true)
    await expect(runner.cancel('one')).resolves.toBe(false)
  })

  it('does not signal a PID again after exit while stdio close is pending', async () => {
    Object.defineProperty(process, 'platform', { ...platform, value: 'linux' })
    const child = new FakeChild()
    mocks.spawn.mockReturnValue(child)
    const runner = new CommandRunner()
    const run = runner.run('one', spec, () => {})
    const cancel = runner.cancel('one')
    await tick()
    child.exitCode = 0
    await vi.advanceTimersByTimeAsync(2000)
    expect(process.kill).toHaveBeenCalledTimes(1)
    expect(runner.isRunning('one')).toBe(true)
    child.emit('exit', 0, null)
    child.emit('close', 0, null)
    await expect(run).resolves.toMatchObject({ closeConfirmed: true, closeReceipt })
    await cancel
  })

  it('joins Windows helpers serially and preserves an unproven helper close', async () => {
    Object.defineProperty(process, 'platform', { ...platform, value: 'win32' })
    vi.stubEnv('SystemRoot', 'D:\\系统')
    const killer = 'D:\\系统\\System32\\taskkill.exe'
    const options = { shell: false, windowsHide: true, stdio: 'ignore' }
    const child = new FakeChild()
    const first = new FakeChild()
    const second = new FakeChild()
    mocks.spawn.mockReturnValueOnce(child).mockReturnValueOnce(first).mockReturnValueOnce(second)
    const runner = new CommandRunner()
    const run = runner.run('one', spec, () => {})
    const cancel = runner.cancel('one')
    let done = false
    void run.then(() => { done = true })
    await tick()
    expect(mocks.spawn).toHaveBeenNthCalledWith(1, 'tool', spec.args,
      expect.objectContaining({ shell: false, windowsHide: true, detached: false }))
    expect(mocks.spawn).toHaveBeenNthCalledWith(2, killer, ['/PID', '4321', '/T'], options)
    first.emit('error', new Error('taskkill error'))
    await vi.advanceTimersByTimeAsync(2000)
    expect(mocks.spawn).toHaveBeenCalledTimes(2)
    first.emit('close', 1, null)
    await tick()
    await vi.advanceTimersByTimeAsync(2000)
    expect(mocks.spawn).toHaveBeenNthCalledWith(3, killer, ['/PID', '4321', '/T', '/F'], options)
    child.emit('exit', null, 'SIGTERM')
    child.emit('close', null, 'SIGTERM')
    await tick()
    expect(done).toBe(false)
    expect(runner.isRunning('one')).toBe(true)
    second.emit('exit', 0, null)
    second.emit('close', 0, null)
    const result = await run
    expect(result).toMatchObject({ cancelled: true, closeConfirmed: false })
    expect(result.closeReceipt).toBeUndefined()
    await expect(cancel).resolves.toBe(true)
  })

  it.each(['stream', 'callback'])('contains %s errors and waits for actual close', async (failure) => {
    Object.defineProperty(process, 'platform', { ...platform, value: 'linux' })
    const child = new FakeChild()
    mocks.spawn.mockReturnValue(child)
    const runner = new CommandRunner()
    const run = runner.run('one', spec, () => { throw new Error('consumer failed') })
    if (failure === 'stream') child.stderr.emit('error', new Error('fd failed'))
    else child.stdout.emit('data', Buffer.from('x'))
    await tick()
    expect(process.kill).toHaveBeenCalledWith(-4321, 'SIGTERM')
    expect(runner.isRunning('one')).toBe(true)
    child.emit('exit', null, 'SIGTERM')
    child.emit('close', null, 'SIGTERM')
    await expect(run).resolves.toMatchObject({ spawnError: failure === 'stream' ? 'fd failed' : 'consumer failed', closeConfirmed: true, closeReceipt })
  })

  it.each(['write', 'end', 'close'] as const)('joins native stdin %s before publishing either close receipt', async (last) => {
    let finishWrite!: () => void
    let finishEnd!: () => void
    const stdin = Object.assign(new EventEmitter(), {
      write: vi.fn((_input: Buffer, callback: () => void) => { finishWrite = callback }),
      end: vi.fn((callback: () => void) => { finishEnd = callback })
    })
    const child = Object.assign(new FakeChild(), { stdin })
    mocks.spawn.mockReturnValue(child)
    const input = Buffer.from('deadbeef\n')
    const runner = new CommandRunner()
    const run = runner.run('stdin', { ...spec, input }, () => {})
    let done = false
    void run.then(() => { done = true })
    expect(mocks.spawn).toHaveBeenCalledWith('tool', spec.args, expect.objectContaining({ stdio: ['pipe', 'pipe', 'pipe'] }))
    expect(stdin.write).toHaveBeenCalledWith(input, expect.any(Function))
    child.emit('exit', 0, null)
    child.emit('close', 0, null)
    const receipts = { write: () => finishWrite(), end: () => finishEnd(), close: () => { stdin.emit('close') } }
    for (const receipt of ['write', 'end', 'close'] as const) if (receipt !== last) receipts[receipt]()
    await tick()
    expect(done).toBe(false)
    expect(runner.isRunning('stdin')).toBe(true)
    receipts[last]()
    await expect(run).resolves.toMatchObject({ exitCode: 0, closeConfirmed: true, closeReceipt })
    expect(runner.isRunning('stdin')).toBe(false)
  })

  it('uses no host deadline and honors a shorter caller deadline', async () => {
    Object.defineProperty(process, 'platform', { ...platform, value: 'linux' })
    const runner = new CommandRunner()
    for (const timeoutMs of [undefined, 25]) {
      const child = new FakeChild()
      mocks.spawn.mockReturnValue(child)
      const result = runner.run('deadline', { ...spec, timeoutMs }, () => {})
      await vi.advanceTimersByTimeAsync(timeoutMs ?? 3_600_000)
      expect(process.kill).toHaveBeenCalledTimes(timeoutMs ? 1 : 0)
      expect(runner.isRunning('deadline')).toBe(true)
      child.emit('exit', 0, null)
      child.emit('close', 0, null)
      await expect(result).resolves.toMatchObject({ timedOut: timeoutMs !== undefined, closeConfirmed: true })
    }
  })

  it('keeps the timeout pending after termination requests until close', async () => {
    Object.defineProperty(process, 'platform', { ...platform, value: 'linux' })
    const child = new FakeChild()
    mocks.spawn.mockReturnValue(child)
    const runner = new CommandRunner()
    const run = runner.run('one', spec, () => {})
    await vi.advanceTimersByTimeAsync(12_000)
    expect(runner.isRunning('one')).toBe(true)
    expect(process.kill).toHaveBeenCalledTimes(2)
    child.emit('exit', null, 'SIGKILL')
    child.emit('close', null, 'SIGKILL')
    await expect(run).resolves.toMatchObject({ timedOut: true, closeConfirmed: true, closeReceipt })
  })
})
