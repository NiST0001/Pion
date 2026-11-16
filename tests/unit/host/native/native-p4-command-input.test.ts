import { EventEmitter } from 'node:events'
import { beforeEach, describe, expect, it, vi } from 'vitest'

const mocks = vi.hoisted(() => ({ spawn: vi.fn() }))
vi.mock('node:child_process', () => ({ spawn: mocks.spawn }))
import { CommandRunner } from '../../../../src/main/command-runner'

function childFixture() {
  const child = Object.assign(new EventEmitter(), {
    pid: undefined, exitCode: null as number | null, signalCode: null,
    kill: vi.fn(() => true),
    stdout: new EventEmitter(), stderr: new EventEmitter(),
    stdin: Object.assign(new EventEmitter(), { write: vi.fn(), end: vi.fn() })
  })
  let written!: (error?: Error | null) => void
  let ended!: (error?: Error | null) => void
  child.stdin.write.mockImplementation((_input, callback) => { written = callback; return true })
  child.stdin.end.mockImplementation(callback => { ended = callback; return child.stdin })
  mocks.spawn.mockReturnValue(child)
  return {
    child, written: (error?: Error) => written(error), ended: (error?: Error) => ended(error),
    exited: (code: number) => { child.exitCode = code; child.emit('exit', code, null) },
    closed: (code: number) => {
      child.stdout.emit('close')
      child.stderr.emit('close')
      child.emit('close', code, null)
    }
  }
}
const spec = { executable: 'git', args: ['log', '--stdin'], cwd: '/fixture', timeoutMs: 30_000, input: 'a'.repeat(40) + '\n' }

describe('P4 bounded command stdin receipts (mock child only)', () => {
  beforeEach(() => { mocks.spawn.mockReset() })
  it('waits for stdin close and both callbacks after the child close receipt', async () => {
    const f = childFixture(), runner = new CommandRunner()
    let settled = false
    const call = runner.run('input', spec, () => {})
    void call.then(() => { settled = true })
    expect(mocks.spawn.mock.calls[0][2].stdio).toEqual(['pipe', 'pipe', 'pipe'])
    f.child.emit('spawn')
    f.exited(0)
    f.closed(0)
    await Promise.resolve()
    expect(settled).toBe(false)
    f.child.stdin.emit('close')
    f.written()
    await Promise.resolve()
    expect(settled).toBe(false)
    f.ended()
    const result = await call
    expect(result.spawnError).toBeUndefined()
    expect(result.closeReceipt).toEqual({ version: 1, boundary: 'child-and-stdio-closed' })
  })
  it('records failed input and waits for the original streams and callbacks', async () => {
    const f = childFixture(), runner = new CommandRunner()
    let settled = false
    const call = runner.run('failed-input', spec, () => {})
    void call.then(() => { settled = true })
    f.written(new Error('EPIPE'))
    f.ended(new Error('EPIPE'))
    f.child.stdin.emit('close')
    await Promise.resolve()
    expect(settled).toBe(false)
    f.exited(1)
    f.closed(1)
    const result = await call
    expect(result.spawnError).toContain('EPIPE')
    expect(result.exitCode).toBe(1)
    expect(result.closeReceipt).toEqual({ version: 1, boundary: 'child-and-stdio-closed' })
  })
  it('withholds a positive receipt when close lacks an actual exit event', async () => {
    const f = childFixture(), runner = new CommandRunner()
    const call = runner.run('close-only', spec, () => {})
    f.written()
    f.ended()
    f.child.stdin.emit('close')
    f.closed(0)
    const result = await call
    expect(result.closeConfirmed).toBe(false)
    expect(result.closeReceipt).toBeUndefined()
  })
  it('rejects excessive input before spawn', async () => {
    const runner = new CommandRunner()
    await expect(runner.run('oversized', { ...spec, input: 'a'.repeat(4 * 1024 * 1024 + 1) }, () => {})).rejects.toThrow('stdin')
    expect(mocks.spawn).not.toHaveBeenCalled()
  })
})
