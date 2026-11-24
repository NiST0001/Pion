import { EventEmitter } from 'node:events'
import type { ChildProcess } from 'node:child_process'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { NativeNotificationService, type NativeNotificationSpawn } from '../../../../src/host/native/system/notifications'
import type { ToolPermissionRequest } from '../../../../src/shared/types'

class FakePipe extends EventEmitter {
  callback?: (error?: Error | null) => void
  resume = vi.fn()
  end = vi.fn((callback: (error?: Error | null) => void) => { this.callback = callback })
}
class FakeChild extends EventEmitter {
  stdin = new FakePipe()
  stdout = new FakePipe()
  stderr = new FakePipe()
  kill = vi.fn()
  pid: number | undefined = 123
  spawnfile = '/explicit/notify-send'
  spawnargs: string[] = []
  finish(code = 0): void {
    this.emit('spawn')
    this.stdin.callback?.()
    this.stdin.emit('close')
    this.stdout.emit('close')
    this.stderr.emit('close')
    this.emit('exit', code, null)
    this.emit('close', code, null)
  }
}
const completion = { cwd: '/workspace/project', sessionName: '<b>A&B</b>', summary: '<a href="x">reply</a>' }
function permission(): ToolPermissionRequest {
  return { id: 'request-1', cwd: '/workspace/project', toolName: 'bash', category: 'shell',
    policyCategories: ['shell'], summary: 'echo <hello>', detail: 'private detail', risks: [],
    canRemember: false, createdAt: Date.now(), timeoutAt: Date.now() + 60_000 }
}
function setup(options: { assertCurrent?: () => void; assertRequestCurrent?: (request: ToolPermissionRequest) => void;
  executable?: string; platform?: NodeJS.Platform; timeoutMs?: number } = {}) {
  const children: FakeChild[] = []
  const spawn = vi.fn<NativeNotificationSpawn>((executable, args) => {
    const child = new FakeChild()
    child.spawnfile = executable
    child.spawnargs = [executable, ...args]
    children.push(child)
    return child as unknown as ChildProcess
  })
  const service = new NativeNotificationService({ executable: '/explicit/notify-send', platform: 'linux',
    assertCurrent: () => {}, environment: { HOME: '/isolated', SECRET: 'private', PATH: '/attacker' },
    spawn, ...options })
  return { service, spawn, children }
}
const flush = async (): Promise<void> => { await Promise.resolve(); await Promise.resolve(); await Promise.resolve() }

afterEach(() => { vi.useRealTimers() })

describe('NativeNotificationService (pure injected child mocks)', () => {
  it('is configuration-only and leaves absent/relative/non-Linux ports unavailable', async () => {
    for (const options of [{ executable: undefined }, { executable: 'notify-send' },
      { executable: '/x\0y' }, { platform: 'darwin' as const }]) {
      const { service, spawn } = setup(options)
      expect(service.snapshot()).toMatchObject({ available: false, pending: 0, activation: 'unavailable' })
      expect(spawn).not.toHaveBeenCalled()
      await expect(service.completion(completion)).rejects.toThrow('Native notification helper request failed')
      expect(spawn).not.toHaveBeenCalled()
      await service.shutdown()
    }
  })

  it('submits consecutive formatter notices as argv, escapes Pango and never inherits arbitrary env', async () => {
    const { service, spawn, children } = setup()
    expect(service.snapshot().available).toBe(true)
    expect(spawn).not.toHaveBeenCalled()
    for (let index = 0; index < 2; index++) {
      const work = service.completion(completion)
      await flush()
      const [file, args, options] = spawn.mock.calls[index]
      expect(file).toBe('/explicit/notify-send')
      expect(args.slice(0, 2)).toEqual(['--app-name=Pion', '--'])
      expect(args[2]).toBe('Pion · 输出完成')
      expect(args[3]).toContain('&lt;b&gt;A&amp;B&lt;/b&gt;')
      expect(args[3]).not.toContain('<a')
      expect(options).toMatchObject({ shell: false, cwd: '/', stdio: ['pipe', 'pipe', 'pipe'], env: { HOME: '/isolated' } })
      expect(options.env).not.toHaveProperty('SECRET')
      expect(options.env).not.toHaveProperty('PATH')
      children[index].finish()
      await work
    }
    expect(service.snapshot()).toMatchObject({ pending: 0, closeUnknown: false, lastDelivery: 'submitted' })
    await service.shutdown()
  })

  it('passes the original request to the pending guard and has no click/approval action', async () => {
    const request = permission()
    const guard = vi.fn()
    const { service, spawn, children } = setup({ assertRequestCurrent: guard })
    const work = service.permission(request, { sessionName: 'real session',
      origin: { cwd: '/worktrees/actual', sessionPath: '/sessions/actual.jsonl' } })
    await flush()
    expect(guard).toHaveBeenCalledWith(request, expect.objectContaining({ sessionName: 'real session' }))
    const args = spawn.mock.calls[0][1]
    expect(args[3]).toContain('会话：real session')
    expect(args[3]).toContain('项目/工作树：actual')
    expect(args[3]).toContain('会话文件：actual.jsonl')
    expect(args[3]).not.toContain('项目/工作树：project')
    expect(args[3]).toContain('echo &lt;hello&gt;')
    expect(args.join('\n')).not.toContain('点击')
    expect(args.join('\n')).not.toContain('--action')
    children[0].finish()
    await work
    await service.shutdown()
  })

  it('rechecks request expiration and actual pending-object guard at dispatch', async () => {
    vi.useFakeTimers()
    const request = permission()
    const { service, spawn } = setup()
    const expired = service.permission(request)
    request.timeoutAt = Date.now() - 1
    await expect(expired).rejects.toThrow('Native notification helper request failed')
    expect(spawn).not.toHaveBeenCalled()
    await service.shutdown()

    const stale = setup({ assertRequestCurrent: original => {
      expect(original).toBe(request)
      throw new Error('private backend/request details')
    } })
    request.timeoutAt = Date.now() + 60_000
    await expect(stale.service.permission(request)).rejects.toThrow(/^Native notification helper request failed$/)
    expect(stale.spawn).not.toHaveBeenCalled()
    await stale.service.shutdown()
  })

  it('rejects an old owner before spawn and suppresses stale success only after actual closure', async () => {
    let live = true
    const { service, spawn, children } = setup({ assertCurrent: () => { if (!live) throw new Error('old owner') } })
    const old = service.completion(completion)
    live = false
    await expect(old).rejects.toThrow('Native notification helper request failed')
    expect(spawn).not.toHaveBeenCalled()
    live = true
    const work = service.completion(completion)
    const failed = expect(work).rejects.toThrow('Native notification helper request failed')
    await flush()
    live = false
    expect(service.snapshot().pending).toBe(1)
    children[0].finish()
    await failed
    await service.shutdown()
  })

  it('joins stdin callback, every real pipe close, child exit and child close', async () => {
    const { service, children } = setup()
    const work = service.completion(completion)
    const settled = vi.fn()
    void work.then(settled)
    await flush()
    const child = children[0]
    child.emit('spawn')
    child.emit('exit', 0, null)
    child.emit('close', 0, null)
    child.stdout.emit('close')
    child.stderr.emit('close')
    await flush()
    expect(settled).not.toHaveBeenCalled()
    expect(service.snapshot()).toMatchObject({ pending: 1, closeUnknown: true })
    child.stdin.emit('close')
    await flush()
    expect(settled).not.toHaveBeenCalled()
    child.stdin.callback?.()
    await work
    expect(service.snapshot()).toMatchObject({ pending: 0, closeUnknown: false })
    await service.shutdown()
  })

  it('timeout/retire keep the original helper pending without kill/retry; shutdown joins late close', async () => {
    vi.useFakeTimers()
    const { service, spawn, children } = setup({ timeoutMs: 10 })
    const work = service.completion(completion)
    const failed = expect(work).rejects.toThrow(/^Native notification helper request failed$/)
    await flush()
    await vi.advanceTimersByTimeAsync(11)
    expect(service.snapshot()).toMatchObject({ pending: 1, closeUnknown: true })
    await expect(service.completion(completion)).rejects.toThrow('Native notification helper request failed')
    expect(spawn).toHaveBeenCalledTimes(1)
    const joined = vi.fn()
    const shutdown = service.shutdown().then(joined)
    await expect(service.completion(completion)).rejects.toThrow('Native notification helper request failed')
    await flush()
    expect(joined).not.toHaveBeenCalled()
    expect(children[0].kill).not.toHaveBeenCalled()
    expect(spawn).toHaveBeenCalledTimes(1)
    children[0].finish()
    await failed
    await shutdown
    expect(joined).toHaveBeenCalledOnce()
    expect(service.snapshot()).toMatchObject({ retired: true, pending: 0, closeUnknown: false })
  })

  it('raw child errors/output stay private and ordinary nonzero failure releases after real closure', async () => {
    const { service, children } = setup()
    const work = service.completion(completion)
    const failed = expect(work).rejects.toThrow(/^Native notification helper request failed$/)
    await flush()
    children[0].stderr.emit('data', Buffer.from('private helper output'))
    children[0].emit('error', new Error('private helper failure'))
    expect(service.snapshot().pending).toBe(1)
    children[0].finish(1)
    await failed
    expect(service.snapshot()).toMatchObject({ pending: 0, lastDelivery: 'failed' })
    await service.shutdown()
  })

  it('child close without an exit receipt retains the original slot until a late matching exit', async () => {
    const { service, children } = setup()
    const work = service.completion(completion)
    await flush()
    const child = children[0]
    child.emit('spawn')
    child.stdin.callback?.()
    for (const stream of [child.stdin, child.stdout, child.stderr]) stream.emit('close')
    child.emit('close', 0, null)
    const joined = vi.fn()
    const shutdown = service.shutdown().then(joined)
    const failed = expect(work).rejects.toThrow('Native notification helper request failed')
    await flush()
    expect(service.snapshot()).toMatchObject({ pending: 1, closeUnknown: true })
    expect(joined).not.toHaveBeenCalled()
    child.emit('exit', 0, null)
    await failed
    await shutdown
  })
})
