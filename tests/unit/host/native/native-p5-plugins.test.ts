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
const catalog = { refresh: true, offset: 0, limit: 8, query: '', filter: 'all', snapshotId: null }

describe('native P5 plugin domain', () => {
  it('pages a filtered catalog and drops installed matches on a failed installed refresh', async () => {
    const f = fixture()
    f.manager.getCatalog.mockResolvedValue([item, { ...item, name: 'Second', source: 'npm:second' }])
    const first = await f.call('catalog', { ...catalog, query: 'PLAIN', limit: 1 })
    const local = { ...catalog, refresh: false, snapshotId: first.snapshotId, limit: 1 }
    const next = await f.call('catalog', { ...local, query: 'plain', offset: 1 })
    expect(next.items.map((i: typeof item) => i.source)).toEqual(['npm:second'])
    expect((await f.call('catalog', { ...local, query: 'Second' })).total).toBe(1)
    await f.call('installed', { offset: 0, limit: 8 })
    const filter = { ...catalog, refresh: false, filter: 'installed' }
    const installed = await f.call('catalog', filter)
    expect(installed.total).toBe(1)
    f.manager.getInstalled.mockRejectedValueOnce(new Error('read failed'))
    await f.call('installed', { offset: 0, limit: 8 })
    expect((await f.call('catalog', { ...filter, snapshotId: installed.snapshotId })).total).toBe(0)
    expect(f.manager.getCatalog).toHaveBeenCalledTimes(1)
  })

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
    expect(f.manager.getCatalog).toHaveBeenCalledTimes(2)
  })

  it('uses one explicit installation intent and strips raw mutation output', async () => {
    const f = fixture()
    const result = await f.call('prepare', { action: 'install', source: 'npm:fixture' })
    expect(result).toMatchObject({ kind: 'mutation', state: 'succeeded' })
    expect(JSON.stringify(result)).not.toContain('SECRET')
    expect(f.resourcesChanged).toHaveBeenCalledOnce()
    expect(await f.call('operation', { operationId: result.operationId })).toEqual(result)
    await expect(f.call('apply', { ticket: 'obsolete-ticket', confirmed: true })).rejects.toThrow('invalid-ticket')
    expect(f.manager.install).toHaveBeenCalledOnce()
  })

  it('retires catalog snapshot identities after a real mutation and successful installed reread', async () => {
    const f = fixture()
    const page = await f.call('catalog', catalog)
    await f.call('prepare', { action: 'uninstall', source: 'npm:fixture' })
    await expect(f.call('open', { snapshotId: page.snapshotId, source: item.source, kind: 'package' })).rejects.toThrow('stale-snapshot')
    expect((await f.call('snapshot', {})).installedState.state).toBe('ready')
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

  it('ends a returned mutation failure locally and allows another explicit change', async () => {
    const f = fixture()
    f.manager.install.mockImplementationOnce(async (_source, guard) => {
      guard?.()
      throw Object.assign(new Error('SECRET package log'), { closeUnknown: true })
    })
    const result = await f.call('prepare', { action: 'install', source: item.source })
    expect(result).toMatchObject({ state: 'failed', warning: 'plugins.mutation-failed' })
    expect(JSON.stringify(result)).not.toContain('SECRET')
    await f.call('installed', { offset: 0, limit: 8 })
    expect(await f.call('snapshot', {})).toMatchObject({ mutationState: 'idle', mutationOperationId: result.operationId,
      available: { mutation: true } })
    expect(await f.call('operation', { operationId: result.operationId })).toEqual(result)
    expect(f.resourcesChanged).not.toHaveBeenCalled()
    expect(await f.call('prepare', { action: 'uninstall', source: item.source })).toMatchObject({ state: 'succeeded' })
    expect(f.manager.install).toHaveBeenCalledOnce()
    expect(f.manager.uninstall).toHaveBeenCalledOnce()
  })

  it('opens only exact host-owned catalog URLs', async () => {
    const f = fixture()
    const page = await f.call('catalog', catalog)
    await f.call('open', { snapshotId: page.snapshotId, source: item.source, kind: 'package' })
    expect(f.opener.mock.calls[0][0]).toBe(item.packageUrl)
    await expect(f.call('open', { snapshotId: page.snapshotId, source: 'npm:other', kind: 'package' })).rejects.toThrow('invalid-link')
  })

  it('retirement holds the original mutation Promise and preserves the completed fact', async () => {
    const f = fixture()
    let finish!: () => void
    let started!: () => void
    const ready = new Promise<void>(resolve => { started = resolve })
    f.manager.install.mockImplementationOnce(async (source, guard) => {
      guard?.(); started()
      await new Promise<void>(resolve => { finish = resolve })
      return { source, output: 'private' }
    })
    const pending = f.call('prepare', { action: 'install', source: item.source })
    await ready
    await expect(f.call('prepare', { action: 'uninstall', source: item.source })).rejects.toThrow('unavailable-or-busy')
    expect(await f.call('snapshot', {})).toMatchObject({ mutationState: 'pending' })
    f.retire()
    let stopped = false
    const shutdown = f.domain.shutdown!().then(() => { stopped = true })
    await Promise.resolve()
    expect(stopped).toBe(false)
    finish()
    expect(await pending).toMatchObject({ state: 'succeeded' })
    await shutdown
    expect(f.manager.install).toHaveBeenCalledOnce()
    expect(f.resourcesChanged).toHaveBeenCalledOnce()
  })

  it('keeps complete plugin metadata and the explicitly requested page', async () => {
    const f = fixture()
    f.manager.getCatalog.mockResolvedValueOnce(Array.from({ length: 20 }, (_, i) => ({ ...item, name: `item-${i}`, source: `npm:item-${i}`, description: '图'.repeat(8000) })))
    const page = await f.call('catalog', catalog)
    expect(page.total).toBe(20)
    expect(page.items).toHaveLength(8)
    expect(page.items[0].description).toBe('图'.repeat(8000))
    expect(page.items[0].source).toBe('npm:item-0')
  })

  it('extra request fields do not change the global package scope or manager arguments', async () => {
    const f = fixture()
    const snapshot = await f.call('snapshot', { extra: true })
    expect(snapshot).not.toHaveProperty('extra')
    expect(f.getScope).not.toHaveBeenCalled()
    await f.call('prepare', { action: 'install', source: item.source, cwd: '/project' })
    expect(f.manager.install).toHaveBeenCalledWith(item.source, expect.any(Function))
    expect(f.getScope).toHaveBeenCalledWith()
  })

  it.each([
    ['snapshot', null], ['catalog', { ...catalog, limit: 0 }],
    ['apply', { ticket: 't', confirmed: false }], ['prepare', { action: 'install', cwd: '/project' }]
  ])('rejects invalid %s input before service dispatch', (operation, input) => {
    expect(() => parseNativePluginInput(operation as any, input)).toThrow('plugins.invalid-input')
  })
})
