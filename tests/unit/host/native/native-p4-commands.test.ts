import { describe, expect, it, vi } from 'vitest'
import { createNativeP4CommandsDomain, createNativeP4DesktopCommandExecutor, executeNativeP4ComposerCommand, type NativeP4CommandBridge, type NativeP4CommandLease } from '../../../../src/host/native/business/commands'
import { parseNativeP4CommandArgs, parseNativeP4Slash, type NativeP4CommandScope } from '../../../../src/shared/desktop-protocol/native-p4-commands'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'
const scope: NativeP4CommandScope = { cwd: '/project', sessionPath: '/sessions/a', sessionId: 'a', backendId: 'backend', selectionRevision: 2, revision: 3, leafId: 'leaf' }
function setup() {
  let current = true
  const assertCurrent = vi.fn(() => { if (!current) throw new Error('Retired selection') })
  const context: NativeBusinessContext = { target: { cwd: scope.cwd, sessionPath: scope.sessionPath ?? null, sessionId: scope.sessionId, selectionRevision: 2 }, ownerId: 8, intentRevision: 9, assertCurrent }
  const lease: NativeP4CommandLease = { scope: { ...scope }, statusText: 'Cached status', assertCurrent, assertIdle: vi.fn(), compact: vi.fn(async () => {}) }
  const executeDesktopCommand = vi.fn(async () => 'literal <a href="https://example.invalid">text</a>')
  const captureExisting = vi.fn(() => lease as NativeP4CommandLease | null)
  const domain = createNativeP4CommandsDomain({ captureExisting, executeDesktopCommand })
  return { domain, context, lease, executeDesktopCommand, captureExisting, retireSelection() { current = false } }
}
describe('native P4 command route', () => {
  it('consumes exact malformed core commands and leaves resources SDK-owned', () => {
    expect(parseNativeP4Slash('/export a\nb')).toEqual({ name: 'export', argument: 'a\nb' })
    expect(parseNativeP4Slash('/HELP')).toEqual({ name: 'help', argument: '' })
    expect(parseNativeP4Slash('/skill:custom hi')).toBeNull()
    expect(parseNativeP4Slash('/session-extra')).toBeNull()
    expect(() => parseNativeP4CommandArgs('execute', { rawSlash: '/unknown' })).toThrow()
    expect(() => parseNativeP4CommandArgs('execute', { rawSlash: '/name x', attachments: [] })).toThrow()
    expect(() => parseNativeP4CommandArgs('execute', { rawSlash: '/name x', scope: { ...scope, revision: -1 } })).toThrow()
  })
  it('reads local directory/help/hotkeys/credits without a backend or executor', async () => {
    const x = setup(); x.captureExisting.mockReturnValue(null)
    expect(await x.domain.execute('list', {}, x.context)).toMatchObject({ status: 'display', commands: expect.any(Array) })
    for (const rawSlash of ['/help', '/hotkeys', '/credits']) expect(await x.domain.execute('execute', { rawSlash }, x.context)).toMatchObject({ status: 'display' })
    expect(x.executeDesktopCommand).not.toHaveBeenCalled()
    expect(await x.domain.execute('execute', { rawSlash: '/status' }, x.context)).toMatchObject({ status: 'unavailable' })
  })
  it('only uses cached existing facts for status and returns a scope for explicit execution', async () => {
    const x = setup()
    expect(await x.domain.execute('execute', { rawSlash: '/status' }, x.context)).toMatchObject({ text: 'Cached status', scope })
    expect(x.executeDesktopCommand).not.toHaveBeenCalled()
    expect(await x.domain.execute('execute', { rawSlash: '/export a.jsonl' }, x.context)).toMatchObject({ status: 'unavailable' })
    expect(await x.domain.execute('execute', { rawSlash: '/compact', scope: { ...scope, leafId: 'old' } }, x.context)).toMatchObject({ status: 'unavailable' })
    expect(x.executeDesktopCommand).not.toHaveBeenCalled()
  })
  it('never forwards unconfirmed sharing or malformed native arguments', async () => {
    const x = setup()
    expect(await x.domain.execute('execute', { rawSlash: '/share', scope }, x.context)).toMatchObject({ status: 'unavailable' })
    await x.domain.execute('execute', { rawSlash: '/name a\nb', scope }, x.context)
    await x.domain.execute('execute', { rawSlash: '/session extra', scope }, x.context)
    expect(x.executeDesktopCommand).not.toHaveBeenCalled()
  })
  it('retains true pending across retirement and preserves the completed mutation', async () => {
    const x = setup()
    let resolve!: (v: string) => void
    x.executeDesktopCommand.mockImplementation(() => new Promise<string>(r => { resolve = r }))
    const first = x.domain.execute('execute', { rawSlash: '/export a.jsonl', scope }, x.context)
    await expect(x.domain.execute('execute', { rawSlash: '/copy', scope }, x.context)).rejects.toThrow('pending')
    x.domain.retire?.(); let drained = false
    const shutdown = x.domain.shutdown!().then(() => { drained = true })
    await Promise.resolve(); expect(drained).toBe(false)
    resolve('finished')
    await expect(first).resolves.toEqual({ status: 'display', text: 'finished' })
    await shutdown; expect(drained).toBe(true)
  })
  it('retains complete display text without interpreting markup', async () => {
    const x = setup()
    expect(await x.domain.execute('execute', { rawSlash: '/session', scope }, x.context)).toMatchObject({ text: 'literal <a href="https://example.invalid">text</a>' })
    x.executeDesktopCommand.mockResolvedValue('a'.repeat(20000))
    expect((await x.domain.execute('execute', { rawSlash: '/session', scope }, x.context) as { text: string }).text).toHaveLength(20000)
  })
  it('uses the retained Bridge export path and actual operation reservation', async () => {
    const x = setup()
    const exportSessionForCommand = vi.fn(async () => '/project/out.jsonl')
    const withSessionOperation = vi.fn(async <T>(work: () => T | Promise<T>) => work())
    const bridge = { withSessionOperation, exportSessionForCommand } as unknown as NativeP4CommandBridge
    const execute = createNativeP4DesktopCommandExecutor(bridge)
    expect(await execute('/export out.jsonl', x.lease, x.context)).toBe('/project/out.jsonl')
    expect(withSessionOperation).toHaveBeenCalledOnce()
    expect(x.lease.assertIdle).toHaveBeenCalledOnce()
    expect(exportSessionForCommand).toHaveBeenCalledWith({ cwd: scope.cwd, sessionPath: scope.sessionPath, sessionId: scope.sessionId, backendId: scope.backendId }, 'out.jsonl', 8, expect.any(Function))
  })
  it('threads the original intent and cached lease guard through queued copy/export work', async () => {
    for (const command of ['/copy', '/export out.jsonl']) {
      const x = setup()
      let boundary!: () => void
      let finish!: () => void
      const pending = new Promise<void>(resolve => { finish = resolve })
      const sideEffect = vi.fn()
      const invoke = async (...args: unknown[]) => {
        boundary = args.at(-1) as () => void
        await pending
        boundary(); sideEffect()
        return command === '/copy' ? true : '/project/out.jsonl'
      }
      const bridge = { withSessionOperation: async <T>(work: () => T | Promise<T>) => work(),
        copyLastAssistantText: invoke, exportSessionForCommand: invoke } as unknown as NativeP4CommandBridge
      const work = createNativeP4DesktopCommandExecutor(bridge)(command, x.lease, x.context)
      const observed = expect(work).rejects.toThrow('Retired selection')
      x.retireSelection(); finish()
      await observed
      expect(sideEffect).not.toHaveBeenCalled()
    }
  })
  it('retains a successful export fact when the display intent retires after file publication', async () => {
    const x = setup()
    const bridge = { withSessionOperation: async <T>(work: () => T | Promise<T>) => work(),
      exportSessionForCommand: async () => { x.retireSelection(); return '/project/published.jsonl' } } as unknown as NativeP4CommandBridge
    await expect(createNativeP4DesktopCommandExecutor(bridge)('/export published.jsonl', x.lease, x.context))
      .resolves.toBe('/project/published.jsonl')
  })
  it('routes /name through the saved selection without a runtime or idle probe', async () => {
    const x = setup()
    const sessionName = vi.fn(async (name: string) => name || '原标题')
    const ports = { captureExisting: x.captureExisting, executeDesktopCommand: x.executeDesktopCommand,
      prepareExisting: vi.fn(), sessionName }
    const domain = createNativeP4CommandsDomain(ports)
    const send = (raw: string) => executeNativeP4ComposerCommand(ports, domain, raw, x.context)
    await expect(send('/name')).resolves.toMatchObject({ text: '原标题' })
    await expect(send('/name renamed')).resolves.toMatchObject({ text: '已提交会话名称。' })
    expect(sessionName).toHaveBeenLastCalledWith('renamed', expect.objectContaining({ target: x.context.target }))
    await expect(domain.execute('execute', { rawSlash: '/name', scope: { ...scope, leafId: 'older' } }, x.context))
      .resolves.toMatchObject({ text: '原标题' })
    await expect(domain.execute('execute', { rawSlash: '/name stale', scope: { ...scope, sessionId: 'other' } }, x.context))
      .resolves.toMatchObject({ status: 'unavailable' })
    expect(sessionName).toHaveBeenCalledTimes(3)
    expect(ports.captureExisting).not.toHaveBeenCalled()
    expect(ports.prepareExisting).not.toHaveBeenCalled()
    expect(x.executeDesktopCommand).not.toHaveBeenCalled()
  })
  it('forwards the live context guard to compact before mutation without post-leaf self-rejection', async () => {
    const x = setup()
    x.lease.compact = vi.fn(async (_instructions, beforeMutation) => {
      beforeMutation?.()
      x.lease.assertCurrent = () => { throw new Error('Old leaf retired by successful compact') }
    })
    const bridge = { withSessionOperation: async <T>(work: () => T | Promise<T>) => work() } as unknown as NativeP4CommandBridge
    await expect(createNativeP4DesktopCommandExecutor(bridge)('/compact', x.lease, x.context)).resolves.toBe('压缩操作已收口。')
    expect(x.lease.compact).toHaveBeenCalledWith(undefined, x.context.assertCurrent)
  })
  it('shares Composer interception and pending without touching resource commands', async () => {
    const x = setup()
    const ports = { captureExisting: x.captureExisting, executeDesktopCommand: x.executeDesktopCommand }
    expect(await executeNativeP4ComposerCommand(ports, x.domain, '/skill:resource', x.context)).toBeNull()
    expect(x.captureExisting).not.toHaveBeenCalled()
    expect(await executeNativeP4ComposerCommand(ports, x.domain, '/session', x.context)).toMatchObject({ status: 'display' })
    expect(x.executeDesktopCommand).toHaveBeenCalledWith('/session', x.lease, expect.objectContaining({ ownerId: 8 }))
    expect(await executeNativeP4ComposerCommand(ports, x.domain, '/share', x.context)).toMatchObject({ status: 'unavailable' })
  })
  it('dispatches confirmed actions once on the captured session and keeps import local', async () => {
    const x = setup()
    const runDesktop = vi.fn(async () => 'ok')
    const importSession = vi.fn(async () => 'imported')
    const domain = createNativeP4CommandsDomain({
      captureExisting: x.captureExisting, prepareExisting: async () => ({ ...x.lease, runDesktop }), importSession,
      executeDesktopCommand: createNativeP4DesktopCommandExecutor({
        withSessionOperation: async op => op()
      } as NativeP4CommandBridge)
    })
    for (const rawSlash of ['/tree', '/tree leaf', '/reload', '/share', '/bug sample', '/llama list', '/scoped-models all']) {
      const confirmed = rawSlash === '/tree' ? {} : { confirmed: true }
      expect(await domain.execute('execute', { rawSlash, ...confirmed }, x.context)).toMatchObject({ text: 'ok' })
      const [name, argument = ''] = rawSlash.slice(1).split(' ')
      expect(runDesktop).toHaveBeenLastCalledWith(name, argument, expect.any(Function))
    }
    expect(await domain.execute('execute', { rawSlash: '/import x.jsonl', confirmed: true }, x.context)).toMatchObject({ text: 'imported' })
    expect(importSession).toHaveBeenCalledOnce()
    expect(runDesktop).toHaveBeenCalledTimes(7)
  })
  it('keeps idle checks before actual mutation API invocation', async () => {
    const x = setup(); const compact = x.lease.compact
    x.lease.assertIdle = () => { throw new Error('Actual RPC pending') }
    const bridge = { withSessionOperation: async <T>(work: () => T | Promise<T>) => work() } as unknown as NativeP4CommandBridge
    await expect(createNativeP4DesktopCommandExecutor(bridge)('/compact', x.lease, x.context)).rejects.toThrow('Actual RPC pending')
    expect(compact).not.toHaveBeenCalled()
  })
})
