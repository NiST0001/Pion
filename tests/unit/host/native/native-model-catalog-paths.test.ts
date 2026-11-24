import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { createNativeModelCatalog, describeNativeCatalogSdkPaths, resolveNativeCatalogSdkPaths } from '../../../../src/host/native/business/model-catalog'
import { parseAgentSidecarOptions } from '../../../../src/host/agent-sidecar-options'

const base = ['--user-data', '/isolated/profile', '--sdk-agent-dir', '/isolated/agent', '--node', '/fixed/node', '--runtime-entry', '/fixed/runtime.mjs']
describe('public catalog library path composition', () => {
  it('validates paired CLI paths without opening files and leaves read-only method permissions unchanged', () => {
    const flags = ['--catalog-coding-root', '/missing/public/coding', '--catalog-ai-root', '/missing/public/ai']
    expect(parseAgentSidecarOptions([...base, ...flags])).toMatchObject({ sdkAgentDir: '/isolated/agent', catalogSdkPaths: { codingRoot: '/missing/public/coding', aiRoot: '/missing/public/ai' } })
    expect(parseAgentSidecarOptions([...base, '--read-only', ...flags]).readOnly).toBe(true)
    for (const tail of [flags.slice(0, 2), flags.slice(2), [...flags, ...flags], ['--catalog-coding-root', 'relative', ...flags.slice(2)], ['--catalog-coding-root', '/bad\0root', ...flags.slice(2)]]) {
      expect(() => parseAgentSidecarOptions([...base, ...tail])).toThrow()
    }
    expect(() => parseAgentSidecarOptions([...base, '--read-only', '--external-opener', '/helper'])).toThrow()
  })
  it('captures an immutable pair during inert catalog construction', async () => {
    const paths = { codingRoot: '/public/coding', aiRoot: '/public/ai' }
    const copy = describeNativeCatalogSdkPaths(paths)
    paths.codingRoot = '/changed'
    expect(copy.codingRoot).toBe('/public/coding')
    expect(Object.isFrozen(copy)).toBe(true)
    expect(describeNativeCatalogSdkPaths({ codingRoot: '/app/app.asar/node_modules/coding', aiRoot: '/app/app.asar/node_modules/ai' })).toEqual({
      codingRoot: '/app/app.asar.unpacked/node_modules/coding', aiRoot: '/app/app.asar.unpacked/node_modules/ai'
    })
    expect(() => createNativeModelCatalog({ agentDir: '/isolated/agent', fixedPaths: { codingRoot: '/valid', aiRoot: 'relative' } })).toThrow()
    const catalog = createNativeModelCatalog({ agentDir: '/isolated/agent', fixedPaths: copy })
    await catalog.shutdown()
  })
  it('locates ancestor import-only packages and nested pi-ai using public package metadata only', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-catalog-resolver-'))
    try {
      const codingRoot = join(root, 'node_modules/@earendil-works/pi-coding-agent')
      const aiRoot = join(codingRoot, 'node_modules/@earendil-works/pi-ai')
      const anchor = join(root, 'standalone/deep/host.mjs')
      await mkdir(join(root, 'standalone/deep'), { recursive: true })
      for (const [path, name] of [[codingRoot, '@earendil-works/pi-coding-agent'], [aiRoot, '@earendil-works/pi-ai']]) {
        await mkdir(path, { recursive: true })
        await writeFile(join(path, 'package.json'), JSON.stringify({ name, type: 'module', version: '1.4.0', exports: { '.': { import: './index.js' } } }))
        await writeFile(join(path, 'index.js'), "throw new Error('public code must stay unopened during resolution')")
      }
      expect(await resolveNativeCatalogSdkPaths(anchor)).toEqual({ codingRoot, aiRoot })
      // These fixtures prove resolution, not actual SDK catalog compatibility.
    } finally { await rm(root, { recursive: true, force: true }) }
  })
  it('rejects version and source mismatch on explicit read before SDK module execution', async () => {
    const root = await mkdtemp(join(tmpdir(), 'pion-catalog-pin-'))
    try {
      const codingRoot = join(root, 'coding'), aiRoot = join(root, 'ai'), agentDir = join(root, 'agent')
      await Promise.all([mkdir(codingRoot), mkdir(join(aiRoot, 'dist/providers'), { recursive: true }), mkdir(agentDir)])
      await writeFile(join(agentDir, 'auth.json'), 'private sentinel remains untouched')
      const codingManifest = (version: string, name = '@earendil-works/pi-coding-agent') => writeFile(join(codingRoot, 'package.json'), JSON.stringify({ name, version }))
      const aiManifest = (version: string) => writeFile(join(aiRoot, 'package.json'), JSON.stringify({ name: '@earendil-works/pi-ai', version }))
      await codingManifest('0.0.0')
      await aiManifest('1.4.0')
      const catalog = createNativeModelCatalog({ agentDir, fixedPaths: { codingRoot, aiRoot } })
      await expect(catalog.read()).rejects.toThrow('version unsupported')
      await codingManifest('1.5.2')
      await expect(catalog.read()).rejects.toThrow('version unsupported or mismatched')
      await codingManifest('1.4.0', 'unexpected-package')
      await expect(catalog.read()).rejects.toThrow('package identity mismatch')
      await codingManifest('1.4.0')
      await writeFile(join(aiRoot, 'dist/providers/all.js'), "throw new Error('hash rejection precedes execution')")
      await expect(catalog.read()).rejects.toThrow('source mismatch')
      expect(await readFile(join(agentDir, 'auth.json'), 'utf8')).toBe('private sentinel remains untouched')
      await catalog.shutdown()
    } finally { await rm(root, { recursive: true, force: true }) }
  })
  it('maps archive public library roots to the unpacked package location', async () => {
    const source = await readFile(new URL('../../../../src/host/native/business/model-catalog.ts', import.meta.url), 'utf8')
    expect(source).toContain('app.asar.unpacked')
    expect(source).not.toMatch(/process\.env|homedir\(|ModelRuntime\.create|\.getAuth\(/u)
    const readOnly = await readFile(new URL('../../../../src/host/agent-read-only.ts', import.meta.url), 'utf8')
    expect(readOnly).not.toContain('models.snapshot')
  })
})
