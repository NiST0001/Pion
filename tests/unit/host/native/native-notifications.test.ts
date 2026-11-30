import { describe, expect, it, vi } from 'vitest'
import { NativeNotificationService } from '../../../../src/host/native/system/notifications'
import type { CommandResult, CommandRunner } from '../../../../src/main/command-runner'
import type { ToolPermissionRequest } from '../../../../src/shared/types'

const completion = { cwd: '/workspace/project', sessionName: '<b>A&B</b>', summary: '<a href="x">reply</a>' }
const closed = (values: Partial<CommandResult> = {}): CommandResult => ({ exitCode: 0, durationMs: 0,
  cancelled: false, timedOut: false, closeReceipt: { version: 1, boundary: 'child-and-stdio-closed' }, ...values })
function permission(): ToolPermissionRequest {
  return { id: 'request-1', cwd: '/workspace/project', toolName: 'bash', category: 'shell',
    policyCategories: ['shell'], summary: 'echo <hello>', detail: 'private detail', risks: [],
    canRemember: false, createdAt: Date.now(), timeoutAt: Date.now() + 60_000 }
}
function setup(options: { assertCurrent?: () => void; assertRequestCurrent?: (request: ToolPermissionRequest) => void;
  executable?: string; platform?: NodeJS.Platform } = {}) {
  const run = vi.fn<CommandRunner['run']>().mockResolvedValue(closed())
  const service = new NativeNotificationService({ platform: 'linux', assertCurrent() {},
    environment: { HOME: '/isolated', PATH: '/desktop/bin', DBUS_SESSION_BUS_ADDRESS: 'unix:path=/desktop/bus' },
    runner: { run }, ...options })
  return { service, run }
}
const flush = async (): Promise<void> => { await Promise.resolve(); await Promise.resolve(); await Promise.resolve() }

describe('NativeNotificationService (injected shared runner only)', () => {
  it('keeps construction/state inert and uses notify-send through the captured PATH on actual delivery', async () => {
    const { service, run } = setup()
    expect(service.snapshot()).toMatchObject({ available: true, pending: 0, activation: 'unavailable' })
    expect(run).not.toHaveBeenCalled()
    await service.completion(completion)
    const spec = run.mock.calls[0][1]
    expect(spec).toMatchObject({ executable: 'notify-send', cwd: '/', inheritEnv: false, captureOutput: false,
      env: { PATH: '/desktop/bin', DBUS_SESSION_BUS_ADDRESS: 'unix:path=/desktop/bus' } })
    expect(spec.args.slice(0, 3)).toEqual(['--app-name=Pion', '--', 'Pion · 输出完成'])
    expect(spec.args[3]).toContain('&lt;b&gt;A&amp;B&lt;/b&gt;')
    expect(spec.args[3]).not.toContain('<a')
    expect(service.snapshot()).toMatchObject({ pending: 0, closeUnknown: false, lastDelivery: 'submitted' })
    await service.shutdown()
  })

  it('preserves an explicit absolute helper and keeps relative/invalid/non-Linux configurations unavailable', async () => {
    const explicit = setup({ executable: '/explicit/notify-send' })
    await explicit.service.completion(completion)
    expect(explicit.run.mock.calls[0][1].executable).toBe('/explicit/notify-send')
    await explicit.service.shutdown()
    for (const options of [{ executable: 'notify-send' }, { executable: '/x\0y' }, { platform: 'darwin' as const }]) {
      const { service, run } = setup(options)
      expect(service.snapshot().available).toBe(false)
      await expect(service.completion(completion)).rejects.toThrow('Native notification helper request failed')
      expect(run).not.toHaveBeenCalled()
      await service.shutdown()
    }
  })

  it('retains the original permission guard, route, deadline and manual confirmation', async () => {
    const request = permission()
    const guard = vi.fn()
    const { service, run } = setup({ assertRequestCurrent: guard })
    await service.permission(request, { sessionName: 'real session',
      origin: { cwd: '/worktrees/actual', sessionPath: '/sessions/actual.jsonl' } })
    expect(guard).toHaveBeenCalledWith(request, expect.objectContaining({ sessionName: 'real session' }))
    const args = run.mock.calls[0][1].args
    expect(args[3]).toContain('会话：real session')
    expect(args[3]).toContain('项目/工作树：actual')
    expect(args[3]).toContain('echo &lt;hello&gt;')
    expect(args.join('\n')).not.toContain('点击')
    expect(args.join('\n')).not.toContain('--action')
    const expired = service.permission(request)
    request.timeoutAt = Date.now() - 1
    await expect(expired).rejects.toThrow('Native notification helper request failed')
    expect(run).toHaveBeenCalledTimes(1)
    await service.shutdown()
  })

  it('rejects stale sources before dispatch and keeps admitted helper work through retirement', async () => {
    let live = true
    const { service, run } = setup({ assertCurrent() { if (!live) throw new Error('old owner') } })
    const stale = service.completion(completion)
    live = false
    await expect(stale).rejects.toThrow('Native notification helper request failed')
    expect(run).not.toHaveBeenCalled()
    live = true
    let finish!: (result: CommandResult) => void
    run.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const work = service.completion(completion)
    const failed = expect(work).rejects.toThrow('Native notification helper request failed')
    await flush()
    const joined = vi.fn()
    const shutdown = service.shutdown().then(joined)
    await flush()
    expect(joined).not.toHaveBeenCalled()
    expect(service.snapshot().pending).toBe(1)
    finish(closed())
    await failed
    await shutdown
    expect(joined).toHaveBeenCalledOnce()
    expect(service.snapshot().lastDelivery).toBe('none')
  })

  it('reports ordinary closed failure and missing PATH executable without retry or unknown retention', async () => {
    const { service, run } = setup()
    for (const result of [closed({ exitCode: 1, spawnError: 'private helper details' }),
      closed({ exitCode: undefined, spawnError: 'missing', spawnNotExecuted: true, closeReceipt: undefined }),
      closed({ timedOut: true })]) {
      run.mockResolvedValueOnce(result)
      await expect(service.completion(completion)).rejects.toThrow(/^Native notification helper request failed$/)
      expect(service.snapshot()).toMatchObject({ pending: 0, closeUnknown: false, lastDelivery: 'failed' })
    }
    expect(run).toHaveBeenCalledTimes(3)
    await service.shutdown()
  })

  it('retains an unknown original operation and blocks new delivery without retry', async () => {
    const { service, run } = setup()
    run.mockResolvedValueOnce(closed({ closeReceipt: undefined }))
    void service.completion(completion)
    await flush()
    expect(service.snapshot()).toMatchObject({ pending: 1, closeUnknown: true })
    await expect(service.completion(completion)).rejects.toThrow('Native notification helper request failed')
    expect(run).toHaveBeenCalledOnce()
    const joined = vi.fn()
    void service.shutdown().then(joined)
    await flush()
    expect(joined).not.toHaveBeenCalled()
  })
})
