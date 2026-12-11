import { describe, expect, it, vi } from 'vitest'
import { createNativeP5PluginsDomain } from '../../../../src/host/native/business/plugins'
import type { PluginMutationGuard } from '../../../../src/main/plugin-manager'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

const row = { name: 'fixture', source: 'npm:fixture', description: 'fixture', type: 'extension', packageUrl: 'https://pi.dev/packages/fixture' }
const query = { refresh: false, offset: 0, limit: 8, query: '', filter: 'all', snapshotId: null }
function fixture(cached = false) {
  let intent = 0
  const manager = {
    getCachedCatalog: vi.fn(() => cached ? { items: [row], stale: true } : null),
    getCatalog: vi.fn(async () => [row]), getInstalled: vi.fn(async () => ['npm:fixture']),
    install: vi.fn(async (_source: string, guard?: PluginMutationGuard) => { guard?.('dispatch'); return { source: _source, output: '' } }),
    uninstall: vi.fn(async (_source: string, guard?: PluginMutationGuard) => { guard?.('dispatch'); return { source: _source, output: '' } })
  }
  const domain = createNativeP5PluginsDomain({ manager, scope: { kind: 'agent-user', id: 'fixture', label: 'Fixture' }, mutationAvailable: true, ownerGuard() {} })
  const call = (operation: string, input: unknown) => {
    const context: NativeBusinessContext = { target: null, ownerId: 1, intentRevision: ++intent, assertCurrent() {} }
    return domain.execute(operation, domain.parse(operation, input), context) as Promise<any>
  }
  return { manager, call }
}

describe('plugin local page admission', () => {
  it('empty cache reads never call the network-capable catalog getter or mutations', async () => {
    const { manager, call } = fixture()
    await call('snapshot', {})
    await call('installed', { offset: 0, limit: 8, snapshotId: null })
    const result = await call('catalog', query)
    expect(result).toMatchObject({ kind: 'snapshot', catalogState: { state: 'unloaded' } })
    expect(manager.getCatalog).not.toHaveBeenCalled()
    expect(manager.install).not.toHaveBeenCalled()
    expect(manager.uninstall).not.toHaveBeenCalled()
    expect((await call('catalog', { ...query, refresh: true })).items).toHaveLength(1)
    expect(manager.getCatalog).toHaveBeenCalledExactlyOnceWith(true)
  })

  it('filters the existing manager cache by source and all eight categories without fetching', async () => {
    const { manager, call } = fixture(true)
    await call('installed', { offset: 0, limit: 8, snapshotId: null })
    for (const filter of ['all', 'extension', 'skill', 'theme', 'prompt', 'package', 'installed', 'not-installed']) {
      const page = await call('catalog', { ...query, filter, query: 'npm:fixture' })
      expect(page.items.length).toBe(['all', 'extension', 'installed'].includes(filter) ? 1 : 0)
    }
    expect(manager.getCatalog).not.toHaveBeenCalled()
  })

  it('keeps installed pagination frozen in either direction and rejects changed receipts', async () => {
    const { manager, call } = fixture()
    manager.getInstalled.mockResolvedValueOnce(Array.from({ length: 12 }, (_, i) => `npm:fixture-${i}`))
    const first = await call('installed', { offset: 0, limit: 8, snapshotId: null })
    const next = await call('installed', { offset: 8, limit: 8, snapshotId: first.snapshotId })
    expect(next.snapshotId).toBe(first.snapshotId)
    expect(next.items).toHaveLength(4)
    const previous = await call('installed', { offset: 0, limit: 8, snapshotId: first.snapshotId })
    expect(previous.snapshotId).toBe(first.snapshotId)
    expect(manager.getInstalled).toHaveBeenCalledOnce()
    await call('installed', { offset: 0, limit: 8, snapshotId: null })
    await expect(call('installed', { offset: 8, limit: 8, snapshotId: first.snapshotId })).rejects.toThrow('stale-snapshot')
    expect(manager.getInstalled).toHaveBeenCalledTimes(2)
  })

  it('successful mutation rereads only local installed config and retains failed-read data', async () => {
    const { manager, call } = fixture(true)
    await call('installed', { offset: 0, limit: 8, snapshotId: null })
    manager.getInstalled.mockRejectedValueOnce(new Error('private local read failure'))
    const confirmation = await call('prepare', { action: 'install', source: row.source })
    expect((await call('apply', { ticket: confirmation.ticket, confirmed: true })).state).toBe('succeeded')
    expect((await call('snapshot', {})).installedState).toMatchObject({ state: 'error', total: 1 })
    expect(manager.install).toHaveBeenCalledOnce()
    expect(manager.getInstalled).toHaveBeenCalledTimes(2)
    expect(manager.getCatalog).not.toHaveBeenCalled()
    await call('installed', { offset: 0, limit: 8, snapshotId: null })
    expect(manager.install).toHaveBeenCalledOnce()
  })
})
