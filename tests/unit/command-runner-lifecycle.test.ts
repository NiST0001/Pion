import { EventEmitter } from 'node:events'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ spawn: vi.fn() }))
vi.mock('node:child_process', () => ({ spawn: mocks.spawn }))

import { CommandRunner } from '../../src/main/command-runner'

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

  it('retains spawn errors until child close and preserves argv, env and output', async () => {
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
    await expect(run).resolves.toMatchObject({ spawnError: 'spawn failed', closeReceipt })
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
    child.emit('close', null, 'SIGKILL')
    await expect(run).resolves.toMatchObject({ cancelled: true, closeReceipt })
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
    child.emit('close', 0, null)
    await run
    await cancel
  })

  it('tracks both Windows taskkill children even after their error and the original close', async () => {
    Object.defineProperty(process, 'platform', { ...platform, value: 'win32' })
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
    expect(mocks.spawn).toHaveBeenNthCalledWith(2, 'taskkill', ['/PID', '4321', '/T'], { shell: false, stdio: 'ignore' })
    first.emit('error', new Error('taskkill error'))
    await vi.advanceTimersByTimeAsync(2000)
    expect(mocks.spawn).toHaveBeenNthCalledWith(3, 'taskkill', ['/PID', '4321', '/T', '/F'], { shell: false, stdio: 'ignore' })
    second.emit('error', new Error('taskkill error'))
    child.emit('close', null, 'SIGTERM')
    first.emit('close', 1, null)
    await tick()
    expect(done).toBe(false)
    expect(runner.isRunning('one')).toBe(true)
    second.emit('close', 1, null)
    await expect(run).resolves.toMatchObject({ cancelled: true, closeReceipt })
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
    child.emit('close', null, 'SIGTERM')
    await expect(run).resolves.toMatchObject({ spawnError: failure === 'stream' ? 'fd failed' : 'consumer failed', closeReceipt })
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
    child.emit('close', null, 'SIGKILL')
    await expect(run).resolves.toMatchObject({ timedOut: true, closeReceipt })
  })
})
