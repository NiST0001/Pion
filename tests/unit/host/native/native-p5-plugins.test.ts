import { describe, expect, it, vi } from 'vitest'
import { createNativeP5PluginsDomain } from '../../../../src/host/native/business/plugins'
import { parseNativePluginInput } from '../../../../src/shared/desktop-protocol/native-p5-plugins'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

const item = { name: 'fixture', source: 'npm:fixture', description: 'plain data', type: 'extension', packageUrl: 'https://pi.dev/packages/fixture' }
function fixture() {
  let active = true
  let revision = 1
  const getScope = vi.fn(() => ({ kind: 'agent-user' as const, id: 'opaque-scope', label: 'Agent user packages' }))
  const manager = {
    getCachedCatalog: vi.fn(() => null),
    getCatalog: vi.fn(async () => [item]), getInstalled: vi.fn(async () => ['npm:fixture']),
    install: vi.fn(async (source: string, guard?: () => void) => { guard?.(); return { source, output: 'PRIVATE RAW SECRET' } }),
    uninstall: vi.fn(async (source: string, guard?: () => void) => { guard?.(); return { source, output: 'PRIVATE RAW SECRET' } })
  }
  const opener = vi.fn(async (_url: string, guard: () => void) => { guard() })
  const resourcesChanged = vi.fn(async () => undefined)
  const domain = createNativeP5PluginsDomain({ manager, getScope, mutationAvailable: true, ownerGuard() { if (!active) throw Error('retired') }, opener, resourcesChanged })
  const context = (): NativeBusinessContext => ({ target: null, ownerId: 1, intentRevision: revision++, assertCurrent() { if (!active) throw Error('retired') } })
  const call = (operation: string, args: unknown) => domain.execute(operation, args, context()) as Promise<any>
  return { domain, manager, opener, resourcesChanged, getScope, call, retire: () => { active = false; domain.retire?.() } }
}
const catalog = { refresh: false, offset: 0, limit: 8, query: '', filter: 'all', snapshotId: null }

describe('native P5 plugin domain', () => {
  it('snapshot and construction are inert; explicit reads keep installed unknown until success', async () => {
    const f = fixture()
    expect(await f.call('snapshot', {})).toMatchObject({ kind: 'snapshot', scope: null, installedState: { state: 'unknown' } })
    expect(f.getScope).not.toHaveBeenCalled()
    expect(f.manager.getCatalog).not.toHaveBeenCalled()
    expect(f.manager.getInstalled).not.toHaveBeenCalled()
    expect((await f.call('catalog', catalog)).items[0].installed).toBeNull()
    expect((await f.call('installed', { offset: 0, limit: 8 })).items[0].installed).toBe(true)
    const page = await f.call('catalog', catalog)
    expect(page.items[0].installed).toBe(true)
    expect(f.manager.getCatalog).toHaveBeenCalledOnce()
  })

  it('requires one-use confirmation and strips raw mutation output', async () => {
    const f = fixture()
    const confirmation = await f.call('prepare', { action: 'install', source: 'npm:fixture' })
    expect(f.manager.install).not.toHaveBeenCalled()
    expect(confirmation).toMatchObject({ kind: 'confirmation', scope: { kind: 'agent-user', id: 'opaque-scope' } })
    const result = await f.call('apply', { ticket: confirmation.ticket, confirmed: true })
    expect(result).toMatchObject({ kind: 'mutation', state: 'succeeded' })
    expect(JSON.stringify(result)).not.toContain('SECRET')
    expect(f.resourcesChanged).toHaveBeenCalledOnce()
    expect(await f.call('operation', { operationId: result.operationId })).toEqual(result)
    await expect(f.call('apply', { ticket: confirmation.ticket, confirmed: true })).rejects.toThrow('invalid-ticket')
    expect(f.manager.install).toHaveBeenCalledOnce()
  })

  it('retires catalog snapshot identities after a real mutation and successful installed reread', async () => {
    const f = fixture()
    const page = await f.call('catalog', catalog)
    const confirmation = await f.call('prepare', { action: 'uninstall', source: 'npm:fixture' })
    await f.call('apply', { ticket: confirmation.ticket, confirmed: true })
    await expect(f.call('open', { snapshotId: page.snapshotId, source: item.source, kind: 'package' })).rejects.toThrow('stale-snapshot')
    expect((await f.call('snapshot', {})).installedState.state).toBe('unknown')
  })

  it('keeps successful cached data after refresh failure and suppresses raw error', async () => {
    const f = fixture()
    const first = await f.call('catalog', catalog)
    f.manager.getCatalog.mockRejectedValueOnce(new Error('PRIVATE SECRET URL'))
    const page = await f.call('catalog', { ...catalog, refresh: true })
    expect(page.snapshotId).toBe(first.snapshotId)
    const snapshot = await f.call('snapshot', {})
    expect(snapshot.catalogState).toMatchObject({ state: 'error', stale: true, errorCode: 'plugins.catalog-failed' })
    expect(JSON.stringify(snapshot)).not.toContain('SECRET')
  })

  it('keeps installed status unknown after a read failure and permits explicit recovery', async () => {
    const f = fixture()
    await f.call('installed', { offset: 0, limit: 8 })
    f.manager.getInstalled.mockRejectedValueOnce(new Error('SECRET installed config'))
    const failed = await f.call('installed', { offset: 0, limit: 8 })
    expect(failed.installedState).toMatchObject({ state: 'error', errorCode: 'plugins.installed-failed' })
    expect((await f.call('catalog', catalog)).items[0].installed).toBeNull()
    expect(JSON.stringify(failed)).not.toContain('SECRET')
    expect((await f.call('installed', { offset: 0, limit: 8 })).items[0].installed).toBe(true)
  })

  it('retains the original mutation slot when dispatch failed without a close receipt', async () => {
    const f = fixture()
    f.manager.install.mockImplementationOnce(async (_source, guard) => {
      guard?.()
      throw Object.assign(new Error('SECRET package log'), { closeUnknown: true })
    })
    const confirmation = await f.call('prepare', { action: 'install', source: item.source })
    const result = await f.call('apply', { ticket: confirmation.ticket, confirmed: true })
    expect(result).toMatchObject({ state: 'unknown', warning: 'plugins.mutation-unknown' })
    expect(JSON.stringify(result)).not.toContain('SECRET')
    await f.call('installed', { offset: 0, limit: 8 })
    expect(await f.call('snapshot', {})).toMatchObject({ mutationState: 'unknown', mutationOperationId: result.operationId,
      available: { mutation: false } })
    expect(await f.call('operation', { operationId: result.operationId })).toEqual(result)
    await expect(f.call('prepare', { action: 'uninstall', source: item.source })).rejects.toThrow('unavailable-or-busy')
    expect(f.manager.install).toHaveBeenCalledOnce()
    expect(f.manager.uninstall).not.toHaveBeenCalled()
    expect(f.resourcesChanged).not.toHaveBeenCalled()
  })

  it('opens only exact host-owned catalog URLs', async () => {
    const f = fixture()
    const page = await f.call('catalog', catalog)
    await f.call('open', { snapshotId: page.snapshotId, source: item.source, kind: 'package' })
    expect(f.opener.mock.calls[0][0]).toBe(item.packageUrl)
    await expect(f.call('open', { snapshotId: page.snapshotId, source: 'npm:other', kind: 'package' })).rejects.toThrow('invalid-link')
  })

  it('retirement holds the original mutation Promise without publishing or reinstallation', async () => {
    const f = fixture()
    let finish!: () => void
    let started!: () => void
    const ready = new Promise<void>(resolve => { started = resolve })
    f.manager.install.mockImplementationOnce(async (source, guard) => {
      guard?.(); started()
      await new Promise<void>(resolve => { finish = resolve })
      return { source, output: 'private' }
    })
    const confirmation = await f.call('prepare', { action: 'install', source: item.source })
    const pending = f.call('apply', { ticket: confirmation.ticket, confirmed: true })
    const rejection = expect(pending).rejects.toThrow('retired')
    await ready
    f.retire()
    let stopped = false
    const shutdown = f.domain.shutdown!().then(() => { stopped = true })
    await Promise.resolve()
    expect(stopped).toBe(false)
    finish()
    await rejection
    await shutdown
    expect(f.manager.install).toHaveBeenCalledOnce()
    expect(f.resourcesChanged).toHaveBeenCalledOnce()
  })

  it('bounds projection while preserving exact source and eight-item maximum', async () => {
    const f = fixture()
    f.manager.getCatalog.mockResolvedValueOnce(Array.from({ length: 20 }, (_, i) => ({ ...item, name: `item-${i}`, source: `npm:item-${i}`, description: '图'.repeat(8000) })))
    const page = await f.call('catalog', catalog)
    expect(page.total).toBe(20)
    expect(page.items).toHaveLength(8)
    expect(Buffer.byteLength(JSON.stringify(page))).toBeLessThan(28 * 1024)
    expect(page.items[0].source).toBe('npm:item-0')
  })

  it.each([
    ['snapshot', { extra: true }], ['catalog', { ...catalog, limit: 9 }],
    ['apply', { ticket: 't', confirmed: false }], ['prepare', { action: 'install', source: 'npm:x', cwd: '/project' }]
  ])('rejects invalid %s input before service dispatch', (operation, input) => {
    expect(() => parseNativePluginInput(operation as any, input)).toThrow('plugins.invalid-input')
  })
})
