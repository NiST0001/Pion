import { spawn } from 'node:child_process'
import { EventEmitter } from 'node:events'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { runGitBuffer, withReadonlyGitRunner } from '../../../src/main/git/process'
import { stopWithProcessExit } from '../../../src/main/process-exit'

vi.mock('node:child_process', () => ({ spawn: vi.fn() }))

function mockChild() {
  const child = Object.assign(new EventEmitter(), {
    stdout: new EventEmitter(),
    stderr: new EventEmitter(),
    stdin: Object.assign(new EventEmitter(), { end: vi.fn() }),
    kill: vi.fn(() => true)
  })
  vi.mocked(spawn).mockReturnValue(child as unknown as ReturnType<typeof spawn>)
  return child
}

function observe(promise: Promise<unknown>) {
  const settled = vi.fn()
  void promise.then(settled, settled)
  return settled
}

beforeEach(() => {
  vi.useFakeTimers()
  vi.mocked(spawn).mockReset()
})
afterEach(() => vi.useRealTimers())

describe('RPC process exit and stdio barrier', () => {
  function rpcClient() {
    const child = Object.assign(new EventEmitter(), {
      exitCode: null as number | null,
      signalCode: null as string | null,
      stdio: [{ closed: false }, { closed: false }, { closed: false }]
    })
    const client = { process: child as typeof child | null, stop: vi.fn(async (): Promise<void> => { client.process = null }) }
    const stop = (started = true) => stopWithProcessExit(client as unknown as Parameters<typeof stopWithProcessExit>[0], started)
    return { child, client, stop }
  }

  it('captures the SDK process before stop clears it and waits for exit plus pipe close', async () => {
    const { child, client, stop } = rpcClient()
    const promise = stop()
    const settled = observe(promise)
    await vi.advanceTimersByTimeAsync(0)
    expect(client.process).toBeNull()
    expect(settled).not.toHaveBeenCalled()
    child.exitCode = 0
    child.emit('exit', 0, null)
    await Promise.resolve()
    expect(settled).not.toHaveBeenCalled()
    child.stdio.forEach((stream) => { stream.closed = true })
    child.emit('close', 0, null)
    await expect(promise).resolves.toBeUndefined()
    expect(client.stop).toHaveBeenCalledTimes(1)
    expect(child.eventNames()).toEqual([])
  })

  it('rejects missing pipe handles, including sparse stdio arrays, before stopping', async () => {
    const { child, client, stop } = rpcClient()
    delete child.stdio[1]
    await expect(stop()).rejects.toThrow(/^incompatible SDK RpcClient process\/stdio adapter$/)
    expect(client.stop).not.toHaveBeenCalled()
  })

  it('keeps a missing started handle unknown when the same client later claims never-started', async () => {
    const { client, stop } = rpcClient()
    client.process = null
    await expect(stop()).rejects.toThrow(/handle missing after start/)
    expect(client.stop).not.toHaveBeenCalled()
    await expect(stop(false)).rejects.toThrow(/handle missing after start/)
    expect(client.stop).not.toHaveBeenCalled()
  })

  it('stops a separately confirmed never-started client with a null process handle', async () => {
    const { client, stop } = rpcClient()
    client.process = null
    await expect(stop(false)).resolves.toBeUndefined()
    expect(client.stop).toHaveBeenCalledTimes(1)
  })

  it('keeps a deadline failure rejected after a late exit and pipe close', async () => {
    const { child, stop } = rpcClient()
    const promise = stop()
    const rejected = expect(promise).rejects.toThrow(/Timed out waiting/)
    await vi.advanceTimersByTimeAsync(5_000)
    await rejected
    child.exitCode = 0
    child.emit('exit', 0, null)
    child.stdio.forEach((stream) => { stream.closed = true })
    child.emit('close', 0, null)
    await expect(promise).rejects.toThrow(/Timed out waiting/)
    expect(child.eventNames()).toEqual([])
  })
})

describe('Git process actual close', () => {
  it('passes scoped runner options and environment unchanged without spawning', async () => {
    const options = { env: { GIT_OPTIONAL_LOCKS: '0' }, input: Buffer.from('hash\n') }
    const runner = vi.fn(async () => Buffer.from('registry\0'))
    const output = await withReadonlyGitRunner(runner, async () => {
      await Promise.resolve()
      return runGitBuffer('/repo', ['worktree', 'list', '--porcelain', '-z'], options)
    })
    expect(output).toEqual(Buffer.from('registry\0'))
    expect(runner).toHaveBeenCalledExactlyOnceWith('/repo', ['worktree', 'list', '--porcelain', '-z'], options)
    expect(spawn).not.toHaveBeenCalled()

    const child = mockChild()
    const ordinary = runGitBuffer('/ordinary', ['status'], { env: { PION_GIT_TEST: 'scoped' } })
    expect(spawn).toHaveBeenCalledExactlyOnceWith('git', ['status'], {
      cwd: '/ordinary', shell: false, stdio: ['pipe', 'pipe', 'pipe'],
      env: { ...process.env, PION_GIT_TEST: 'scoped' }
    })
    child.emit('close', 0)
    await ordinary
  })

  it('collects successful stdout and ends stdin while waiting for close', async () => {
    const child = mockChild()
    const promise = runGitBuffer('/repo', ['apply', '-'], { input: 'patch' })
    const settled = observe(promise)
    child.stdout.emit('data', Buffer.from('ok'))
    child.stderr.emit('data', Buffer.from('note'))
    child.emit('exit', 0)
    await Promise.resolve()
    expect(settled).not.toHaveBeenCalled()
    expect(child.stdin.end).toHaveBeenCalledExactlyOnceWith('patch')
    child.emit('close', 0)
    await expect(promise).resolves.toEqual(Buffer.from('ok'))
    expect(child.kill).not.toHaveBeenCalled()
  })

  it('keeps a timeout pending after a failed kill until a delayed close', async () => {
    const child = mockChild()
    child.kill.mockReturnValue(false)
    const promise = runGitBuffer('/repo', ['status'], { timeoutMs: 10 })
    const settled = observe(promise)
    await vi.advanceTimersByTimeAsync(10)
    expect(child.kill).toHaveBeenCalledExactlyOnceWith('SIGKILL')
    expect(settled).not.toHaveBeenCalled()
    child.stdout.emit('data', Buffer.from('late output'))
    child.emit('exit', 0)
    await vi.advanceTimersByTimeAsync(1_000)
    expect(settled).not.toHaveBeenCalled()
    expect(child.kill).toHaveBeenCalledTimes(1)
    child.emit('close', 0)
    await expect(promise).rejects.toThrow('Git 命令超时')
  })

  it('waits for close when an explicit deadline signal throws', async () => {
    const child = mockChild()
    child.kill.mockImplementation(() => { throw new Error('signal failed') })
    const promise = runGitBuffer('/repo', ['status'], { timeoutMs: 10 })
    const settled = observe(promise)
    await vi.advanceTimersByTimeAsync(10)
    expect(child.kill).toHaveBeenCalledExactlyOnceWith('SIGKILL')
    expect(settled).not.toHaveBeenCalled()
    child.emit('exit', null, 'SIGKILL')
    await Promise.resolve()
    expect(settled).not.toHaveBeenCalled()
    child.emit('close', null, 'SIGKILL')
    await expect(promise).rejects.toThrow('Git 命令超时')
  })

  it.each(['child', 'stdin', 'stdout', 'stderr'] as const)('retains the first %s error until actual close', async (source) => {
    const child = mockChild()
    const promise = runGitBuffer('/repo', ['show', ':2:file.txt'])
    const settled = observe(promise)
    const failure = new Error(`${source} failed`)
    const emitter = source === 'child' ? child : child[source]
    emitter.emit('error', failure)
    child.emit('error', new Error('later failure'))
    child.stderr.emit('data', Buffer.from('late detail'))
    await vi.advanceTimersByTimeAsync(1_000)
    expect(settled).not.toHaveBeenCalled()
    expect(child.kill).not.toHaveBeenCalled()
    child.emit('close', 1)
    await expect(promise).rejects.toBe(failure)
  })

  it('collects 33 MiB of legal stdout without an output cap', async () => {
    const child = mockChild()
    const promise = runGitBuffer('/repo', ['worktree', 'list', '--porcelain', '-z'])
    const output = Buffer.alloc(33 * 1024 * 1024, 'x')
    child.stdout.emit('data', output)
    child.emit('close', 0)
    const result = await promise
    expect(result.byteLength).toBe(output.byteLength)
    expect(result.equals(output)).toBe(true)
    expect(child.kill).not.toHaveBeenCalled()
  })

  it('has no default deadline and keeps independent later requests available', async () => {
    const child = mockChild()
    const promise = runGitBuffer('/repo', ['status'])
    const settled = observe(promise)
    await vi.advanceTimersByTimeAsync(90_000)
    expect(settled).not.toHaveBeenCalled()
    expect(child.kill).not.toHaveBeenCalled()
    expect(vi.getTimerCount()).toBe(0)

    const nextChild = mockChild()
    const next = runGitBuffer('/other', ['status'])
    nextChild.emit('close', 0)
    await expect(next).resolves.toEqual(Buffer.alloc(0))
    child.emit('close', 0)
    await expect(promise).resolves.toEqual(Buffer.alloc(0))
  })

  it('holds synchronous stdin errors until close without requesting a kill', async () => {
    const child = mockChild()
    const failure = new Error('stdin write failed')
    child.stdin.end.mockImplementation(() => { throw failure })
    const promise = runGitBuffer('/repo', ['apply', '-'], { input: Buffer.from('patch') })
    const settled = observe(promise)
    await vi.advanceTimersByTimeAsync(1_000)
    expect(settled).not.toHaveBeenCalled()
    expect(child.kill).not.toHaveBeenCalled()
    child.emit('close', 1)
    await expect(promise).rejects.toBe(failure)
  })

  it('reports complete stderr for a nonzero close and preserves allowed exit codes', async () => {
    const child = mockChild()
    const promise = runGitBuffer('/repo', ['status'])
    observe(promise)
    child.stderr.emit('data', Buffer.from('denied'))
    child.emit('close', 1)
    await expect(promise).rejects.toThrow('denied')

    const allowedChild = mockChild()
    const allowed = runGitBuffer('/repo', ['diff'], { allowExitCodes: [1] })
    allowedChild.stdout.emit('data', Buffer.from('diff'))
    allowedChild.emit('close', 1)
    await expect(allowed).resolves.toEqual(Buffer.from('diff'))
  })
})
