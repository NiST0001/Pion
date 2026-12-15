import { mkdir, mkdtemp, readFile, readdir, rename, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it } from 'vitest'
import { ProviderVisibilityStore } from '../../../src/main/provider-visibility'

const roots: string[] = []
afterEach(async () => {
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })))
})

async function fixture(): Promise<{ root: string; path: string; store: ProviderVisibilityStore }> {
  const root = await mkdtemp(join(tmpdir(), 'pion-provider-visibility-'))
  roots.push(root)
  const path = join(root, 'pion-provider-visibility.json')
  return { root, path, store: new ProviderVisibilityStore(path) }
}

it('commits a catalog preset once, preserving hidden providers outside the snapshot', async () => {
  const { store, path } = await fixture()
  await store.setEnabled('elsewhere', false)
  const before = store.getRevision()
  await store.setEnabledMany(new Map([['a', false], ['b', false], ['c', true]]))
  expect(store.getRevision()).toBe(before + 1)
  expect(JSON.parse(await readFile(path, 'utf8')).disabledProviderIds).toEqual(['a', 'b', 'elsewhere'])
  await store.setEnabledMany(new Map([['a', false], ['b', false]]))
  expect(store.getRevision()).toBe(before + 1)
})

it('serializes loads and defaults to visible without saving a missing file', async () => {
  const { root, store } = await fixture()
  await Promise.all([store.load(), store.load()])
  expect(store.getRevision()).toBe(2)
  await store.load()
  expect(store.getRevision()).toBe(3)
  expect(store.disabledProviderIds).toEqual([])
  const model = Object.freeze({ provider: 'openai', id: 'test-model' })
  const models = [model]
  const filtered = await store.filterModels(models)
  expect(filtered).toEqual(models)
  expect(filtered).not.toBe(models)
  expect(filtered[0]).toBe(model)
  expect(await store.projectProviders([{ id: 'openai' }])).toEqual([{ id: 'openai', enabled: true }])
  await store.setEnabled('openai', true)
  expect(await readdir(root)).toEqual([])
})


it('serializes concurrent changes, persists only disabled IDs, and restores them', async () => {
  const { path, store } = await fixture()
  await Promise.all([store.setEnabled('openai', false), store.setEnabled('anthropic', false), store.setEnabled('openai', true)])
  expect(store.disabledProviderIds).toEqual(['anthropic'])
  expect(JSON.parse(await readFile(path, 'utf8'))).toEqual({ version: 1, disabledProviderIds: ['anthropic'] })
  const restored = new ProviderVisibilityStore(path)
  await restored.load()
  expect(restored.disabledProviderIds).toEqual(['anthropic'])
  if (process.platform !== 'win32') expect((await stat(path)).mode & 0o777).toBe(0o600)
})

it('filters only model lists, keeps disabled catalog entries, and does not mutate inputs or snapshots', async () => {
  const { store } = await fixture()
  const change = store.setEnabled('openai-codex', false)
  const model = Object.freeze({ provider: 'openai-codex', id: 'model', extra: 7 })
  const models = [model, Object.freeze({ provider: 'custom-provider', id: 'other', extra: 8 })]
  const provider = Object.freeze({ id: 'openai-codex', authenticated: true })
  const projection = await store.projectProviders([provider])
  await change
  expect(projection).toEqual([{ ...provider, enabled: false }])
  expect(projection[0]).not.toBe(provider)
  expect(provider).toEqual({ id: 'openai-codex', authenticated: true })
  expect(await store.filterModels(models)).toEqual([models[1]])
  expect(models[0]).toBe(model)
  const snapshot = store.disabledProviderIds as string[]
  snapshot.length = 0
  expect(store.disabledProviderIds).toEqual(['openai-codex'])
})

it('folds duplicate IDs without normalizing their spelling or rewriting during load', async () => {
  const { path, store } = await fixture()
  const content = JSON.stringify({ version: 1, disabledProviderIds: ['constructor', 'openai', 'openai', 'a_b.c-d'] })
  await writeFile(path, content)
  await store.load()
  expect(store.disabledProviderIds).toEqual(['a_b.c-d', 'constructor', 'openai'])
  expect(await store.projectProviders([{ id: 'constructor' }, { id: 'toString' }, { id: '__proto__' }])).toEqual([
    { id: 'constructor', enabled: false }, { id: 'toString', enabled: true }, { id: '__proto__', enabled: true }
  ])
  expect(await readFile(path, 'utf8')).toBe(content)
})

it.each([
  '{broken', 'null', '[]', '{}',
  JSON.stringify({ version: 2, disabledProviderIds: [] }),
  JSON.stringify({ version: 1, disabledProviderIds: {} }),
  ...['', null, {}, 5].map(id => JSON.stringify({ version: 1, disabledProviderIds: [id] }))
])('rejects corrupt/schema-invalid records and never overwrites them: %s', async (content) => {
  const { path, store } = await fixture()
  await writeFile(path, content)
  const loading = store.load()
  await expect(loading).rejects.toThrow()
  await expect(store.load()).rejects.toThrow()
  await expect(store.setEnabled('openai', false)).rejects.toThrow()
  await expect(store.filterModels([{ provider: 'openai' }])).rejects.toThrow()
  await expect(store.projectProviders([{ id: 'openai' }])).rejects.toThrow()
  expect(await readFile(path, 'utf8')).toBe(content)
  expect(store.getRevision()).toBe(0)
})

it('blocks saves after a failed read until explicit reload, preserving unknown fields beyond 64 KiB', async () => {
  const { path, store } = await fixture()
  const source = { version: 1, disabledProviderIds: [], extra: 'x'.repeat(64 * 1024) }
  await writeFile(path, '{broken')
  await expect(store.load()).rejects.toThrow(SyntaxError)
  await expect(store.setEnabled('openai', false)).rejects.toThrow(SyntaxError)
  expect(await readFile(path, 'utf8')).toBe('{broken')
  await writeFile(path, JSON.stringify(source))
  await expect(store.setEnabled('openai', false)).rejects.toThrow(SyntaxError)
  await store.load()
  expect(store.disabledProviderIds).toEqual([])
  await store.setEnabled('openai', false)
  expect(JSON.parse(await readFile(path, 'utf8'))).toEqual({ ...source, disabledProviderIds: ['openai'] })
})

it('round-trips nonempty provider IDs verbatim and coalesces duplicates', async () => {
  const { path, store } = await fixture()
  const ids = ['OpenAI', ' openai', 'openai ', 'openai\n', '__proto__', '../auth', 'a'.repeat(129)]
  await writeFile(path, JSON.stringify({ version: 1, disabledProviderIds: Array(257).fill('openai') }))
  await store.load()
  expect(store.disabledProviderIds).toEqual(['openai'])
  for (const id of ids) await store.setEnabled(id, false)
  const fresh = new ProviderVisibilityStore(path)
  await fresh.load()
  expect(fresh.disabledProviderIds).toEqual([...ids, 'openai'].sort())
  expect(await fresh.filterModels(ids.map(provider => ({ provider })))).toEqual([])
})

it('drains admitted operations during shutdown and rejects later work', async () => {
  const { path, store } = await fixture()
  const loading = store.load()
  const changing = store.setEnabled('openai-codex', false)
  const shutdown = store.shutdown()
  await expect(store.load()).rejects.toThrow('closed')
  await expect(store.setEnabled('openai', false)).rejects.toThrow('closed')
  await Promise.all([loading, changing, shutdown])
  expect(JSON.parse(await readFile(path, 'utf8')).disabledProviderIds).toEqual(['openai-codex'])
})

it('rejects invalid setter arguments before creating any files or normalizing IDs', async () => {
  const { root, store } = await fixture()
  for (const id of ['', null, {}, 5]) {
    await expect(store.setEnabled(id as string, false)).rejects.toThrow('参数无效')
  }
  for (const enabled of [null, undefined, 'false', 0, {}]) {
    await expect(store.setEnabled('openai', enabled as boolean)).rejects.toThrow('参数无效')
  }
  expect(await readdir(root)).toEqual([])
})

it('persists more than 256 distinct providers and re-enables an exact ID', async () => {
  const { path, store } = await fixture()
  const ids = Array.from({ length: 256 }, (_, i) => `provider-${i}`)
  await writeFile(path, JSON.stringify({ version: 1, disabledProviderIds: ids }))
  await store.load()
  const revision = store.getRevision()
  await store.setEnabled('another', false)
  expect(store.getRevision()).toBe(revision + 1)
  expect(store.disabledProviderIds).toHaveLength(257)
  await store.setEnabled(ids[0], true)
  expect(store.disabledProviderIds).toEqual([...ids.slice(1), 'another'].sort())
})

it('preserves committed state after a rejected rename and permits an explicit retry after repair', async () => {
  const { root, path, store } = await fixture()
  await store.setEnabled('openai', false)
  const revision = store.getRevision()
  const original = await readFile(path, 'utf8')
  const backup = join(root, 'backup')
  await rename(path, backup)
  await mkdir(path)
  const unrelated = join(root, 'unrelated.tmp')
  await writeFile(unrelated, 'keep')
  await expect(store.setEnabled('anthropic', false)).rejects.toThrow()
  expect(store.disabledProviderIds).toEqual(['openai'])
  expect(store.getRevision()).toBe(revision)
  expect((await readdir(root)).sort()).toEqual(['backup', 'pion-provider-visibility.json', 'unrelated.tmp'])
  expect(await readFile(backup, 'utf8')).toBe(original)
  expect(await readFile(unrelated, 'utf8')).toBe('keep')
  await rm(path, { recursive: true })
  await rename(backup, path)
  await store.setEnabled('anthropic', false)
  expect(store.disabledProviderIds).toEqual(['anthropic', 'openai'])
  expect(store.getRevision()).toBe(revision + 1)
  expect(JSON.parse(await readFile(path, 'utf8')).disabledProviderIds).toEqual(['anthropic', 'openai'])
  await store.shutdown()
})

it('checks the publication owner without changing the cached revision on a retired save', async () => {
  const { root, path, store } = await fixture()
  await store.setEnabled('openai', false)
  const source = await readFile(path, 'utf8')
  const revision = store.getRevision()
  let checks = 0
  await expect(store.setEnabled('anthropic', false, () => {
    if (++checks === 3) throw new Error('retired owner')
  })).rejects.toMatchObject({ message: 'JSON publication retired before commit', cause: new Error('retired owner') })
  expect(store.getRevision()).toBe(revision)
  expect(store.disabledProviderIds).toEqual(['openai'])
  expect(await readFile(path, 'utf8')).toBe(source)
  expect(await readdir(root)).toEqual(['pion-provider-visibility.json'])
  await store.setEnabled('anthropic', false)
  expect(store.disabledProviderIds).toEqual(['anthropic', 'openai'])
})

it('rejects non-file settings and changes only the explicitly supplied Pion file, not neighboring SDK fixtures', async () => {
  const { root, path, store } = await fixture()
  await mkdir(path)
  await expect(store.load()).rejects.toThrow()
  await expect(store.setEnabled('openai', false)).rejects.toThrow()
  expect((await stat(path)).isDirectory()).toBe(true)
  await rm(path, { recursive: true })
  const authPath = join(root, 'auth.json')
  const modelsPath = join(root, 'models.json')
  await writeFile(authPath, 'not-json-auth-fixture')
  await writeFile(modelsPath, 'not-json-models-fixture')
  await new ProviderVisibilityStore(path).setEnabled('openai', false)
  expect(await readFile(authPath, 'utf8')).toBe('not-json-auth-fixture')
  expect(await readFile(modelsPath, 'utf8')).toBe('not-json-models-fixture')
})
