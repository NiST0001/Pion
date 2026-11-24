import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it } from 'vitest'
import { createNativeModelCatalog, resolveNativeCatalogSdkPaths } from '../../../../src/host/native/business/model-catalog'
import { checkSdkCatalog } from '../../../../src/host/native/business/sdk-catalog-pins.mjs'

it('reads the installed SDK catalog with an isolated metadata-only override', async () => {
  const agentDir = await mkdtemp(join(tmpdir(), 'pion-catalog-sdk-'))
  try {
    const fixedPaths = await resolveNativeCatalogSdkPaths(import.meta.url)
    const catalog = createNativeModelCatalog({ agentDir, fixedPaths })
    try {
      const builtin = await catalog.read()
      const model = builtin.models.find(item => item.provider === 'anthropic')
      expect(model).toBeDefined()
      const fixture = { providers: { anthropic: { modelOverrides: { [model!.id]: { name: 'Fixture override', cost: { input: 123 } } } } } }
      const configPath = join(agentDir, 'models.json')
      await writeFile(configPath, `// synthetic metadata fixture\n${JSON.stringify(fixture)}`)
      const configured = await catalog.read()
      expect(configured.models.find(item => item.provider === 'anthropic' && item.id === model!.id)).toMatchObject({
        name: 'Fixture override', cost: { ...model!.cost, input: 123 }
      })
      expect(configured.providers.every(item => item.configured === 'unknown')).toBe(true)
      await writeFile(configPath, '{"providers":false}')
      await expect(catalog.read()).rejects.toThrow('Model configuration invalid')
    } finally { await catalog.shutdown() }
  } finally { await rm(agentDir, { recursive: true, force: true }) }
})

it('rejects a modified schema input in a packaging snapshot before import', async () => {
  const roots = await resolveNativeCatalogSdkPaths(import.meta.url)
  const { readFile } = await import('node:fs/promises')
  await expect(checkSdkCatalog(roots, '0.0.0')).rejects.toThrow('version unsupported or mismatched')
  await expect(checkSdkCatalog(roots, undefined, path => path.endsWith('providers/model-schema.js')
    ? Promise.resolve(Buffer.from('changed schema bytes')) : readFile(path))).rejects.toThrow('source mismatch: providers/model-schema.js')
})
