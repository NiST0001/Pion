import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { ProviderVisibilityStore } from '../../../../src/main/provider-visibility'
import { createNativeModelCatalog, type NativeModelCatalogMetadata } from '../../../../src/host/native/business/model-catalog'
import { createNativeP4ModelsDomain, type NativeP4ModelsLease, type NativeP4ModelsPorts } from '../../../../src/host/native/business/models'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import type { NativeP4ModelOption, NativeP4ModelsSnapshot } from '../../../../src/shared/desktop-protocol/native-p4-models'
import { parseNativeP4ModelsArgs } from '../../../../src/shared/desktop-protocol/native-p4-models'
import { DEFAULT_SUBAGENT_SETTINGS, validateSubagentSettings } from '../../../../src/shared/subagents'

function harness() {
  let current = true
  const identity = { provider: 'provider-a', id: 'model-a', transport: 'sse' }
  const models: NativeP4ModelOption[] = [{ ...identity, reasoning: true }]
  const metadata = { models, selected: identity, thinkingLevels: ['off', 'high'], thinking: 'off' }
  const lease: NativeP4ModelsLease = {
    backendId: 'backend-a', assertCurrent: () => { if (!current) throw new Error('stale backend') },
    read: vi.fn().mockResolvedValue(metadata), setModel: vi.fn().mockResolvedValue(undefined), setThinking: vi.fn().mockResolvedValue(undefined)
  }
  const subagents = { get: vi.fn().mockResolvedValue({ ...DEFAULT_SUBAGENT_SETTINGS }) }
  const ports: NativeP4ModelsPorts = {
    captureExisting: vi.fn().mockReturnValue(lease),
    filterVisibleModels: vi.fn(async models => models),
    readProviders: vi.fn().mockResolvedValue([{ id: 'provider-a', name: 'Provider A', visible: true, configured: true, secret: 'SECRET' }]),
    readSubagentModels: vi.fn().mockResolvedValue([identity]),
    setProviderVisible: vi.fn().mockResolvedValue(undefined),
    subagents, setSubagentSettings: vi.fn(async (patch, guard) => {
      const current = await subagents.get(); guard(); return validateSubagentSettings({ ...current, ...patch })
    })
  }
  const ctx: NativeBusinessContext = { target: { cwd: '/a', sessionPath: '/a/session.jsonl', sessionId: 's-a', selectionRevision: 1 }, ownerId: 7, intentRevision: 1,
    assertCurrent() { if (!current) throw new Error('stale owner') } }
  const domain = createNativeP4ModelsDomain(ports)
  return { domain, ports, lease, ctx, identity, metadata, retireScope() { current = false }, run: (op: string, args: unknown = {}) => Promise.resolve(domain.execute(op, args, ctx)) }
}
describe('native P4 models explicit existing-service domain', () => {
  it('keeps a displayed provider toggle alive across a conversation picker refresh', async () => {
    const h = harness()
    const settings = { ...h.ctx, target: null }
    let visible = true
    h.ports.setProviderVisible = vi.fn(async (_, value, guard) => { guard(); visible = value })
    h.ports.filterVisibleModels = async models => models.filter(m => m.provider !== h.identity.provider || visible)
    const grid = await h.domain.execute('snapshot', {}, settings) as NativeP4ModelsSnapshot
    await h.run('snapshot')
    const changed = await h.domain.execute('setProviderVisible', {
      provider: h.identity.provider, visible: false, snapshotId: grid.pagination.snapshotId,
      providerOffset: grid.providers.findIndex(row => row.id === h.identity.provider)
    }, settings) as NativeP4ModelsSnapshot
    expect(changed.providers.find(row => row.id === h.identity.provider)?.visible).toBe(false)
    const picker = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(picker.models.find(row => row.provider === h.identity.provider)?.visible).toBe(false)
  })
  it('adds public provider config through the injected Bridge port without auth or a runtime', async () => {
    const h = harness()
    const input = { providerId: 'my-provider', baseUrl: 'https://example.test/v1', api: 'openai-responses', modelIds: ['family/model'], contextWindow: 128000, maxTokens: 8192, reasoning: true, imageInput: true, authHeader: true }
    h.ports.addProvider = vi.fn(async (_input, guard) => { guard() })
    const snapshot = await h.domain.execute('addProvider', input, { ...h.ctx, target: null }) as NativeP4ModelsSnapshot
    expect(h.ports.addProvider).toHaveBeenCalledExactlyOnceWith(input, expect.any(Function))
    expect(snapshot.pagination).toMatchObject({ providerOffset: 0, modelOffset: 0 })
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
    expect(parseNativeP4ModelsArgs('addProvider', { ...input, apiKey: 'SECRET' })).toEqual(input)
    await expect(h.run('addProvider', input)).rejects.toThrow('Global provider configuration scope')
    vi.mocked(h.ports.addProvider).mockRejectedValueOnce(new Error('ordinary failure'))
    await expect(h.domain.execute('addProvider', input, { ...h.ctx, target: null })).rejects.toThrow('ordinary failure')
    await expect(h.domain.execute('addProvider', input, { ...h.ctx, target: null })).resolves.toMatchObject({ availability: 'unavailable' })
  })
  it('keeps primary choices usable through optional catalog/provider/subagent read failures', async () => {
    const h = harness()
    h.ports.readCatalog = vi.fn().mockRejectedValue(new Error('catalog unavailable'))
    vi.mocked(h.ports.readProviders).mockRejectedValue(new Error('visibility unavailable'))
    vi.mocked(h.ports.subagents.get).mockRejectedValue(new Error('subagents unavailable'))
    vi.mocked(h.ports.readSubagentModels).mockRejectedValue(new Error('subagent catalog unavailable'))
    h.metadata.selected = { ...h.identity, id: 'retired' }
    const snapshot = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(snapshot).toMatchObject({ availability: 'available', models: h.metadata.models,
      selected: h.metadata.selected, catalogAvailability: 'unavailable', providersAvailability: 'unavailable',
      subagentModelsAvailability: 'unavailable', subagents: null })
    vi.mocked(h.lease.setModel).mockImplementationOnce(async choice => { h.metadata.selected = choice })
    const applied = await h.run('setModel', { backendId: h.lease.backendId, ...h.identity }) as NativeP4ModelsSnapshot
    expect(applied.selected).toEqual(h.identity)
    expect(h.lease.setModel).toHaveBeenCalledExactlyOnceWith(h.identity)
    const error = new Error('SDK model unavailable')
    vi.mocked(h.lease.setModel).mockRejectedValueOnce(error)
    await expect(h.run('setModel', { backendId: h.lease.backendId, ...h.identity, id: 'retired' })).rejects.toBe(error)
    expect(h.lease.setModel).toHaveBeenLastCalledWith({ ...h.identity, id: 'retired' })
    expect(h.lease.read).toHaveBeenCalledTimes(2) // Initial snapshot and successful setter only.
  })
  it.each(['catalog', 'runtime'] as const)('saves exact defaults from the healthy source when %s metadata fails', async failed => {
    const h = harness()
    const model = { provider: 'provider-a', id: 'model-a' }
    const catalogModel = { ...model, name: 'Model A', transport: 'sse', api: 'sse', reasoning: true,
      contextWindow: 32000, maxTokens: 4096, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } }
    h.ports.readCatalog = vi.fn().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json',
      providers: [{ id: model.provider, name: 'Provider A', configured: 'unknown' }], models: [catalogModel] })
    if (failed === 'catalog') vi.mocked(h.ports.readCatalog).mockRejectedValue(new Error('optional catalog failure'))
    else vi.mocked(h.ports.readSubagentModels).mockRejectedValue(new Error('optional runtime failure'))
    let settings = { ...DEFAULT_SUBAGENT_SETTINGS }
    vi.mocked(h.ports.subagents.get).mockImplementation(async () => settings)
    vi.mocked(h.ports.setSubagentSettings).mockImplementation(async (patch, guard) => {
      guard(); settings = validateSubagentSettings({ ...settings, ...patch }); return settings
    })
    const before = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(before.subagentModels).toContainEqual(model)
    const result = await h.run('setSubagentDefaults', { model, thinking: 'high' }) as NativeP4ModelsSnapshot
    expect(result.subagents).toEqual({ ...DEFAULT_SUBAGENT_SETTINGS, defaultModel: model, defaultThinkingLevel: 'high' })
    expect(h.ports.setSubagentSettings).toHaveBeenCalledTimes(1)
    await expect(h.run('setSubagentDefaults', { model: { ...model, provider: 'guessed' }, thinking: 'high' })).rejects.toThrow('unavailable')
    expect(h.ports.setSubagentSettings).toHaveBeenCalledTimes(1)
    expect(h.lease.setModel).not.toHaveBeenCalled()
  })
  it('retains a confirmed defaults receipt when optional refresh reads fail after saving', async () => {
    const h = harness()
    const model = { provider: h.identity.provider, id: h.identity.id }
    const receipt = validateSubagentSettings({ ...DEFAULT_SUBAGENT_SETTINGS, defaultModel: model, defaultThinkingLevel: 'high' })
    vi.mocked(h.ports.setSubagentSettings).mockImplementation(async (_patch, guard) => {
      guard()
      vi.mocked(h.ports.subagents.get).mockRejectedValue(new Error('refresh settings failed'))
      vi.mocked(h.ports.readSubagentModels).mockRejectedValue(new Error('refresh runtime failed'))
      return receipt
    })
    h.ports.readCatalog = vi.fn().mockRejectedValue(new Error('catalog failure'))
    const result = await h.run('setSubagentDefaults', { model, thinking: 'high' }) as NativeP4ModelsSnapshot
    expect(result.subagents).toEqual(receipt)
    expect(result.subagentModelsAvailability).toBe('unavailable')
    const page = await h.run('pageSnapshot', { snapshotId: result.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 0 }) as NativeP4ModelsSnapshot
    expect(page.subagents).toEqual(receipt)
    expect(h.ports.setSubagentSettings).toHaveBeenCalledTimes(1)
  })
  it('rejects unavailable defaults and leaves source validation to the actual Store merge', async () => {
    const h = harness()
    h.ports.readCatalog = vi.fn().mockRejectedValue(new Error('catalog failure'))
    vi.mocked(h.ports.readSubagentModels).mockRejectedValue(new Error('runtime failure'))
    await expect(h.run('setSubagentDefaults', { model: { provider: h.identity.provider, id: h.identity.id }, thinking: null })).rejects.toThrow('unavailable')
    vi.mocked(h.ports.readCatalog).mockClear()
    vi.mocked(h.ports.readSubagentModels).mockClear()
    vi.mocked(h.ports.subagents.get).mockRejectedValue(new Error('bad primary source'))
    await expect(h.run('setSubagentDefaults', { model: null, thinking: null })).rejects.toThrow('bad primary source')
    expect(h.ports.readCatalog).not.toHaveBeenCalled()
    expect(h.ports.readSubagentModels).not.toHaveBeenCalled()
    expect(h.ports.setSubagentSettings).toHaveBeenCalledOnce()
  })
  it('saves visibility directly through the Store without an availability preflight', async () => {
    const h = harness()
    h.ports.readCatalog = vi.fn().mockRejectedValue(new Error('catalog failure'))
    const providers = [{ id: 'provider-a', name: 'Provider A', visible: true, configured: true }]
    vi.mocked(h.ports.readProviders).mockImplementation(async () => providers)
    vi.mocked(h.ports.setProviderVisible).mockImplementation(async (provider, visible, guard) => {
      guard(); expect(provider).toBe('provider-a'); providers[0].visible = visible
      expect(h.ports.readCatalog).not.toHaveBeenCalled()
    })
    const result = await h.run('setProviderVisible', { provider: 'provider-a', visible: false }) as NativeP4ModelsSnapshot
    expect(result.providers).toEqual([{ ...providers[0], visible: false }])
    expect(result.catalogAvailability).toBe('unavailable')
    expect(h.ports.setProviderVisible).toHaveBeenCalledTimes(1)
    vi.mocked(h.ports.setProviderVisible).mockRejectedValueOnce(new Error('Store rejected'))
    await expect(h.run('setProviderVisible', { provider: 'guessed', visible: false })).rejects.toThrow('Store rejected')
    expect(h.ports.setProviderVisible).toHaveBeenCalledTimes(2)
  })
  it('projects provider directory rows independently from the old Composer display filter', async () => {
    const h = harness()
    const providers = [
      { id: 'provider-a', visible: true }, { id: 'provider-a', visible: false },
      { id: 'provider-b', visible: false }, { id: 'provider-b', visible: true }
    ].map(row => ({ ...row, name: row.id, configured: true }))
    vi.mocked(h.ports.readProviders).mockResolvedValue(providers)
    const visible = { ...h.identity, provider: 'Provider-a', reasoning: true }
    const duplicate = { ...visible, reasoning: false }
    const tail = { ...visible, provider: 'unlisted', transport: 'other' }
    h.metadata.models = [visible, { ...visible, provider: 'provider-a' }, duplicate,
      { ...visible, provider: 'provider-b' }, tail]
    h.ports.filterVisibleModels = vi.fn().mockResolvedValue([visible, duplicate, tail])
    const snapshot = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(h.ports.filterVisibleModels).toHaveBeenCalledWith(h.metadata.models)
    expect(snapshot.providers).toEqual(providers)
    const marked = h.metadata.models.map((model, i) => ({ ...model, visible: [0, 2, 4].includes(i) }))
    expect(snapshot.models).toEqual(marked)
    expect(snapshot.pagination.runtimeModelTotal).toBe(marked.length)
    expect(snapshot.selected).toEqual(h.identity)

    // A catalogue contributes all its rows in order; the first saved row
    // supplies visibility, including for appended saved-only providers.
    const listed = { id: 'provider-a', name: 'First', configured: 'unknown' as const }
    const second = { ...listed, name: 'Second' }
    h.ports.readCatalog = vi.fn().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json', providers: [listed, second], models: [] })
    const withCatalog = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(withCatalog.providers).toEqual([{ ...listed, visible: true }, { ...second, visible: true }, providers[2]])
    expect(withCatalog.models).toEqual(marked)
  })
  it('uses the existing profile store on the exact runtime tuples without restricting subagents or changing current state', async () => {
    const h = harness()
    const root = await mkdtemp(join(tmpdir(), 'pion-model-visibility-'))
    const visibility = new ProviderVisibilityStore(join(root, 'pion-provider-visibility.json'))
    try {
      const other = { ...h.identity, provider: 'provider-b', reasoning: true }
      h.metadata.models.push(other)
      h.ports.filterVisibleModels = models => visibility.filterModels(models)
      await visibility.setEnabled(h.identity.provider, false)
      const hidden = await h.run('snapshot')
      expect(hidden).toMatchObject({ models: [{ ...h.identity, visible: false }, { ...other, visible: true }], selected: h.identity, subagentModels: [
        { provider: h.identity.provider, id: h.identity.id }
      ] })
      await visibility.setEnabled(h.identity.provider, true)
      expect(await h.run('snapshot')).toMatchObject({ models: h.metadata.models.map(model => ({ ...model, visible: true })), selected: h.identity })
      expect(h.lease.setModel).not.toHaveBeenCalled()
    } finally {
      await visibility.shutdown()
      await rm(root, { recursive: true, force: true })
    }
  })
  it.each(['hidden', 'failed', 'malformed', 'missing'])('keeps exact command identity when visibility is %s', async visibility => {
    const h = harness()
    const choice = { ...h.identity, id: 'family/model' }
    const model = { ...choice, name: 'Real SDK name', reasoning: true }
    h.metadata.models.push(model)
    h.ports.filterVisibleModels = visibility === 'missing' ? undefined : vi.fn(async () => {
      if (visibility === 'failed') throw new Error('bad preference')
      return visibility === 'malformed' ? [model, null] as never : []
    })
    const snapshot = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(snapshot).toMatchObject({ models: h.metadata.models.map(row => ({ ...row, visible: false })),
      selected: h.identity, thinkingLevels: ['off', 'high'], pagination: { runtimeModelTotal: 2 } })
    vi.mocked(h.lease.setModel).mockImplementationOnce(async model => { h.metadata.selected = model })
    const result = await h.run('setModel', { backendId: h.lease.backendId, ...choice }) as NativeP4ModelsSnapshot
    expect(result.selected).toEqual(choice)
    await h.run('resolveCommand', { snapshotId: result.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 0,
      backendId: h.lease.backendId, kind: 'models', arg: 'provider-a/family/model' })
    expect(vi.mocked(h.lease.setModel).mock.calls).toEqual([[choice], [choice]])
  })
  it('passes through SDK names and omits missing or invalid optional names', async () => {
    const h = harness()
    h.metadata.models[0].name = 'Real SDK name'
    h.metadata.models.push({ ...h.metadata.models[0], id: 'empty-name', name: '' },
      { ...h.metadata.models[0], id: 'unnamed', name: undefined })
    const { models } = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(models.map(({ name }) => name)).toEqual(['Real SDK name', undefined, undefined])
    expect(models.every(row => row.visible)).toBe(true)
  })
  it('uses actual projection-sized pages for ordinary 1609-model metadata', async () => {
    const h = harness()
    h.metadata.models = Array.from({ length: 1609 }, (_, index) => ({ ...h.identity, id: `model-${index}`, reasoning: true }))
    let page = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(page.models.length).toBeGreaterThan(32)
    let requests = 1
    let offset = page.models.length
    while (offset < page.pagination.runtimeModelTotal) {
      page = await h.run('pageSnapshot', { snapshotId: page.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: offset }) as NativeP4ModelsSnapshot
      expect(page.models.length).toBeGreaterThan(0)
      offset += page.models.length
      requests++
    }
    expect(offset).toBe(1609)
    expect(requests).toBeLessThan(51)
    expect(h.lease.read).toHaveBeenCalledTimes(1)
  })

  it('adapts the shared stride to real projection bytes and resumes all identity arrays without gaps', async () => {
    const h = harness()
    const provider = '界'.repeat(128)
    const models = Array.from({ length: 67 }, (_, index) => ({
      provider, id: `${index}-${'界'.repeat(250)}`, name: '界'.repeat(256), transport: 'sse', api: 'sse', reasoning: true,
      contextWindow: 32000, maxTokens: 4096, cost: { input: 1, output: 2, cacheRead: 0, cacheWrite: 0 }
    }))
    h.ports.readCatalog = vi.fn().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json',
      providers: [{ id: provider, name: '界'.repeat(256), configured: 'unknown' }], models })
    h.metadata.models = models
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue(models)
    const received: string[][] = [[], [], []]
    let page = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(page.pagination.pageSize).toBeGreaterThan(2)
    expect(page.pagination.pageSize).toBeLessThanOrEqual(models.length)
    let offset = 0
    while (true) {
      const frame = { kind: 'response', id: Number.MAX_SAFE_INTEGER, ok: true, value: {
        domain: 'models', operation: 'pageSnapshot', target: h.ctx.target, intentRevision: 1, payload: page
      } }
      expect(nativeDisplayPayload(frame)).toEqual(frame)
      expect(Buffer.byteLength(JSON.stringify(frame))).toBeLessThanOrEqual(1024 * 1024)
      const arrays = [page.catalog!.models, page.models, page.subagentModels]
      arrays.forEach((rows, index) => received[index].push(...rows.map(row => row.id)))
      const next = offset + Math.max(...arrays.map(rows => rows.length))
      expect(next).toBeGreaterThan(offset)
      if (next === models.length) break
      expect(next).toBe(offset + page.pagination.pageSize)
      offset = next
      page = await h.run('pageSnapshot', { snapshotId: page.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: offset }) as NativeP4ModelsSnapshot
    }
    for (const ids of received) expect(ids).toEqual(models.map(row => row.id))
  })

  it('decorates cold cards with the existing provider visibility while retaining the complete catalogue', async () => {
    const h = harness()
    vi.mocked(h.ports.captureExisting).mockReturnValue(null)
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue([])
    const models = ['enabled', 'hidden'].map(provider => ({ provider, id: 'cold', name: 'Cold model', transport: 'api', api: 'api',
      reasoning: true, contextWindow: 32000, maxTokens: 4096, cost: { input: 1, output: 2, cacheRead: 0, cacheWrite: 0 } }))
    h.ports.readCatalog = vi.fn().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json', providers: [], models })
    h.ports.filterVisibleModels = vi.fn(async (rows: NativeP4ModelOption[]) => rows.filter(row => row.provider === 'enabled'))
    const value = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(value).toMatchObject({ availability: 'unavailable', backendId: null, models: [], selected: null,
      thinking: null, thinkingLevels: [], catalog: { models: [{ provider: 'enabled', visible: true }, { provider: 'hidden', visible: false }] } })
    expect(nativeDisplayPayload(value)).toEqual(value)
    expect(value.subagentModels).toEqual(models.map(({ provider, id }) => ({ provider, id })))
    expect(models.every(model => !Object.hasOwn(model, 'visible'))).toBe(true)
    expect(h.lease.read).not.toHaveBeenCalled()
    expect(h.lease.setModel).not.toHaveBeenCalled()
    expect(h.ports.filterVisibleModels).toHaveBeenCalledTimes(1)
  })
  it('pages 4096 cold models through the unchanged G1 projection without truncation or runtime access', async () => {
    const h = harness()
    vi.mocked(h.ports.captureExisting).mockReturnValue(null)
    const providers = Array.from({ length: 16 }, (_, index) => ({ id: `provider-${index}`, name: '界'.repeat(256), configured: 'unknown' as const }))
    const models = Array.from({ length: 4096 }, (_, index) => ({ provider: providers[Math.floor(index / 256)].id, id: `model-${index}`, name: '界'.repeat(256), api: 'physical-api', reasoning: true,
      contextWindow: 32000, maxTokens: 4096, cost: { input: 1, output: 2, cacheRead: 0, cacheWrite: 0 }, baseUrl: 'PRIVATE_ENDPOINT' }))
    const catalog = createNativeModelCatalog({ agentDir: '/explicit/catalog', loadSdk: async () => ({
      loadConfig: async () => ({ getProviderIds: () => [], getProvider: () => undefined, getError: () => undefined }),
      builtinProviders: () => providers.map(({ id, name }, i) => ({ id, name, getModels: () => models.slice(i * 256, (i + 1) * 256) })),
      radiusProvider: () => { throw new Error('unexpected radius provider') },
      compose: () => { throw new Error('unexpected configured provider') }
    }) })
    let produced!: NativeModelCatalogMetadata
    h.ports.readCatalog = vi.fn(async () => { produced = await catalog.read(); return produced })
    vi.mocked(h.ports.readSubagentModels).mockImplementation(async () => produced.models)
    vi.mocked(h.ports.filterVisibleModels!).mockImplementation(async rows => rows.filter(row => row.provider !== 'provider-15'))
    const first = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(first.pagination.pageSize).toBeLessThanOrEqual(models.length)
    expect(first.pagination).toMatchObject({ catalogModelTotal: 4096, subagentModelTotal: 4096, runtimeModelTotal: 0 })
    expect(first).toMatchObject({ selected: null, availability: 'unavailable', catalogAvailability: 'available' })
    expect(first.catalog!.models[0]).toMatchObject({ name: models[0].name, transport: 'physical-api', visible: true })
    expect(first.catalog!.models[0].cost).toBe(produced.models[0].cost)
    expect(Object.isFrozen(produced.models[0].cost)).toBe(true)
    expect(JSON.stringify(first)).not.toContain('PRIVATE_ENDPOINT')
    const ids: string[] = []
    let stride = first.pagination.pageSize
    for (let offset = 0; offset < models.length; offset += stride) {
      const page = offset === 0 ? first : await h.run('pageSnapshot', { snapshotId: first.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: offset }) as NativeP4ModelsSnapshot
      stride = page.pagination.pageSize
      const frame = { kind: 'response', id: 1, ok: true, value: { domain: 'models', operation: 'pageSnapshot', target: h.ctx.target, intentRevision: 1, payload: page } }
      if (offset === 0 || offset + stride >= models.length) {
        expect(nativeDisplayPayload(frame)).toEqual(frame)
        expect(Buffer.byteLength(JSON.stringify(frame))).toBeLessThan(1024 * 1024)
      }
      ids.push(...page.catalog!.models.map(model => model.id))
    }
    expect(ids).toEqual(models.map(model => model.id))
    const filtered = await h.run('pageSnapshot', { snapshotId: first.pagination.snapshotId, provider: 'provider-15', providerOffset: 8, modelOffset: 248 }) as NativeP4ModelsSnapshot
    expect(filtered.providers).toHaveLength(Math.min(first.pagination.providerTotal - 8, filtered.pagination.pageSize))
    expect(filtered.catalog!.models).toHaveLength(8)
    expect(filtered.catalog!.models.every(model => model.provider === 'provider-15' && model.visible === false)).toBe(true)
    expect(filtered.pagination.modelTotal).toBe(256)
    expect(h.ports.readCatalog).toHaveBeenCalledTimes(1)
    expect(h.ports.filterVisibleModels).toHaveBeenCalledTimes(1)
    expect(h.lease.read).not.toHaveBeenCalled()
    const args = { snapshotId: first.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 0 }
    await expect(h.domain.execute('pageSnapshot', args, { ...h.ctx, ownerId: 99 })).rejects.toThrow('owner retired')
    await expect(h.domain.execute('pageSnapshot', args, { ...h.ctx, target: { ...h.ctx.target!, selectionRevision: 3 } })).rejects.toThrow('owner retired')
    await h.run('snapshot')
    await expect(h.run('pageSnapshot', args)).rejects.toThrow('owner retired')
    expect(parseNativeP4ModelsArgs('pageSnapshot', { ...args, modelOffset: 1 }).modelOffset).toBe(1)
    await catalog.shutdown()
  })
  it('unions the complete cold catalog with materialized runtime identities and keeps runtime-only defaults reachable', async () => {
    const h = harness()
    const catalogModels = Array.from({ length: 1599 }, (_, index) => ({ provider: 'provider-a', id: `builtin-${index}`, name: 'Shared label',
      transport: 'catalog-api', api: 'catalog-api', reasoning: false, contextWindow: 32000, maxTokens: 4096,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } }))
    h.ports.readCatalog = vi.fn().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json',
      providers: [{ id: 'provider-a', name: 'Provider A', configured: 'unknown' }], models: catalogModels })
    const runtimeOnly = Array.from({ length: 3 }, (_, index) => ({ provider: 'faux/plugin', id: `runtime-${index}` }))
    // Same pair deduplicates across and within sources; the same id on another
    // provider remains independent, regardless of labels or array positions.
    const sharedId = { provider: 'faux/plugin', id: catalogModels[0].id }
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue([catalogModels[0], catalogModels[0], ...runtimeOnly, sharedId])
    vi.mocked(h.ports.readProviders).mockResolvedValue([
      { id: 'provider-a', name: 'Provider A', visible: true, configured: 'unknown' },
      { id: 'faux/plugin', name: 'Shared label', visible: false, configured: 'unknown' }
    ])
    h.metadata.models.push({ provider: 'faux/plugin', id: runtimeOnly[0].id, transport: 'runtime-sse', reasoning: true })
    let currentFakeSource = { ...DEFAULT_SUBAGENT_SETTINGS }
    vi.mocked(h.ports.subagents.get).mockImplementation(async () => currentFakeSource)
    vi.mocked(h.ports.setSubagentSettings).mockImplementation(async (settings, guard) => {
      guard?.(); currentFakeSource = validateSubagentSettings({ ...currentFakeSource, ...settings }); return currentFakeSource
    })
    const first = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(first.pagination).toMatchObject({ catalogModelTotal: 1599, subagentModelTotal: 1603, modelTotal: 1603 })
    const identities: { provider: string; id: string }[] = []
    let stride = first.pagination.pageSize
    for (let offset = 0; offset < first.pagination.modelTotal; offset += stride) {
      const page = offset === 0 ? first : await h.run('pageSnapshot', { snapshotId: first.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: offset }) as NativeP4ModelsSnapshot
      stride = page.pagination.pageSize
      identities.push(...page.subagentModels)
    }
    expect(identities).toEqual([...catalogModels.map(({ provider, id }) => ({ provider, id })), ...runtimeOnly, sharedId])
    expect(h.ports.readCatalog).toHaveBeenCalledTimes(1)
    const filtered = await h.run('pageSnapshot', { snapshotId: first.pagination.snapshotId, provider: 'faux/plugin', providerOffset: 0, modelOffset: 2 }) as NativeP4ModelsSnapshot
    expect(filtered).toMatchObject({ catalog: { models: [] }, models: [], subagentModels: [runtimeOnly[2], sharedId],
      pagination: { modelTotal: 4, subagentModelTotal: 4 }, providers: [{ configured: 'unknown' }, { visible: false, configured: 'unknown' }] })
    const saved = await h.run('setSubagentDefaults', { model: runtimeOnly[2], thinking: 'high' }) as NativeP4ModelsSnapshot
    expect(currentFakeSource).toEqual({ ...DEFAULT_SUBAGENT_SETTINGS, defaultModel: runtimeOnly[2], defaultThinkingLevel: 'high' })
    expect(saved.subagents).toEqual(currentFakeSource)
    const savedLast = await h.run('pageSnapshot', { snapshotId: saved.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 1602 }) as NativeP4ModelsSnapshot
    expect(savedLast.subagentModels).toEqual([sharedId])
    const savedFiltered = await h.run('pageSnapshot', { snapshotId: saved.pagination.snapshotId, provider: 'faux/plugin', providerOffset: 0, modelOffset: 2 }) as NativeP4ModelsSnapshot
    expect(savedFiltered.subagentModels).toContainEqual(runtimeOnly[2])
    expect(saved.selected).toEqual(h.identity)
    expect(h.lease.setModel).not.toHaveBeenCalled()
    expect(h.lease.setThinking).not.toHaveBeenCalled()
    expect(h.ports.setProviderVisible).not.toHaveBeenCalled()
    await h.run('setModel', { backendId: 'backend-a', ...runtimeOnly[0], transport: 'runtime-sse' })
    expect(h.lease.setModel).toHaveBeenCalledExactlyOnceWith({ ...runtimeOnly[0], transport: 'runtime-sse' })
  })
  it('isolates malformed optional subagent metadata while rejecting its mutation', async () => {
    const h = harness()
    h.ports.readCatalog = vi.fn().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json', providers: [], models: [] })
    for (const source of [[null], [{ provider: 'provider-a', id: 3 }], { models: [] }, new Array(1)]) {
      vi.mocked(h.ports.readSubagentModels).mockResolvedValue(source as never)
      expect((await h.run('snapshot') as NativeP4ModelsSnapshot).models).toEqual(h.metadata.models.map(model => ({ ...model, visible: true })))
      await expect(h.run('setSubagentDefaults', { model: { provider: 'provider-a', id: 'model-a' }, thinking: null })).rejects.toThrow()
    }
    expect(h.ports.setSubagentSettings).not.toHaveBeenCalled()
  })
  it('keeps complete metadata beyond the former whole-catalog quota and pages the last identity', async () => {
    const h = harness()
    vi.mocked(h.ports.captureExisting).mockReturnValue(null)
    const models = Array.from({ length: 32768 }, (_, index) => ({ provider: 'provider-a', id: `model-${index}`,
      name: 'Model', transport: 'catalog-api', api: 'catalog-api', reasoning: false, contextWindow: 32000, maxTokens: 4096,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } }))
    h.ports.readCatalog = vi.fn().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json', providers: [], models })
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue([models[0]])
    expect((await h.run('snapshot') as NativeP4ModelsSnapshot).pagination.subagentModelTotal).toBe(models.length)
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue([{ provider: 'runtime-only', id: 'last' }])
    const full = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(full.pagination.subagentModelTotal).toBe(models.length + 1)
    const last = await h.run('pageSnapshot', { snapshotId: full.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: models.length }) as NativeP4ModelsSnapshot
    expect(last.subagentModels).toEqual([{ provider: 'runtime-only', id: 'last' }])
    await h.run('setSubagentDefaults', { model: { provider: 'runtime-only', id: 'last' }, thinking: null })
    expect(h.ports.setSubagentSettings).toHaveBeenCalledTimes(1)
  })
  it('refreshes actual existing runtime metadata only for explicit command page intent, preserving cursor', async () => {
    const h = harness()
    h.metadata.models.push(...['second', 'third', 'fourth'].map(id => ({ ...h.identity, id, reasoning: true })))
    vi.mocked(h.ports.captureExisting).mockReturnValue(null)
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue(h.metadata.models)
    const cold = await h.run('snapshot') as NativeP4ModelsSnapshot
    const cursor = { snapshotId: cold.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 2 }
    vi.mocked(h.ports.captureExisting).mockReturnValue(h.lease)
    expect(await h.run('pageSnapshot', cursor)).toMatchObject({ availability: 'unavailable', backendId: null })
    expect(h.lease.read).not.toHaveBeenCalled()
    const actual = await h.run('pageSnapshot', { ...cursor, runtimeActual: true }) as NativeP4ModelsSnapshot
    expect(actual).toMatchObject({ availability: 'available', backendId: 'backend-a', pagination: { modelOffset: 2 }, selected: h.identity })
    expect(actual.pagination.snapshotId).not.toBe(cold.pagination.snapshotId)
    expect(h.lease.read).toHaveBeenCalledTimes(1)
    expect(h.lease.setModel).not.toHaveBeenCalled()
    expect(h.lease.setThinking).not.toHaveBeenCalled()
    const next = { ...cursor, snapshotId: actual.pagination.snapshotId, runtimeActual: true }
    await expect(h.run('pageSnapshot', { ...next, modelOffset: 100 })).rejects.toThrow('outside snapshot')
    expect(h.lease.read).toHaveBeenCalledTimes(1)
    h.metadata.models.splice(1)
    await expect(h.run('pageSnapshot', next)).resolves.toMatchObject({ pagination: { modelOffset: 0 }, models: [h.metadata.models[0]] })
    expect(() => parseNativeP4ModelsArgs('pageSnapshot', { ...cursor, runtimeActual: false })).toThrow()
    expect(parseNativeP4ModelsArgs('pageSnapshot', { ...cursor, runtimeActual: true, ensure: true })).toEqual({ ...cursor, runtimeActual: true })
  })
  it('resolves an exact command beyond the first page from the real full runtime and retains cursor', async () => {
    const h = harness()
    h.metadata.models.push(...[...Array.from({ length: 20000 }, (_, i) => `other-${i}`), 'family/model', 'fourth']
      .map(id => ({ ...h.identity, id, reasoning: true })))
    const first = await h.run('snapshot') as NativeP4ModelsSnapshot
    const args = { snapshotId: first.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 2,
      backendId: 'backend-a', kind: 'models', arg: 'provider-a/family/model' }
    expect(first.models.map(model => model.id)).not.toContain('family/model')
    const choice = { ...h.identity, id: 'family/model' }
    const steps: string[] = []
    vi.mocked(h.lease.read).mockImplementation(async () => { steps.push('read'); return h.metadata })
    vi.mocked(h.lease.setModel).mockImplementation(async selected => { steps.push('set'); h.metadata.selected = selected })
    const result = await h.run('resolveCommand', args) as NativeP4ModelsSnapshot
    expect(steps).toEqual(['read', 'set', 'read'])
    expect(h.lease.setModel).toHaveBeenCalledExactlyOnceWith(choice)
    expect(result.selected).toEqual(choice)
    expect(result.pagination).toMatchObject({ modelOffset: 2, providerOffset: 0, provider: null })
    expect(h.lease.setThinking).not.toHaveBeenCalled()
    expect(h.ports.setSubagentSettings).not.toHaveBeenCalled()
    expect(parseNativeP4ModelsArgs('resolveCommand', { ...args, transport: 'websocket' })).toEqual(args)
    expect(() => parseNativeP4ModelsArgs('resolveCommand', { ...args, backendId: undefined })).toThrow()
  })
  it.each([
    ['faux/plugin/runtime-0', 'faux/plugin', 'runtime-0'],
    ['runtime-0', 'faux/plugin', 'runtime-0'],
    ['family/model', 'provider-a', 'family/model']
  ])('resolves %s exactly, including slashes in the provider or unqualified ID', async (arg, provider, id) => {
    const h = harness()
    const choice = { provider, id, transport: 'runtime-api' }
    h.metadata.models.push({ ...choice, reasoning: true })
    h.ports.filterVisibleModels = vi.fn(async () => [])
    const first = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(first.models).toContainEqual({ ...choice, reasoning: true, visible: false })
    await h.run('resolveCommand', { snapshotId: first.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 0,
      backendId: h.lease.backendId, kind: 'models', arg })
    expect(h.lease.setModel).toHaveBeenCalledExactlyOnceWith(choice)
  })
  it.each([
    { kind: 'qualified tuple', collision: { provider: 'faux', id: 'plugin/runtime-0', transport: 'runtime-api' } },
    { kind: 'unqualified ID', collision: { provider: 'other', id: 'faux/plugin/runtime-0', transport: 'runtime-api' } },
    { kind: 'transport', collision: { provider: 'faux/plugin', id: 'runtime-0', transport: 'other-api' } }
  ])('rejects $kind collisions even when only one candidate is visible', async ({ collision }) => {
    const h = harness()
    const hidden = { provider: 'faux/plugin', id: 'runtime-0', transport: 'runtime-api', reasoning: true }
    const visible = { ...collision, reasoning: true }
    h.metadata.models.push(hidden, visible)
    h.ports.filterVisibleModels = vi.fn(async () => [visible])
    const first = await h.run('snapshot') as NativeP4ModelsSnapshot
    expect(first.models.slice(1)).toEqual([{ ...hidden, visible: false }, { ...visible, visible: true }])
    await expect(h.run('resolveCommand', { snapshotId: first.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 0,
      backendId: h.lease.backendId, kind: 'models', arg: 'faux/plugin/runtime-0' })).rejects.toThrow('ambiguous; command not applied')
    expect(h.lease.setModel).not.toHaveBeenCalled()
  })
  it('rejects ambiguous IDs, labels, stale page/backend and exact thinking mismatches without mutations', async () => {
    const h = harness()
    h.metadata.models.push({ ...h.identity, provider: 'other-provider', reasoning: true })
    const first = await h.run('snapshot') as NativeP4ModelsSnapshot
    const args = { snapshotId: first.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 0,
      backendId: 'backend-a', kind: 'models', arg: 'model-a' }
    await expect(h.run('resolveCommand', args)).rejects.toThrow('ambiguous')
    await expect(h.run('resolveCommand', { ...args, arg: 'Model A' })).rejects.toThrow()
    await expect(h.run('resolveCommand', { ...args, backendId: 'invented' })).rejects.toThrow('unavailable')
    await expect(h.run('resolveCommand', { ...args, kind: 'thinking', arg: 'HIGH' })).rejects.toThrow('unavailable')
    await h.run('snapshot')
    await expect(h.run('resolveCommand', { ...args, arg: 'provider-a/model-a' })).rejects.toThrow('owner retired')
    expect(h.lease.setModel).not.toHaveBeenCalled()
    expect(h.lease.setThinking).not.toHaveBeenCalled()
  })
  it('applies only an exact thinking level and holds the existing mutation lane until actual completion', async () => {
    const h = harness()
    const first = await h.run('snapshot') as NativeP4ModelsSnapshot
    const args = { snapshotId: first.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 0,
      backendId: 'backend-a', kind: 'thinking', arg: 'high' }
    let finish!: () => void
    let entered!: () => void
    const enteredPromise = new Promise<void>(resolve => { entered = resolve })
    const actual = new Promise<void>(resolve => { finish = resolve })
    vi.mocked(h.lease.setThinking).mockImplementation(async level => { entered(); await actual; h.metadata.thinking = level })
    const call = h.run('resolveCommand', args)
    await enteredPromise
    expect(() => h.domain.execute('resolveCommand', args, h.ctx)).toThrow('pending')
    await expect(h.run('snapshot')).resolves.toMatchObject({ backendId: 'backend-a' })
    expect(() => h.domain.execute('setThinking', { backendId: 'backend-a', level: 'high' }, h.ctx)).toThrow('pending')
    expect(() => h.domain.execute('setModel', { backendId: 'backend-a', ...h.identity }, h.ctx)).toThrow('pending')
    finish()
    await expect(call).resolves.toMatchObject({ backendId: 'backend-a', thinking: 'high' })
    expect(h.lease.setThinking).toHaveBeenCalledExactlyOnceWith('high')
    expect(h.lease.setModel).not.toHaveBeenCalled()
    expect(h.ports.setSubagentSettings).not.toHaveBeenCalled()
    // A previously listed level is independently rechecked from the actual lease.
    const fresh = await h.run('snapshot') as NativeP4ModelsSnapshot
    h.metadata.thinkingLevels = ['off']
    await expect(h.run('resolveCommand', { ...args, snapshotId: fresh.pagination.snapshotId })).rejects.toThrow('unavailable')
    expect(h.lease.setThinking).toHaveBeenCalledTimes(1)
  })
  it('lets the SDK clamp thinking and publishes its actual level from a single post-setter read', async () => {
    const h = harness()
    expect(() => parseNativeP4ModelsArgs('setThinking', { backendId: h.lease.backendId, level: -1 })).toThrow()
    vi.mocked(h.lease.setThinking).mockImplementationOnce(async () => {
      expect(h.lease.read).not.toHaveBeenCalled()
      h.metadata.thinking = 'high'
    })
    await expect(h.run('setThinking', { backendId: h.lease.backendId, level: 'xhigh' }))
      .resolves.toMatchObject({ backendId: h.lease.backendId, thinking: 'high', thinkingLevels: ['off', 'high'] })
    expect(h.lease.setThinking).toHaveBeenCalledExactlyOnceWith('xhigh')
    expect(h.lease.read).toHaveBeenCalledOnce()
  })
  it('keeps cold commands dormant and rechecks the captured lease after metadata reads', async () => {
    const cold = harness()
    vi.mocked(cold.ports.captureExisting).mockReturnValue(null)
    const first = await cold.run('snapshot') as NativeP4ModelsSnapshot
    const cursor = { snapshotId: first.pagination.snapshotId, provider: null, providerOffset: 0, modelOffset: 0 }
    await expect(cold.run('resolveCommand', { ...cursor, backendId: 'backend-a', kind: 'models', arg: 'provider-a/model-a' })).rejects.toThrow('not applied')
    expect(cold.lease.read).not.toHaveBeenCalled()
    expect(cold.lease.setModel).not.toHaveBeenCalled()
    const h = harness()
    const live = await h.run('snapshot') as NativeP4ModelsSnapshot
    vi.mocked(h.lease.read).mockImplementation(async () => { h.retireScope(); return h.metadata })
    await expect(h.run('resolveCommand', { ...cursor, snapshotId: live.pagination.snapshotId, backendId: 'backend-a', kind: 'models', arg: 'provider-a/model-a' })).rejects.toThrow('stale')
    expect(h.lease.setModel).not.toHaveBeenCalled()
  })
  it('reads the complete injected cold catalog without a backend and keeps application unavailable', async () => {
    const h = harness()
    vi.mocked(h.ports.captureExisting).mockReturnValue(null)
    vi.mocked(h.ports.readProviders).mockResolvedValue([{ id: 'cold-provider', name: 'Saved label', visible: false, configured: 'unknown' }])
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue(null)
    const raw = { source: 'fixed-sdk-builtin-and-models-json' as const,
      providers: [{ id: 'cold-provider', name: 'Canonical label', configured: 'unknown' as const, endpoint: 'PRIVATE' }],
      models: [{ provider: 'cold-provider', id: 'exact-model', name: 'Exact', transport: 'physical-api', api: 'physical-api', reasoning: true,
        contextWindow: 32000, maxTokens: 4096, cost: { input: 1, output: 2, cacheRead: 0, cacheWrite: 0, key: 'PRIVATE' }, secret: 'PRIVATE' }] }
    h.ports.readCatalog = vi.fn().mockResolvedValue(raw)
    expect(h.ports.readCatalog).not.toHaveBeenCalled()
    const result = await h.run('snapshot')
    expect(result).toMatchObject({ availability: 'unavailable', backendId: null, selected: null, catalogAvailability: 'available',
      providersAvailability: 'available', subagentModelsAvailability: 'available',
      providers: [{ id: 'cold-provider', name: 'Canonical label', visible: false, configured: 'unknown' }],
      catalog: { models: [{ id: 'exact-model', api: 'physical-api' }] },
      subagentModels: [{ provider: 'cold-provider', id: 'exact-model' }] })
    expect(JSON.stringify(result)).not.toContain('PRIVATE')
    raw.providers[0].name = ''
    expect(await h.run('snapshot')).toMatchObject({ catalog: null, catalogAvailability: 'unavailable', providersAvailability: 'available' })
    await expect(h.run('setModel', { backendId: 'invented', provider: 'cold-provider', id: 'exact-model', transport: 'physical-api' })).rejects.toThrow('unavailable')
    expect(h.lease.setModel).not.toHaveBeenCalled()
  })
  it('accepts exact cold catalog subagent defaults and rejects late catalog publications', async () => {
    const h = harness()
    vi.mocked(h.ports.captureExisting).mockReturnValue(null)
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue(null)
    h.ports.readCatalog = vi.fn().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json', providers: [],
      models: [{ provider: 'cold', id: 'exact', name: 'Exact', transport: 'physical-api', api: 'physical-api', reasoning: false,
        contextWindow: 32000, maxTokens: 4096, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 } }] })
    await h.run('setSubagentDefaults', { model: { provider: 'cold', id: 'exact' }, thinking: 'high' })
    expect(h.ports.setSubagentSettings).toHaveBeenCalledWith({
      defaultModel: { provider: 'cold', id: 'exact' }, defaultThinkingLevel: 'high' }, expect.any(Function))
    vi.mocked(h.ports.readCatalog).mockImplementation(async () => { h.retireScope(); return null })
    await expect(h.run('snapshot')).rejects.toThrow('stale')
  })
  it('keeps construction inert and projects unavailable without a runtime factory or secrets', async () => {
    const h = harness()
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
    vi.mocked(h.ports.captureExisting).mockReturnValue(null)
    const result = await h.run('snapshot')
    expect(result).toMatchObject({ availability: 'unavailable', backendId: null, models: [], authentication: 'unsupported' })
    expect(JSON.stringify(result)).not.toContain('SECRET')
    expect(h.lease.read).not.toHaveBeenCalled()
  })
  it('materializes existing runtime before reading metadata and preserves unknown configuration', async () => {
    const h = harness()
    let materialized = false
    vi.mocked(h.lease.read).mockImplementation(async () => { materialized = true; return h.metadata })
    vi.mocked(h.ports.readProviders).mockImplementation(async () => {
      expect(materialized).toBe(true)
      return [{ id: 'provider-a', name: 'provider-a', visible: true, configured: 'unknown' }]
    })
    expect(await h.run('snapshot')).toMatchObject({ providersAvailability: 'available', providers: [{ configured: 'unknown' }] })
  })
  it('keeps saved subagent defaults readable with absent SDK metadata and allows explicit inheritance', async () => {
    const h = harness()
    vi.mocked(h.ports.captureExisting).mockReturnValue(null)
    vi.mocked(h.ports.readProviders).mockResolvedValue(null)
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue(null)
    const saved = { ...DEFAULT_SUBAGENT_SETTINGS, defaultModel: { provider: 'saved', id: 'saved-model' } }
    vi.mocked(h.ports.subagents.get).mockResolvedValue(saved)
    expect(await h.run('snapshot')).toMatchObject({ availability: 'unavailable', providersAvailability: 'unavailable', subagentModelsAvailability: 'unavailable', subagents: saved })
    await h.run('setSubagentDefaults', { model: null, thinking: null })
    expect(h.ports.setSubagentSettings).toHaveBeenCalledWith({ defaultModel: null, defaultThinkingLevel: null }, expect.any(Function))
    expect(h.lease.read).not.toHaveBeenCalled()
  })
  it('fences a wrong backend before dispatch and delegates a newly available choice without reading first', async () => {
    const h = harness()
    await expect(h.run('setModel', { backendId: 'backend-b', ...h.identity })).rejects.toThrow('unavailable')
    expect(h.lease.setModel).not.toHaveBeenCalled()
    expect(h.lease.read).not.toHaveBeenCalled()
    const next = { ...h.identity, id: 'new-in-sdk' }
    vi.mocked(h.lease.setModel).mockImplementationOnce(async selected => {
      expect(h.lease.read).not.toHaveBeenCalled()
      h.metadata.models.push({ ...selected, reasoning: true })
      h.metadata.selected = selected
    })
    await expect(h.run('setModel', { backendId: h.lease.backendId, ...next })).resolves.toMatchObject({ selected: next })
    expect(h.lease.setModel).toHaveBeenCalledExactlyOnceWith(next)
    expect(h.lease.read).toHaveBeenCalledOnce()
  })
  it('holds actual RPC pending through scope retirement until the original Promise settles', async () => {
    const h = harness()
    let finish!: () => void
    const actual = new Promise<void>(resolve => { finish = resolve })
    let entered!: () => void
    const dispatched = new Promise<void>(resolve => { entered = resolve })
    vi.mocked(h.lease.setModel).mockImplementation(() => { entered(); return actual })
    const call = h.run('setModel', { backendId: 'backend-a', ...h.identity })
    await dispatched
    await expect(h.run('snapshot')).resolves.toMatchObject({ availability: 'available' })
    h.retireScope()
    let drained = false
    const close = h.domain.shutdown!().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    finish()
    await expect(call).resolves.toEqual({ operationCompleted: true })
    await close
    expect(h.lease.setModel).toHaveBeenCalledTimes(1)
  })
  it('changes only visibility preferences and keeps hidden providers available to subagents', async () => {
    const h = harness()
    vi.mocked(h.ports.readProviders).mockResolvedValue([{ id: 'provider-a', name: 'Provider A', visible: false, configured: true }])
    h.ports.filterVisibleModels = vi.fn().mockResolvedValue([])
    const result = await h.run('setProviderVisible', { provider: 'provider-a', visible: false })
    expect(h.ports.setProviderVisible).toHaveBeenCalledWith('provider-a', false, expect.any(Function))
    expect(result).toMatchObject({ models: [{ ...h.identity, visible: false }], subagentModels: [{ provider: 'provider-a', id: 'model-a' }], selected: h.identity })
    expect(h.lease.setModel).not.toHaveBeenCalled()
    expect(h.lease.setThinking).not.toHaveBeenCalled()
  })
  it('accepts provider visibility cursor fields only as a complete, strict pair', () => {
    const legacy = { provider: 'provider-c', visible: false }
    const paged = { ...legacy, snapshotId: 'snapshot-a', providerOffset: 2 }
    const parse = (args: unknown) => parseNativeP4ModelsArgs('setProviderVisible', args)
    expect(parse(legacy)).toEqual(legacy)
    expect(parse(paged)).toEqual(paged)
    expect(parse({ ...paged, modelOffset: 0 })).toEqual(paged)
    for (const invalid of [
      { ...legacy, snapshotId: paged.snapshotId }, { ...legacy, providerOffset: 2 },
      { ...paged, snapshotId: null }, { ...paged, providerOffset: undefined },
      { ...paged, providerOffset: -2 }, { ...paged, providerOffset: 1.5 }, { ...paged, providerOffset: '2' }
    ]) expect(() => parse(invalid)).toThrow()
  })
  it('applies a visibility preset to the complete global snapshot in one store transaction', async () => {
    const h = harness()
    const providers = ['a', 'b'].map(id => ({ id, name: id, visible: true, configured: 'unknown' as const }))
    vi.mocked(h.ports.readProviders).mockResolvedValue(providers)
    h.ports.configuredProviders = vi.fn(async () => new Set(['b']))
    h.ports.setProviderVisibility = vi.fn().mockResolvedValue(undefined)
    const context = { ...h.ctx, target: null }
    const run = async (preset: string, snapshotId: string) =>
      await h.domain.execute('setProviderVisible', { preset, snapshotId }, context) as NativeP4ModelsSnapshot
    const first = await h.domain.execute('snapshot', {}, context) as NativeP4ModelsSnapshot
    const id = first.pagination.snapshotId
    await expect(run('invalid', id)).rejects.toThrow()
    const off = await run('none', id)
    expect(off.providers.map(p => p.visible)).toEqual([false, false])
    await expect(run('all', id)).rejects.toThrow('owner retired')
    const all = await run('all', off.pagination.snapshotId)
    expect(all.providers.map(p => p.visible)).toEqual([true, true])
    expect(h.ports.configuredProviders).not.toHaveBeenCalled()
    const configured = await run('configured', all.pagination.snapshotId)
    expect(configured.providers.map(p => p.visible)).toEqual([false, true])
    expect(h.ports.setProviderVisibility).toHaveBeenCalledTimes(3)
    expect(h.ports.setProviderVisibility).toHaveBeenLastCalledWith(new Map([['a', false], ['b', true]]), expect.any(Function))
    expect(h.ports.setProviderVisible).not.toHaveBeenCalled()
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
    expect(h.ports.readProviders).toHaveBeenCalledTimes(1)
  })
  it('requires the original global provider page and returns a new first page for complete continuation', async () => {
    const h = harness()
    const context = { ...h.ctx, target: null }
    const run = (operation: string, args: unknown = {}) => h.domain.execute(operation, args, context)
    // Force a physical page boundary using encoded bytes, not a fixed item count.
    const providers = ['provider-a', 'provider-c'].map(id => ({ id, name: id === 'provider-a' ? '界'.repeat(180_000) : id, configured: 'unknown' as const }))
    const hidden = new Set(['provider-c'])
    h.ports.readCatalog = vi.fn().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json', providers, models: [] })
    vi.mocked(h.ports.readSubagentModels).mockResolvedValue(null)
    vi.mocked(h.ports.readProviders).mockImplementation(async () => providers.map(provider => ({ ...provider, visible: !hidden.has(provider.id) })))
    vi.mocked(h.ports.setProviderVisible).mockImplementation(async (provider, visible, assertCurrent) => {
      assertCurrent()
      if (visible) hidden.delete(provider)
      else hidden.add(provider)
    })

    const first = await run('snapshot') as NativeP4ModelsSnapshot
    const cursor = { snapshotId: first.pagination.snapshotId, providerOffset: first.pagination.pageSize }
    const later = await run('pageSnapshot', { ...cursor, provider: null, modelOffset: 0 })
    expect(later).toMatchObject({ providers: [{ id: 'provider-c', visible: false, configured: 'unknown' }] })
    const toggle = { ...cursor, provider: 'provider-c', visible: true }
    await expect(run('setProviderVisible', { ...toggle, providerOffset: 0 })).rejects.toThrow('unavailable on snapshot page')
    await expect(run('setProviderVisible', { ...toggle, providerOffset: providers.length })).rejects.toThrow('outside snapshot')
    await expect(h.run('setProviderVisible', toggle)).rejects.toThrow('Global provider visibility scope')
    await expect(h.domain.execute('setProviderVisible', toggle, { ...context, ownerId: 99 })).rejects.toThrow('owner retired')
    const newer = await run('snapshot') as NativeP4ModelsSnapshot
    await expect(run('setProviderVisible', toggle)).rejects.toThrow('owner retired')
    expect(h.ports.setProviderVisible).not.toHaveBeenCalled()

    const readCount = vi.mocked(h.ports.readCatalog!).mock.calls.length
    const updated = await run('setProviderVisible', { ...toggle, snapshotId: newer.pagination.snapshotId }) as NativeP4ModelsSnapshot
    expect(h.ports.readCatalog).toHaveBeenCalledTimes(readCount)
    expect(updated).toMatchObject({ availability: 'unavailable', pagination: { provider: null, providerOffset: 0 } })
    const updatedTail = await run('pageSnapshot', { snapshotId: updated.pagination.snapshotId, provider: null, providerOffset: cursor.providerOffset, modelOffset: 0 }) as NativeP4ModelsSnapshot
    expect(updatedTail.providers).toEqual([{ id: 'provider-c', name: 'provider-c', visible: true, configured: 'unknown' }])
    expect(updated.pagination.snapshotId).not.toBe(newer.pagination.snapshotId)
    expect(h.ports.setProviderVisible).toHaveBeenCalledExactlyOnceWith('provider-c', true, expect.any(Function))
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
  })
  it('passes the original selection guard into the subagent publication boundary', async () => {
    const h = harness()
    let entered!: () => void
    const admitted = new Promise<void>(resolve => { entered = resolve })
    let finish!: () => void
    const blocked = new Promise<void>(resolve => { finish = resolve })
    let committed = false
    vi.mocked(h.ports.setSubagentSettings).mockImplementation(async (settings, assertCurrent) => {
      entered()
      await blocked
      assertCurrent?.()
      committed = true
      return validateSubagentSettings({ ...DEFAULT_SUBAGENT_SETTINGS, ...settings })
    })
    const saving = h.run('setSubagentDefaults', { model: null, thinking: null })
    const rejected = expect(saving).rejects.toThrow('stale')
    await admitted
    await expect(h.run('snapshot')).resolves.toMatchObject({ availability: 'available' })
    h.retireScope()
    finish()
    await rejected
    expect(committed).toBe(false)
  })
  it('requires explicit inherit and preserves committed numeric settings and bad-read sources', async () => {
    const h = harness()
    expect(() => parseNativeP4ModelsArgs('setSubagentDefaults', { thinking: null })).toThrow()
    await h.run('setSubagentDefaults', { model: null, thinking: null })
    expect(h.ports.setSubagentSettings).toHaveBeenCalledWith({ defaultModel: null, defaultThinkingLevel: null }, expect.any(Function))
    vi.mocked(h.ports.setSubagentSettings).mockClear()
    vi.mocked(h.ports.subagents.get).mockRejectedValue(new Error('bad source'))
    await expect(h.run('setSubagentDefaults', { model: null, thinking: null })).rejects.toThrow('bad source')
    expect(h.ports.setSubagentSettings).toHaveBeenCalledOnce()
  })
  it('saves only the four explicit limits and never consults a runtime or catalog', async () => {
    const h = harness()
    const patch = { maxParallel: 7, timeoutMinutes: 12, maxTurns: 30, maxResultChars: 2000 }
    const defaults = { defaultModel: { provider: 'synthetic', id: 'model' }, defaultThinkingLevel: 'high' }
    vi.mocked(h.ports.subagents.get).mockResolvedValue(validateSubagentSettings({ ...DEFAULT_SUBAGENT_SETTINGS, ...defaults }))
    for (const invalid of [ {}, { ...patch, maxTurns: 2.5 }, { ...patch, maxParallel: 0 } ]) {
      await expect(h.run('setSubagentSettings', invalid)).rejects.toThrow()
    }
    expect(h.ports.setSubagentSettings).not.toHaveBeenCalled()
    expect(await h.run('setSubagentSettings', { ...patch, defaultModel: null })).toEqual({ ...patch, ...defaults })
    expect(h.ports.setSubagentSettings).toHaveBeenCalledExactlyOnceWith(patch, expect.any(Function))
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
    expect(h.ports.readSubagentModels).not.toHaveBeenCalled()
    vi.mocked(h.ports.setSubagentSettings).mockResolvedValue({ ...DEFAULT_SUBAGENT_SETTINGS })
    await expect(h.run('setSubagentSettings', patch)).resolves.toEqual({ ...DEFAULT_SUBAGENT_SETTINGS })
  })
  it('returns explicit unsupported auth, rejects credential fields, never touches service ports', async () => {
    const h = harness()
    const globalRun = (operation: string, args: unknown = {}) => h.domain.execute(operation, args, { ...h.ctx, target: null })
    await expect(h.run('authState')).rejects.toThrow('Global authentication scope')
    await expect(globalRun('login', { provider: 'provider-a', authType: 'oauth' })).rejects.toThrow('unsupported')
    await expect(globalRun('logout', { provider: 'provider-a' })).rejects.toThrow('unsupported')
    await expect(globalRun('cancelAuth', { operationId: 'operation-a' })).rejects.toThrow('unsupported')
    expect(await globalRun('authState')).toMatchObject({ availability: 'unsupported', scope: 'global', actualPending: false })
    expect(() => parseNativeP4ModelsArgs('login', { provider: 'provider-a', secret: 'PRIVATE' })).toThrow()
    expect(h.ports.captureExisting).not.toHaveBeenCalled()
    expect(h.ports.readProviders).not.toHaveBeenCalled()
  })
})
