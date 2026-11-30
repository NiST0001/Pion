import { describe, expect, it, vi } from 'vitest'
import { NativeSystemUrlOpener } from '../../../../src/host/native/system/system-url'
import type { CommandRunner, CommandResult } from '../../../../src/main/command-runner'

const tick = async () => { for (let n = 0; n < 8; n++) await Promise.resolve() }
const desktopEnvironment = { HOME: '/home/test', WAYLAND_DISPLAY: 'wayland-1', DISPLAY: ':42',
  DBUS_SESSION_BUS_ADDRESS: 'unix:path=/fixture/bus', HTTPS_PROXY: 'http://fixture.invalid',
  http_proxy: 'http://fixture.invalid', PATH: '/fixture/bin:/usr/bin:/bin', BROWSER: '/fixture/browser' }
function harness() {
  let finish!: (value: CommandResult) => void
  const result = new Promise<CommandResult>(resolve => { finish = resolve })
  const runner = { run: vi.fn(() => result), cancel: vi.fn(() => result.then(() => true)) }
  const owner = vi.fn()
  const opener = new NativeSystemUrlOpener('/usr/bin/xdg-open', owner, runner as unknown as CommandRunner, desktopEnvironment)
  return { opener, runner, owner, finish }
}
const closed: CommandResult = { exitCode: 0, durationMs: 1, cancelled: false, timedOut: false,
  closeReceipt: { version: 1, boundary: 'child-and-stdio-closed' } }

describe('native owned system URL helper', () => {
  it('honors an explicit opener with the captured desktop environment and no output pipes', async () => {
    const h = harness(); const guard = vi.fn()
    const work = h.opener.openExternal('https://example.com/oauth?a=1&b=2', guard)
    await tick()
    expect(h.runner.run).toHaveBeenCalledWith(expect.any(String), {
      executable: '/usr/bin/xdg-open', args: ['https://example.com/oauth?a=1&b=2'], cwd: '/', timeoutMs: 30_000,
      inheritEnv: false, captureOutput: false, env: desktopEnvironment
    }, expect.any(Function))
    h.finish(closed); await work
    expect(guard).toHaveBeenCalledTimes(3)
  })
  it.runIf(process.platform === 'linux')('uses standard xdg-open lookup only on explicit activation', async () => {
    let finish!: (value: CommandResult) => void
    const runner = { run: vi.fn(() => new Promise<CommandResult>(resolve => { finish = resolve })) }
    const environment = { ...desktopEnvironment }
    const owner = vi.fn(), guard = vi.fn()
    const opener = new NativeSystemUrlOpener(undefined, owner, runner as unknown as CommandRunner, environment)
    expect(runner.run).not.toHaveBeenCalled()
    environment.PATH = '/changed-after-capture'
    const work = opener.openExternal('https://example.com/', guard)
    await tick()
    expect(runner.run).toHaveBeenCalledWith(expect.any(String), expect.objectContaining({
      executable: 'xdg-open', args: ['https://example.com/'], env: desktopEnvironment
    }), expect.any(Function))
    finish(closed); await work
    expect(owner).toHaveBeenCalledTimes(3)
    expect(guard).toHaveBeenCalledTimes(3)
    expect(() => new NativeSystemUrlOpener('relative/opener', owner)).toThrow('absolute')
  })
  it('checks the original guard immediately before dispatch', async () => {
    const h = harness(); let current = true
    const work = h.opener.openExternal('https://example.com/', () => { if (!current) throw new Error('retired') })
    current = false
    await expect(work).rejects.toThrow('retired')
    expect(h.runner.run).not.toHaveBeenCalled()
  })
  it('requests cancellation yet holds shutdown until the original helper Promise settles', async () => {
    const h = harness()
    const work = h.opener.openExternal('https://example.com/', () => {})
    const rejected = expect(work).rejects.toThrow('retired')
    await tick(); h.opener.retire()
    let drained = false
    const drain = h.opener.shutdown().then(() => { drained = true })
    await tick(); expect(drained).toBe(false); expect(h.runner.cancel).toHaveBeenCalled()
    h.finish(closed); await rejected; await drain
  })
  it('cancels the current helper once, keeps the slot through actual close and preserves the opener port', async () => {
    const h = harness()
    const work = h.opener.openExternal('https://example.com/', () => {})
    const failed = expect(work).rejects.toThrow('helper request failed')
    await tick()
    h.opener.cancelCurrent(); h.opener.cancelCurrent()
    expect(h.runner.cancel).toHaveBeenCalledTimes(1)
    expect(() => h.opener.openExternal('https://example.com/next', () => {})).toThrow('pending')
    h.finish({ ...closed, cancelled: true })
    await failed
    h.runner.run.mockResolvedValueOnce(closed)
    await expect(h.opener.openExternal('https://example.com/next', () => {})).resolves.toBeUndefined()
    expect(h.runner.run).toHaveBeenCalledTimes(2)
  })
  it('pre-dispatch cancellation rejects the reserved request without spawning a helper', async () => {
    const h = harness()
    const work = h.opener.openExternal('https://example.com/', () => {})
    h.opener.cancelCurrent()
    await expect(work).rejects.toThrow('cancelled before dispatch')
    expect(h.runner.run).not.toHaveBeenCalled()
  })
  it('rejects non-http protocols and URL credentials without dispatch', () => {
    const h = harness()
    for (const url of ['file:///tmp/a', 'https://user:password@example.com/', 'javascript:alert(1)']) {
      expect(() => h.opener.openExternal(url, () => {})).toThrow('URL invalid')
    }
    expect(h.runner.run).not.toHaveBeenCalled()
  })
})
