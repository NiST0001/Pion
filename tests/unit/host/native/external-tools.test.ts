import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { ExternalTools } from '../../../../src/host/native/business/external-tools'
import { CommandRunner } from '../../../../src/main/command-runner'
import { findTool, toolCommand } from '../../../../src/main/external-tools'
import * as fs from 'node:fs/promises'

vi.mock('node:fs/promises', async original => ({ ...await original<typeof import('node:fs/promises')>() }))

afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals() })

it('reads and saves without execution, checks a draft only on demand and preserves broken settings', async () => {
  const profile = await mkdtemp(join(tmpdir(), '外部 工具-'))
  const store = new ExternalTools(profile), guard = () => {}
  const run = vi.spyOn(CommandRunner.prototype, 'run')
  try {
    expect(await store.read()).toMatchObject({ paths: {} })
    expect(await store.save({ git: process.execPath, python: '' }, guard)).toMatchObject({ paths: { git: process.execPath } })
    expect(await store.read()).toMatchObject({ paths: { git: process.execPath } })
    expect(run).not.toHaveBeenCalled()
    expect((await store.check('python', process.execPath, guard)).result).toContain(process.version)
    expect(run).toHaveBeenCalledOnce()
    expect(run.mock.calls[0][1].args).toEqual(['--version'])
    const file = join(profile, 'pion-external-tools.json')
    await writeFile(file, '{')
    await expect(store.save({}, guard)).rejects.toThrow()
    expect(await readFile(file, 'utf8')).toBe('{')
  } finally { await store.shutdown(); await rm(profile, { recursive: true, force: true }) }
})

it('Windows resolves the npm shim to its Node script and preserves shell metacharacters literally', async () => {
  const root = 'C:\\用户 目录\\AppData\\Roaming'
  const shim = `${root}\\npm\\jimeng-novel.cmd`
  const script = `${root}\\npm\\node_modules\\@fixture\\cli\\index.js`
  vi.stubGlobal('process', Object.create(process, { platform: { value: 'win32' }, env: { value: { APPDATA: root } } }))
  vi.spyOn(fs, 'access').mockImplementation(async path => { if (path !== shim && path !== script) throw new Error('missing') })
  vi.spyOn(fs, 'readFile').mockResolvedValue('"%_prog%" "%dp0%\\node_modules\\@fixture\\cli\\index.js" %*')
  expect(await findTool('jimeng-novel')).toBe(shim)
  const args = ['--prompt', 'a & b | %PATH% "中文"']
  expect(await toolCommand('jimeng-novel', shim, args)).toEqual({ executable: process.execPath, args: [script, ...args] })
})
