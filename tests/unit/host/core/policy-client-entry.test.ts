import { readFile, mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { build } from 'esbuild'
import { expect, it } from 'vitest'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { parseDesktopJson } from '../../../../src/shared/desktop-protocol/handshake'

it('accepts escaped business text within its frame budget without enlarging handshake parsing', () => {
  const message = '\\'.repeat(9000)
  const text = JSON.stringify({ kind: 'request', id: 1, method: 'agent.send', params: { message } })
  expect(text.length).toBeGreaterThan(16384)
  expect(parseDesktopJson(text).ok).toBe(false)
  expect(parseAgentRequest(text).params).toEqual({ message })
  expect(() => parseAgentRequest(JSON.stringify({ kind: 'request', id: 2, method: 'agent.send', params: { message: 'x'.repeat(12001) } }))).toThrow()
})

it('preserves the generated gate API at the actual configured policy-client entry', async () => {
  const config = await readFile('electron.vite.config.ts', 'utf8')
  const entry = /'policy-client':\s*'([^']+)'/.exec(config)?.[1]
  expect(entry).toBe('src/host/policy-client.ts')
  expect(config).toContain("preserveEntrySignatures: 'strict'")
  const root = await mkdtemp(join(tmpdir(), 'pion-policy-entry-'))
  try {
    const target = join(root, 'policy-client.mjs')
    await build({ entryPoints: [resolve(entry!)], outfile: target, bundle: true, platform: 'node', format: 'esm', packages: 'external', logLevel: 'silent' })
    const module = await import(/* @vite-ignore */ pathToFileURL(target).href)
    expect(typeof module.recordPermissionIntent).toBe('function')
    expect(typeof module.takePermissionIntent).toBe('function')
  } finally { await rm(root, { recursive: true, force: true }) }
})
