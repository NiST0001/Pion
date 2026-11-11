import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const hooks = vi.hoisted(() => ({
  close: async (_path: string, _mode: string) => {},
  rename: (_from: string, _to: string) => {}
}))

vi.mock('node:fs/promises', async (importOriginal) => {
  const fs = await importOriginal<typeof import('node:fs/promises')>()
  return {
    ...fs,
    open: async (path: string, mode: string, ...args: unknown[]) => {
      const file = await fs.open(path, mode, ...(args as []))
      return new Proxy(file, {
        get(target, property) {
          if (property === 'close') return async () => { await target.close(); await hooks.close(path, mode) }
          const value = Reflect.get(target, property, target)
          return typeof value === 'function' ? value.bind(target) : value
        }
      })
    }
  }
})
vi.mock('node:fs', async (importOriginal) => {
  const fs = await importOriginal<typeof import('node:fs')>()
  return { ...fs, renameSync: (from: string, to: string) => { hooks.rename(from, to); fs.renameSync(from, to) } }
})

import { permissionExecutionCategories, ToolPermissionStore } from '../../src/main/tool-permissions'

function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>((done) => { resolve = done })
  return { promise, resolve }
}
const roots: string[] = []
let root: string
let file: string
const project = '/repo/project'
const initialRules = { read: 'deny', write: 'ask', shell: 'allow', network: 'ask', external: 'ask' }
let initial: string

beforeEach(async () => {
  hooks.close = async () => {}
  hooks.rename = () => {}
  root = await mkdtemp(join(tmpdir(), 'pion-policy-transaction-'))
  roots.push(root)
  file = join(root, 'pion-tool-permissions.json')
  initial = JSON.stringify({ version: 1, projects: { '/repo': initialRules } })
  await writeFile(file, initial)
})
afterEach(async () => {
  hooks.close = async () => {}
  hooks.rename = () => {}
  await Promise.all(roots.splice(0).map((path) => rm(path, { recursive: true, force: true })))
})

describe('policy owner transactions', () => {
  it.each(['owner', 'deny'] as const)('rejects a staged grant after %s changes', async (kind) => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred()
    const resume = deferred()
    let current = true
    hooks.close = async (path, mode) => {
      if (mode === 'wx' && path.startsWith(file)) { entered.resolve(); await resume.promise }
    }
    const grant = store.allowProjectCategories(project, ['network'], () => { if (!current) throw new Error('retired') })
    await entered.promise
    let deny: Promise<unknown> | undefined
    if (kind === 'owner') current = false
    else deny = store.setPolicy(project, { network: 'deny' })
    resume.resolve()
    await expect(grant).rejects.toThrow()
    if (deny) await deny
    const persisted = JSON.parse(await readFile(file, 'utf8'))
    expect(persisted.projects[project]?.network).not.toBe('allow')
    expect(persisted.projects['/repo']).toEqual(initialRules)
    expect((await readdir(root)).some((name) => name.endsWith('.tmp'))).toBe(true)
  })

  it.each(['load', 'lease', 'beforeCommit'] as const)('rejects retired selections and ABA after %s without publishing set/reset', async boundary => {
    for (const updates of [{ write: 'deny' } as const, null]) {
      for (const aba of [false, true]) {
        const store = new ToolPermissionStore(() => root)
        const entered = deferred()
        const resume = deferred()
        let selection = { cwd: project }
        const captured = selection
        let readCloses = 0
        const lease = boundary === 'lease' ? await store.beginExecution(project, ['write'], () => {}) : undefined
        hooks.close = async (path, mode) => {
          if (path === file && mode === 'r') readCloses++
          if ((boundary === 'load' && path === file && mode === 'r' && readCloses === 1)
            || (boundary === 'beforeCommit' && mode === 'wx' && path.startsWith(file))) {
            entered.resolve()
            await resume.promise
          }
          // beginExecution already loaded the file; this read is the source check.
          if (boundary === 'lease' && path === file && mode === 'r') entered.resolve()
        }
        let settled = false
        const writing = store.setPolicy(project, updates, () => {
          if (selection !== captured) throw new Error('retired-selection')
        })
        const outcome = writing.then(() => { settled = true; return undefined }, error => { settled = true; return error })
        await entered.promise
        // Let the source-check continuation enter the real related lease wait.
        for (let i = 0; i < 8; i++) await Promise.resolve()
        selection = { cwd: '/repo/other' }
        if (aba) selection = { cwd: project }
        let drained = false
        const closing = store.shutdown().then(() => { drained = true })
        await Promise.resolve()
        expect(settled).toBe(false)
        expect(drained).toBe(false)
        expect(await readFile(file, 'utf8')).toBe(initial)
        resume.resolve()
        lease?.release()
        expect(String(await outcome)).toContain('retired-selection')
        await closing
        expect(await readFile(file, 'utf8')).toBe(initial)
        expect(store.getPolicySnapshot(project).rules.write).toBe('deny') // closed Store remains conservative
        hooks.close = async () => {}
      }
    }
  })

  it('rejects before admission and after serial recovery without stale intent or publication', async () => {
    const store = new ToolPermissionStore(() => root)
    await expect(store.setPolicy(project, { write: 'deny' }, () => { throw new Error('retired') })).rejects.toThrow('retired')
    await store.load()
    expect(store.getPolicySnapshot(project).rules.write).toBe('ask')
    const entered = deferred()
    const resume = deferred()
    hooks.close = async (path, mode) => {
      if (mode === 'wx' && path.startsWith(file)) { entered.resolve(); await resume.promise }
    }
    const first = store.setPolicy(project, { network: 'allow' })
    await entered.promise
    let current = true
    const stale = store.setPolicy(project, { write: 'deny' }, () => { if (!current) throw new Error('retired') })
    const rejected = expect(stale).rejects.toThrow('retired')
    // Ensure the second operation was admitted and is queued behind the first.
    await Promise.resolve()
    current = false
    resume.resolve()
    await first
    await rejected
    expect((await store.getPolicy(project)).rules).toEqual({ ...initialRules, network: 'allow' })
    await store.shutdown()
  })

  it('keeps successful rename authoritative when the owner retires immediately after publication', async () => {
    const store = new ToolPermissionStore(() => root)
    let current = true
    const owner = () => { if (!current) throw new Error('retired') }
    // This hook runs inside renameSync after the final guard, at the publication boundary.
    hooks.rename = () => { current = false }
    const result = await store.setPolicy(project, { network: 'allow' }, owner)
    expect(result.rules.network).toBe('allow')
    expect(store.getPolicySnapshot(project).rules.network).toBe('allow')
    expect(JSON.parse(await readFile(file, 'utf8')).projects[project].network).toBe('allow')
    await store.shutdown()
  })

  it('merges inherited denies after serialized concurrent changes', async () => {
    const store = new ToolPermissionStore(() => root)
    await Promise.all([store.setPolicy(project, { write: 'deny' }), store.setPolicy(project, { network: 'allow' })])
    expect((await store.getPolicy(project)).rules).toEqual({ ...initialRules, write: 'deny', network: 'allow' })
  })

  it('waits for the real execution lease before confirming a deny and rejects new leases and grants immediately', async () => {
    const store = new ToolPermissionStore(() => root)
    const lease = await store.beginExecution(project, ['write'], () => {})
    let completed = false
    const revoke = store.setPolicy(project, { write: 'deny' }).then(() => { completed = true })
    await expect(store.beginExecution(project, ['write'], () => {})).rejects.toThrow()
    await expect(store.allowProjectCategories(project, ['write'])).rejects.toThrow()
    expect(completed).toBe(false)
    expect(await readFile(file, 'utf8')).toBe(initial)
    lease.release()
    lease.release()
    await revoke
    expect((await store.getPolicy(project)).rules.write).toBe('deny')
  })

  it.each(['close', 'rename'] as const)('isolates unknown %s and preserves source and staging', async (failure) => {
    const store = new ToolPermissionStore(() => root)
    if (failure === 'close') hooks.close = async (_path, mode) => { if (mode === 'wx') throw new Error('close unknown') }
    else hooks.rename = () => { throw new Error('rename unknown') }
    await expect(store.setPolicy(project, { write: 'deny' })).rejects.toThrow()
    expect(await readFile(file, 'utf8')).toBe(initial)
    expect((await readdir(root)).some((name) => name.endsWith('.tmp'))).toBe(true)
    await expect(store.beginExecution(project, ['write'], () => {})).rejects.toThrow()
    await expect(store.shutdown()).rejects.toThrow('收尾未知')
  })

  it('shares categories with the generated gate for builtin, nested and replaced tools', () => {
    expect(permissionExecutionCategories('bash', { command: 'git fetch' }, project)).toEqual(['shell', 'network'])
    expect(permissionExecutionCategories('read', {}, project, { sourceInfo: { source: 'builtin' } })).toEqual(['read'])
    expect(permissionExecutionCategories('read', {}, project, { sourceInfo: { source: 'extension' } })).toEqual(['read', 'write', 'shell', 'network', 'external'])
    expect(permissionExecutionCategories('codemode', {}, project)).toHaveLength(5)
    expect(permissionExecutionCategories('pion_generate_image', { referenced_image_paths: ['a.png'] }, project)).toEqual(['network', 'write', 'read'])
  })
})
