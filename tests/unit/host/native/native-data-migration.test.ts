import { describe, expect, it, vi } from 'vitest'
import { createHash } from 'node:crypto'
import { createNativeDataMigration, type NativeDataMigrationPorts } from '../../../../src/host/native/migration/data-migration'
import type { MigrationConfigFile, MigrationExportIntent, MigrationImportIntent } from '../../../../src/shared/native-data-migration'
import { defaultDockLayout, normalizeDockLayout, leaf } from '../../../../src/shared/native-layout-migration'

/** Entirely in-memory IO. No real directories, profiles, CLI, SDK, network, or timer. */
function fixture() {
  type Node = { ino: bigint; data: Buffer; directory: boolean; links: bigint; modified: bigint }
  const nodes = new Map<string, Node>()
  let sequence = 1n
  const calls: string[] = []
  const acquired: string[] = []
  const released: string[] = []
  let failLink = ''
  let closeFailure = ''
  let syncGate: Promise<void> | undefined
  const put = (path: string, raw = '', directory = false) => {
    nodes.set(path, { ino: sequence++, data: Buffer.from(raw), directory, links: 1n, modified: sequence++ })
  }
  const error = (code: string) => Object.assign(new Error(code), { code })
  const get = (path: string) => { const node = nodes.get(path); if (!node) throw error('ENOENT'); return node }
  const stat = (node: Node) => ({ dev: 1n, ino: node.ino, size: BigInt(node.data.length), mtimeNs: node.modified, ctimeNs: node.modified,
    nlink: node.links, isFile: () => !node.directory, isDirectory: () => node.directory, isSymbolicLink: () => false })
  for (const path of ['/source', '/exports', '/targets']) put(path, '', true)
  put('/source/pion-theme.json', '"division-dark"\n')
  const io = {
    realpath: vi.fn(async (path: string) => { get(path); return path }),
    async lstat(path: string) { return stat(get(path)) },
    async readdir(path: string) { get(path); return [...nodes.keys()].filter((key) => key.startsWith(path + '/') && !key.slice(path.length + 1).includes('/')).map((key) => key.slice(path.length + 1)) },
    async mkdir(path: string) { if (nodes.has(path)) throw error('EEXIST'); put(path, '', true) },
    async link(source: string, target: string) {
      calls.push(`link:${target}`)
      if (target.endsWith(failLink) && failLink) throw error('EIO')
      if (nodes.has(target)) throw error('EEXIST')
      const node = get(source); node.links++; nodes.set(target, node)
    },
    async unlink(path: string) { const node = get(path); node.links--; nodes.delete(path) },
    async open(path: string, flags: number) {
      calls.push(`open:${path}`)
      // O_CREAT/O_EXCL are stable Node platform constants in production; use the actual constant values in this mock.
      const { constants } = await import('node:fs')
      if (flags & constants.O_CREAT) {
        if (nodes.has(path) && (flags & constants.O_EXCL)) throw error('EEXIST')
        if (!nodes.has(path)) put(path)
      }
      const node = get(path)
      return {
        async stat() { return stat(node) },
        async readFile() { return Buffer.from(node.data) },
        async writeFile(raw: string) { node.data = Buffer.from(raw); node.modified = sequence++ },
        async sync() { calls.push(`sync:${path}`); if (syncGate && path.includes('.tmp-')) await syncGate },
        async close() { calls.push(`close:${path}`); if (closeFailure && path.includes(closeFailure)) throw error('CLOSE_UNKNOWN') }
      }
    }
  }
  const acquireProfile: NativeDataMigrationPorts['acquireProfile'] = async (root) => {
    if (nodes.has(root + '/.pion-profile-writer.lock')) throw error('EEXIST')
    acquired.push(root)
    put(root + '/.pion-profile-writer.lock', 'owned')
    return { userData: root, async assertOwned() {}, async release(after) { await after(); released.push(root); nodes.delete(root + '/.pion-profile-writer.lock') } }
  }
  // The fixture implements only the filesystem calls and overloads migration uses.
  const ports = { io: io as unknown as NonNullable<NativeDataMigrationPorts['io']>, acquireProfile }
  return { nodes, calls, acquired, released, put, ports, realpath: io.realpath,
    failLink: (suffix: string) => { failLink = suffix }, failClose: (part: string) => { closeFailure = part },
    gateSync: (gate: Promise<void>) => { syncGate = gate } }
}
const exporting: MigrationExportIntent = { operation: 'export', requestId: 'export_1', sourceProfile: '/source', bundlePath: '/exports/bundle.json', files: ['pion-theme.json'] }
const importing: MigrationImportIntent = { operation: 'import', requestId: 'import_1', sourceProfile: '/source', bundlePath: '/exports/bundle.json', targetProfile: '/targets/native' }

describe('offline data migration foundation (pure mock)', () => {
  it('continues independent domains after one publication failure without replaying writes', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    f.put('/source/pion-questions.json', '{"timeoutMinutes":10,"future":"preserved"}\n')
    await tool.exportData({ ...exporting, files: ['pion-theme.json', 'pion-questions.json'] })
    f.failLink('pion-theme.json')
    const result = await tool.importData(importing)
    expect(result.receipts.find(receipt => receipt.domain === 'pion-theme.json')?.status).toBe('failed')
    expect(result.receipts.find(receipt => receipt.domain === 'pion-questions.json')?.status).toBe('published')
    expect(f.calls.filter(call => call === 'link:/targets/native/pion-theme.json')).toHaveLength(1)
    expect(f.nodes.get('/targets/native/pion-questions.json')?.data.toString()).toBe('{"timeoutMinutes":10,"future":"preserved"}\n')
  })
  it('defaults to every lightweight owner validator and publishes original unknown fields', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    const files: Array<[MigrationConfigFile, unknown]> = [
      ['pion-settings.json', { usageBillingStartDay: 31, sessionModels: { '/exact': { provider: 'p', modelId: 'm', future: true } }, future: true }],
      ['projects.json', { projects: [{ cwd: '/exact', name: 'project', addedAt: 1, lastUsedAt: 2, future: true }], future: true }],
      ['pion-capabilities.json', { version: 1, revision: 7, defaults: { tool: 'inherit', mcp: false, skill: true, extension: true, future: 9 }, overrides: {}, future: true }],
      ['pion-provider-visibility.json', { version: 1, disabledProviderIds: ['openai-codex'], future: true }],
      ['pion-tool-permissions.json', { version: 1, projects: { '/exact': { read: 'allow', write: 'ask', shell: 'deny', network: 'ask', external: 'deny', future: true } }, future: true }]
    ]
    for (const [name, value] of files) f.put('/source/' + name, JSON.stringify(value) + '\n')
    await tool.exportData({ ...exporting, files: files.map(([name]) => name) })
    const result = await tool.importData(importing)
    expect(result.error).toBeUndefined()
    for (const [name] of files) expect(f.nodes.get('/targets/native/' + name)!.data).toEqual(f.nodes.get('/source/' + name)!.data)
  })

  it.each<[MigrationConfigFile, unknown]>([
    ['pion-settings.json', { usageBillingStartDay: 32 }],
    ['projects.json', { projects: [{ cwd: '/exact', name: 'p', addedAt: 'bad', lastUsedAt: 2 }] }],
    ['pion-capabilities.json', { version: 1, revision: 0, defaults: { tool: 'yes', mcp: false, skill: false, extension: false }, overrides: {} }],
    ['pion-provider-visibility.json', { version: 1, disabledProviderIds: [7] }],
    ['pion-tool-permissions.json', { version: 1, projects: { '/exact': { read: 'allow' } } }],
    ['pion-usage-ledger.json', { data: { version: 1, revision: 0, collectedAt: 0, sessions: [{ id: 'bad' }] }, checksum: 'legacy' }]
  ])('preflights known malformed %s before target creation or capture', async (name, value) => {
    const f = fixture()
    let captures = 0
    const tool = createNativeDataMigration({ ...f.ports, captureUsage: async (sourceProfile) => { captures++; return { sourceProfile, captured: true } } })
    const raw = JSON.stringify(value)
    f.put('/source/' + name, raw)
    f.put('/exports/bundle.json', JSON.stringify({ format: 'pion-offline-data', version: 1, sourceProfile: '/source', requestId: 'export_1',
      usage: name === 'pion-usage-ledger.json' ? 'captured' : 'excluded', files: [{ name, raw, sha256: createHash('sha256').update(raw).digest('hex') }] }))
    await expect(tool.importData(importing)).rejects.toThrow()
    expect(captures).toBe(0)
    expect(f.nodes.has('/targets/native')).toBe(false)
    expect(f.calls.some((call) => call.startsWith('link:'))).toBe(false)
  })

  it('rejects unknown domain versions and invalid layout ratios without rewriting source', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    f.put('/source/pion-settings.json', '{"version":9,"usageBillingStartDay":2}')
    await expect(tool.exportData({ ...exporting, files: ['pion-settings.json'] })).rejects.toThrow('Unsupported schema version')
    const layout = defaultDockLayout()
    expect(normalizeDockLayout(layout)).toEqual(layout)
    if (layout.root.type === 'split') layout.root.ratio = 0.001
    expect(() => normalizeDockLayout(layout)).toThrow()
    expect(normalizeDockLayout({ version: 1, slots: { projects: 'left', chat: 'center', review: 'right', terminal: 'bottom' } }).version).toBe(3)
    expect(f.nodes.has('/exports/bundle.json')).toBe(false)
  })
  it('exports and imports independently receipted files, backup and read-only reconciliation', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    await expect(tool.exportData(exporting)).resolves.toMatchObject({ usageExcluded: true })
    const source = Buffer.from(f.nodes.get('/source/pion-theme.json')!.data)
    const result = await tool.importData(importing)
    expect(result.error).toBeUndefined()
    expect(result.receipts.every((item) => item.status === 'published')).toBe(true)
    expect(f.nodes.get('/source/pion-theme.json')!.data).toEqual(source)
    expect(f.nodes.get('/targets/native/pion-theme.json')!.data).toEqual(source)
    const before = f.calls.filter((call) => call.startsWith('link:')).length
    const inspection = await tool.inspect({ ...importing, operation: 'reconcile' })
    expect(result.resourceState).toBe('closed')
    expect(inspection.manifest.resourceState).toBe('unknown')
    expect(inspection.observations.every((item) => item.observed === 'published')).toBe(true)
    expect(f.calls.filter((call) => call.startsWith('link:'))).toHaveLength(before)
    await tool.drain()
  })

  it('preserves original JSON bytes and unknown fields even when validator returns a projection', async () => {
    const f = fixture()
    const raw = '{"timeoutMinutes":10,"future":{"checksum":"old","value":7}}\n'
    f.put('/source/pion-questions.json', raw)
    const tool = createNativeDataMigration(f.ports)
    await tool.exportData({ ...exporting, files: ['pion-questions.json'] })
    await tool.importData(importing)
    expect(f.nodes.get('/targets/native/pion-questions.json')!.data.toString()).toBe(raw)
  })

  it('ignores unrelated lock/tmp names while preserving explicit selections and new targets', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    f.put('/source/unknown.lock', 'other')
    f.put('/source/clock-notes.tmp-draft', 'notes')
    await tool.exportData({ ...exporting, bundlePath: '/exports/with-unrelated-files.json' })
    expect(f.nodes.get('/source/unknown.lock')!.data.toString()).toBe('other')
    expect(f.calls.some(call => call === 'open:/source/unknown.lock')).toBe(false)
    await expect(tool.exportData({ ...exporting, files: ['auth.json' as never] })).rejects.toThrow('selection')
    await expect(tool.exportData({ ...exporting, bundlePath: '/source/export.json' })).rejects.toThrow('overlap')
    f.realpath.mockResolvedValueOnce('/aliased')
    await expect(tool.exportData(exporting)).rejects.toThrow('Symlink')
    await tool.exportData(exporting)
    f.put('/targets/native', '', true)
    await expect(tool.importData(importing)).rejects.toThrow('existing target preserved')
    expect(f.nodes.has('/targets/native/pion-theme.json')).toBe(false)
  })

  it('preflights the complete bundle before creating target and rejects changed source', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    await tool.exportData(exporting)
    f.put('/source/pion-theme.json', '"plain-light"')
    await expect(tool.importData(importing)).rejects.toThrow('Source differs')
    expect(f.nodes.has('/targets/native')).toBe(false)
    expect(f.released).toEqual(['/source', '/source'])
  })

  it('retains published backup, failed domain and source after a mid-import failure', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    await tool.exportData(exporting)
    f.failLink('/pion-theme.json')
    const result = await tool.importData(importing)
    expect(result.receipts.map((item) => item.status)).toEqual(['published', 'failed'])
    expect(f.nodes.has('/targets/native/.pion-migration-source-bundle.json')).toBe(true)
    expect(f.nodes.has('/source/pion-theme.json')).toBe(true)
    expect(result.error).toBeDefined()
    await expect(tool.importData(importing)).rejects.toThrow('existing target preserved') // no implicit retry/merge
  })

  it('blocks usage without a positive capture port; never copies ledger by a bundle claim alone', async () => {
    const f = fixture()
    f.put('/source/pion-usage-ledger.json', '{"data":{"version":1,"revision":0,"collectedAt":0,"sessions":[]},"future":true}')
    const tool = createNativeDataMigration(f.ports)
    await expect(tool.exportData({ ...exporting, files: ['pion-usage-ledger.json'] })).rejects.toThrow('usageExcluded/blocked')
    expect(f.nodes.has('/exports/bundle.json')).toBe(false)
  })

  it('keeps capture promise and source admission until actual settlement', async () => {
    const f = fixture()
    f.put('/source/pion-usage-ledger.json', '{"data":{"version":1,"revision":0,"collectedAt":0,"sessions":[]},"checksum":"legacy","lineage":{"all":[1,2]},"unknown":true}')
    let resolveCapture!: () => void
    const captureGate = new Promise<void>((resolve) => { resolveCapture = resolve })
    let started!: () => void
    const ready = new Promise<void>((resolve) => { started = resolve })
    const tool = createNativeDataMigration({ ...f.ports, captureUsage: async (sourceProfile) => {
      started(); await captureGate; return { sourceProfile, captured: true }
    } })
    const work = tool.exportData({ ...exporting, files: ['pion-usage-ledger.json'] })
    await ready
    expect(f.released).toEqual([])
    await expect(tool.exportData(exporting)).rejects.toThrow('busy')
    resolveCapture(); await work
    expect(f.released).toEqual(['/source'])
    const bundle = JSON.parse(f.nodes.get('/exports/bundle.json')!.data.toString())
    expect(bundle.files[0].raw).toContain('"checksum":"legacy"')
    expect(bundle.files[0].raw).toContain('"unknown":true')
  })

  it('keeps a blocked write on its original owner through drain', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    let finish!: () => void
    f.gateSync(new Promise<void>(resolve => { finish = resolve }))
    const work = tool.exportData(exporting)
    await vi.waitFor(() => expect(f.calls.some(call => call.startsWith('sync:') && call.includes('.tmp-'))).toBe(true))
    let drained = false
    const drain = tool.drain().then(() => { drained = true })
    await expect(tool.exportData(exporting)).rejects.toThrow('busy')
    expect(f.released).toEqual([])
    expect(drained).toBe(false)
    finish()
    await work
    await drain
    expect(f.released).toEqual(['/source'])
  })

  it('keeps a reviewed content selection independent of preview directory IDs', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    await tool.exportData(exporting)
    const plan = await tool.planImport(importing)
    f.put('/source', '', true)
    f.put('/targets', '', true)
    const result = await tool.executeImport(importing, plan.planSha256)
    expect(result.error).toBeUndefined()
    expect(result.sourcePreserved).toBe(true)
  })

  it('reports settled close failure locally and admits a later explicit operation', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    f.failClose('/source/pion-theme.json')
    await expect(tool.exportData(exporting)).rejects.toThrow('closure failed')
    expect(f.released).toEqual(['/source'])
    expect(f.nodes.has('/source/.pion-profile-writer.lock')).toBe(false)
    expect(f.calls.filter((call) => call === 'close:/source/pion-theme.json')).toHaveLength(1)
    f.failClose('')
    await tool.exportData(exporting)
    await tool.drain()
  })

  it('binds the pure legacy converter and preserves source tree/origin separately from v3', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    const tree = { version: 2, root: { type: 'split', axis: 'x', ratio: 0.2, first: leaf('projects'),
      second: { type: 'split', axis: 'y', ratio: 0.6,
        first: { type: 'split', axis: 'x', ratio: 0.7, first: leaf('chat'), second: { type: 'panel', panel: 'browser' } },
        second: { type: 'split', axis: 'x', ratio: 0.5, first: leaf('review'), second: leaf('terminal') } } } }
    const rendererSnapshot = { version: 1 as const, origin: 'file://explicit-old-origin', entries: [
      { key: 'pion:dock-layout-v2', version: 2, kind: 'layout' as const, value: JSON.stringify(tree) }
    ] }
    await tool.exportData({ ...exporting, rendererSnapshot })
    await tool.importData(importing)
    const imported = JSON.parse(f.nodes.get('/targets/native/pion-renderer-import-v1.json')!.data.toString())
    expect(imported.sourceSnapshot).toEqual(rendererSnapshot)
    expect(imported.layouts[0].value).toEqual(normalizeDockLayout(tree))
    expect(JSON.stringify(imported.layouts)).not.toContain('browser')
    expect(imported.sourceSnapshot.entries[0].value).toContain('browser')
  })

  it('publishes native display and mapped end-reading in the same receipted transaction and inspect allowlist', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    const rendererSnapshot = { version: 1 as const, origin: 'file://explicit-old-origin', future: { untouched: true }, entries: [
      { key: 'pion:theme', version: 1, kind: 'display' as const, value: 'division-dark' },
      { key: 'pion:conversation-reading-v1:' + JSON.stringify(['/exact/cwd', '/exact/session']), version: 1, kind: 'reading' as const,
        value: JSON.stringify({ version: 1, end: true, offset: 0 }) }
    ] }
    await tool.exportData({ ...exporting, rendererSnapshot })
    const result = await tool.importData(importing)
    expect(result.error).toBeUndefined()
    expect(result.receipts.filter(item => item.domain.startsWith('pion-native-')).map(item => [item.domain, item.status])).toEqual([
      ['pion-native-display.json', 'published'], ['pion-native-reading.json', 'published']
    ])
    const display = JSON.parse(f.nodes.get('/targets/native/pion-native-display.json')!.data.toString())
    expect(display).toMatchObject({ version: 1, themeId: 'division-dark', legacyOrigin: rendererSnapshot.origin, sourceSnapshot: rendererSnapshot })
    expect(JSON.parse(f.nodes.get('/targets/native/pion-native-reading.json')!.data.toString())).toEqual({ version: 1,
      records: [{ cwd: '/exact/cwd', sessionPath: '/exact/session', position: { follow: true, entryId: null, offset: 0 } }] })
    expect((await tool.inspect({ ...importing, operation: 'inspect' })).observations.every(item => item.observed === 'published')).toBe(true)
  })

  it('preserves non-end reference metadata in the native reading file and source snapshot', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    const rendererSnapshot = { version: 1 as const, origin: 'file://old', entries: [
      { key: 'pion:conversation-reading-v1:' + JSON.stringify(['/cwd', '/session']), version: 1, kind: 'reading' as const,
        value: JSON.stringify({ version: 1, end: false, entryId: 'real-entry', offset: -42.5 }) }
    ] }
    await tool.exportData({ ...exporting, rendererSnapshot })
    await tool.importData(importing)
    expect(JSON.parse(f.nodes.get('/targets/native/pion-native-reading.json')!.data.toString())).toEqual({ version: 1,
      records: [{ cwd: '/cwd', sessionPath: '/session', position: {
        follow: false, entryId: 'real-entry', offset: -42.5, reference: 'legacy-user-anchor-v1'
      } }] })
    const display = JSON.parse(f.nodes.get('/targets/native/pion-native-display.json')!.data.toString())
    expect(display.sourceSnapshot).toEqual(rendererSnapshot)
    expect(display.unsupported).not.toContain('legacy-reading-reference')
  })

  it('completes projection preflight before target mkdir or any publication, including late invalid metadata', async () => {
    for (const entry of [
      { key: 'pion:theme', version: 1, kind: 'display' as const, value: 'foreign-theme' },
      { key: 'pion:conversation-reading-v1:' + JSON.stringify(['/cwd', '/session']), version: 1, kind: 'reading' as const,
        value: JSON.stringify({ version: 1, end: false, offset: -1 }) }
    ]) {
      const f = fixture(), tool = createNativeDataMigration(f.ports)
      const rendererSnapshot = { version: 1 as const, origin: 'file://old', entries: [entry] }
      await tool.exportData({ ...exporting, rendererSnapshot })
      const links = f.calls.filter(call => call.startsWith('link:')).length
      await expect(tool.importData(importing)).rejects.toThrow()
      expect(f.nodes.has('/targets/native')).toBe(false)
      expect(f.calls.filter(call => call.startsWith('link:'))).toHaveLength(links)
      expect(f.nodes.get('/source/pion-theme.json')!.data.toString()).toBe('"division-dark"\n')
    }
  })

  it('preflights an injected converter failure before target creation', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    await tool.exportData({ ...exporting, rendererSnapshot: { version: 1, origin: 'file://old', entries: [
      { key: 'pion:dock-layout-v3', kind: 'layout', version: 3, value: JSON.stringify(defaultDockLayout()) }
    ] } })
    let calls = 0
    const importingTool = createNativeDataMigration({ ...f.ports, convertLayout: value => {
      if (++calls > 1) throw new Error('late conversion failure')
      return normalizeDockLayout(value)
    } })
    await expect(importingTool.importData(importing)).rejects.toThrow('late conversion failure')
    expect(f.nodes.has('/targets/native')).toBe(false)
  })

  it('keeps a fully published domain when only its separate receipt publication fails', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    await tool.exportData(exporting)
    f.failLink('/.pion-migration-receipt-1.json')
    const result = await tool.importData(importing)
    expect(result.receipts[1]).toMatchObject({ status: 'published', publication: {
      link: 'confirmed', targetVerified: true, directorySynced: true, fileClosed: true
    } })
    expect(result.error).toBeDefined()
    const inspection = await tool.inspect({ ...importing, operation: 'inspect' })
    expect(inspection.observations[1]).toMatchObject({ recorded: 'published', observed: 'unknown' })
  })

  it('retains partial linked/synced facts without poisoning unrelated later work', async () => {
    const f = fixture(), tool = createNativeDataMigration(f.ports)
    await tool.exportData(exporting)
    f.failClose('pion-theme.json.tmp-')
    const result = await tool.importData(importing)
    expect(result).toMatchObject({ resourceState: 'unknown' })
    expect(result.receipts[1]).toMatchObject({ status: 'unknown', publication: {
      link: 'confirmed', targetVerified: true, directorySynced: true, fileClosed: false
    } })
    expect(f.calls.filter((call) => call.startsWith('close:') && call.includes('pion-theme.json.tmp-'))).toHaveLength(1)
    expect(f.nodes.has('/source/.pion-profile-writer.lock')).toBe(false)
    expect(f.nodes.has('/targets/native/.pion-profile-writer.lock')).toBe(false)
    f.failClose('')
    await expect(tool.exportData({ ...exporting, bundlePath: '/exports/after-close-error.json' })).resolves.toMatchObject({ usageExcluded: true })
  })
})
