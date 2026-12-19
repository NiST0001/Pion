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
  executable?: string; platform?: NodeJS.Platform; environment?: NodeJS.ProcessEnv } = {}) {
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
    expect(spec.args.slice(0, 3)).toEqual(['--app-name=Oneiron', '--', 'Oneiron · 输出完成'])
    expect(spec.args[3]).toContain('&lt;b&gt;A&amp;B&lt;/b&gt;')
    expect(spec.args[3]).not.toContain('<a')
    expect(service.snapshot()).toMatchObject({ pending: 0, closeUnknown: false, lastDelivery: 'submitted' })
    await service.shutdown()
  })

  it('passes plain macOS notice text as independent AppleScript arguments', async () => {
    const { service, run } = setup({ platform: 'darwin' })
    expect(service.snapshot().available).toBe(true)
    expect(run).not.toHaveBeenCalled()
    await service.completion({ ...completion, cwd: '/Users/名字/开发 项目', summary: `回复 "中文" & '🌅'` })
    expect(run.mock.calls[0][1]).toMatchObject({ executable: '/usr/bin/osascript', cwd: '/',
      inheritEnv: false, captureOutput: false, args: ['-e', expect.stringContaining('display notification'), 'Oneiron · 输出完成',
        expect.stringContaining('会话：<b>A&B</b>')] })
    const [, script, , body] = run.mock.calls[0][1].args
    expect(script).not.toContain('A&B')
    expect(body).toContain('项目/工作树：开发 项目')
    expect(body).toContain(`回复 "中文" & '🌅'`)
    await service.shutdown()
  })

  it('uses a fixed Windows toast command with per-request Unicode data outside the script', async () => {
    const environment = { SystemRoot: 'D:\\Windows', windir: 'C:\\Windows' }
    const { service, run } = setup({ platform: 'win32', environment })
    expect(service.snapshot().available).toBe(true)
    expect(run).not.toHaveBeenCalled()
    environment.SystemRoot = 'C:\\changed'
    await service.completion({ ...completion, cwd: 'D:\\用户\\开发 项目', summary: `回复 '$(value)' <tag> & 🌅` })
    await service.permission(permission())
    const [first, second] = run.mock.calls.map(([, spec]) => spec)
    expect(first).toMatchObject({ executable: 'D:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe',
      cwd: 'D:\\Windows\\System32', inheritEnv: false, captureOutput: false,
      args: ['-NoProfile', '-NonInteractive', '-Command', expect.stringContaining('CreateToastNotifier')],
      env: { SystemRoot: 'D:\\Windows', PION_NOTIFICATION_TITLE: 'Oneiron · 输出完成',
        PION_NOTIFICATION_BODY: expect.stringContaining(`回复 '$(value)' <tag> & 🌅`) } })
    expect(first.env?.PION_NOTIFICATION_BODY).toContain('项目/工作树：开发 项目')
    expect(first.args.join(' ')).not.toContain('$(value)')
    expect(first.args[3]).toContain('Oneiron.lnk')
    expect(first.args[3]).toContain('dev.pion.native')
    expect(second.args).toEqual(first.args)
    expect(second.env?.PION_NOTIFICATION_BODY).toContain('echo <hello>')
    expect(second.env?.PION_NOTIFICATION_BODY).not.toContain('点击')
    await service.shutdown()
  })

  it.each(['linux', 'darwin', 'win32'] as const)('keeps the explicit helper argument contract on %s', async platform => {
    const executable = platform === 'win32' ? 'C:\\My Helpers\\notify.exe' : '/explicit/notify-send'
    const { service, run } = setup({ platform, executable })
    await service.completion(completion)
    expect(run.mock.calls[0][1]).toMatchObject({ executable,
      args: ['--app-name=Oneiron', '--', 'Oneiron · 输出完成', expect.stringContaining('&lt;b&gt;A&amp;B&lt;/b&gt;')] })
    await service.shutdown()
  })

  it('keeps relative, invalid and unsupported configurations unavailable', async () => {
    for (const options of [{ executable: 'notify-send' }, { executable: '/x\0y' }, { platform: 'freebsd' as const }]) {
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

  it('ends a returned missing-receipt failure locally and allows a later explicit delivery', async () => {
    const { service, run } = setup()
    run.mockResolvedValueOnce(closed({ closeReceipt: undefined }))
    await expect(service.completion(completion)).rejects.toThrow('Native notification helper request failed')
    await flush()
    expect(service.snapshot()).toMatchObject({ pending: 0, closeUnknown: false })
    await service.completion(completion)
    expect(run).toHaveBeenCalledTimes(2)
    await service.shutdown()
  })
})
