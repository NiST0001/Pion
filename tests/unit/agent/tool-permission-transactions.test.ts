import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'

const hooks = vi.hoisted(() => ({
  read: async (_path: string) => {},
  close: async (_path: string, _mode: string) => {},
  rename: async (_from: string, _to: string) => {}
}))

vi.mock('node:fs/promises', async (importOriginal) => {
  const fs = await importOriginal<typeof import('node:fs/promises')>()
  return {
    ...fs,
    readFile: async (...args: Parameters<typeof fs.readFile>) => {
      await hooks.read(String(args[0]))
      return fs.readFile(...args)
    },
    rename: async (from: string, to: string) => { await hooks.rename(from, to); await fs.rename(from, to) },
    open: async (path: string, mode: string, ...args: unknown[]) => {
      const file = await fs.open(path, mode, ...(args as []))
      return new Proxy(file, {
        get(target, property) {
          if (property === 'close') return async () => { try { await hooks.close(path, mode) } finally { await target.close() } }
          const value = Reflect.get(target, property, target)
          return typeof value === 'function' ? value.bind(target) : value
        }
      })
    }
  }
})

import { permissionExecutionCategories, ToolPermissionStore } from '../../../src/main/tool-permissions'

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
const staging = (path: string) => basename(path).startsWith('.pion-tool-permissions.json.tmp-')

beforeEach(async () => {
  hooks.read = async () => {}
  hooks.close = async () => {}
  hooks.rename = async () => {}
  root = await mkdtemp(join(tmpdir(), 'pion-policy-transaction-'))
  roots.push(root)
  file = join(root, 'pion-tool-permissions.json')
  initial = JSON.stringify({ version: 1, projects: { '/repo': initialRules } })
  await writeFile(file, initial)
})
afterEach(async () => {
  hooks.read = async () => {}
  hooks.close = async () => {}
  hooks.rename = async () => {}
  await Promise.all(roots.splice(0).map((path) => rm(path, { recursive: true, force: true })))
})

describe('policy owner transactions', () => {
  it.each(['owner', 'deny'] as const)('rejects a staged grant after %s changes', async kind => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred(), resume = deferred()
    let current = true
    hooks.close = async path => { if (staging(path)) { entered.resolve(); await resume.promise } }
    const grant = store.allowProjectCategories(project, ['network'], () => { if (!current) throw new Error('retired') })
    const outcome = grant.catch(error => error)
    await entered.promise
    let deny: Promise<unknown> | undefined
    if (kind === 'owner') current = false
    else deny = store.setPolicy(project, { network: 'deny' })
    resume.resolve()
    expect(await outcome).toBeInstanceOf(Error)
    if (deny) await deny
    const persisted = JSON.parse(await readFile(file, 'utf8'))
    expect(persisted.projects[project]?.network).not.toBe('allow')
    expect(persisted.projects['/repo']).toEqual(initialRules)
    // A closed, positively retired staging file is cleaned by the shared helper.
    expect((await readdir(root)).some(staging)).toBe(false)
  })

  it.each(['load', 'beforePublish'] as const)('rejects retired selections and ABA after %s without publishing set/reset', async boundary => {
    for (const updates of [{ write: 'deny' } as const, null]) {
      for (const aba of [false, true]) {
        const store = new ToolPermissionStore(() => root)
        const entered = deferred(), resume = deferred()
        let selection = { cwd: project }
        const captured = selection
        hooks.read = async path => { if (boundary === 'load' && path === file) { entered.resolve(); await resume.promise } }
        hooks.close = async path => { if (boundary === 'beforePublish' && staging(path)) { entered.resolve(); await resume.promise } }
        const writing = store.setPolicy(project, updates, () => {
          if (selection !== captured) throw new Error('retired-selection')
        })
        const outcome = writing.catch(error => error)
        await entered.promise
        selection = { cwd: '/repo/other' }
        if (aba) selection = { cwd: project }
        let drained = false
        const closing = store.shutdown().then(() => { drained = true })
        await Promise.resolve()
        expect(drained).toBe(false)
        // Do not call the intercepted readFile while the read gate is held.
        resume.resolve()
        expect(await outcome).toBeInstanceOf(Error)
        await closing
        hooks.read = async () => {}
        expect(await readFile(file, 'utf8')).toBe(initial)
        expect(store.getPolicySnapshot(project).rules.write).toBe('deny')
        hooks.close = async () => {}
      }
    }
  })

  it('rejects before admission and after serial recovery without stale intent or publication', async () => {
    const store = new ToolPermissionStore(() => root)
    await expect(store.setPolicy(project, { write: 'deny' }, () => { throw new Error('retired') })).rejects.toThrow('retired')
    await store.load()
    expect(store.getPolicySnapshot(project).rules.write).toBe('ask')
    const entered = deferred(), resume = deferred()
    hooks.close = async path => { if (staging(path)) { entered.resolve(); await resume.promise } }
    const first = store.setPolicy(project, { network: 'allow' })
    await entered.promise
    let current = true
    const stale = store.setPolicy(project, { write: 'deny' }, () => { if (!current) throw new Error('retired') })
    const rejected = expect(stale).rejects.toThrow('retired')
    current = false
    resume.resolve()
    await first
    await rejected
    expect((await store.getPolicy(project)).rules).toEqual({ ...initialRules, network: 'allow' })
    await store.shutdown()
  })

  it('keeps successful rename authoritative when the owner retires after the final publication guard', async () => {
    const store = new ToolPermissionStore(() => root)
    let current = true
    hooks.rename = async () => { current = false }
    const result = await store.setPolicy(project, { network: 'allow' }, () => { if (!current) throw new Error('retired') })
    expect(result.rules.network).toBe('allow')
    expect(store.getPolicySnapshot(project).rules.network).toBe('allow')
    expect(JSON.parse(await readFile(file, 'utf8')).projects[project].network).toBe('allow')
    await store.shutdown()
  })

  it('merges inherited denies after serialized concurrent changes', async () => {
    const store = new ToolPermissionStore(() => root)
    await Promise.all([store.setPolicy(project, { write: 'deny' }), store.setPolicy(project, { network: 'allow' })])
    expect((await store.getPolicy(project)).rules).toEqual({ ...initialRules, write: 'deny', network: 'allow' })
    // An explicit later project approval preserves an authoritative deny.
    expect((await store.allowProjectCategories(project, ['write'])).rules.write).toBe('deny')
  })

  it('publishes deny independently of execution and keeps the real lease until release', async () => {
    const store = new ToolPermissionStore(() => root)
    const lease = await store.beginExecution(project, ['write'], () => {})
    await store.setPolicy(project, { write: 'deny' })
    await expect(store.beginExecution(project, ['write'], () => {})).rejects.toThrow()
    expect((await store.allowProjectCategories(project, ['write'])).rules.write).toBe('deny')
    let drained = false
    const closing = store.shutdown().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    lease.release()
    lease.release()
    await closing
  })

  it.each(['close', 'rename'] as const)('holds the policy queue and shutdown while %s is actually pending', async boundary => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred(), resume = deferred()
    if (boundary === 'close') hooks.close = async path => { if (staging(path)) { entered.resolve(); await resume.promise } }
    else hooks.rename = async () => { entered.resolve(); await resume.promise }
    const writing = store.setPolicy(project, { write: 'deny' })
    await entered.promise
    let admitted = false, drained = false
    const next = store.beginExecution(project, ['write'], () => {}).then(() => { admitted = true }, error => error)
    const closing = store.shutdown().then(() => { drained = true })
    await Promise.resolve()
    expect(await readFile(file, 'utf8')).toBe(initial)
    expect((await readdir(root)).some(staging)).toBe(true)
    expect(admitted).toBe(false)
    expect(drained).toBe(false)
    resume.resolve()
    await writing
    expect(await next).toBeInstanceOf(Error)
    await closing
  })

  it.each(['close', 'rename'] as const)('preserves source after a settled %s rejection', async boundary => {
    const store = new ToolPermissionStore(() => root)
    const failure = new Error(`${boundary} failed`)
    // The proxy closes its real fixture FD even when the injected hook rejects.
    if (boundary === 'close') {
      hooks.close = async () => { throw failure }
    } else hooks.rename = async () => { throw failure }
    await expect(store.setPolicy(project, { write: 'deny' })).rejects.toThrow(failure.message)
    expect(await readFile(file, 'utf8')).toBe(initial)
    expect((await readdir(root)).some(staging)).toBe(boundary === 'close')
    await store.shutdown()
  })

  it('shares categories with the generated gate for builtin, nested and replaced tools', () => {
    expect(permissionExecutionCategories('bash', { command: 'git fetch' }, project)).toEqual(['shell', 'network'])
    expect(permissionExecutionCategories('read', {}, project, { sourceInfo: { source: 'builtin' } })).toEqual(['read'])
    expect(permissionExecutionCategories('read', {}, project, { sourceInfo: { source: 'extension' } })).toEqual(['read', 'write', 'shell', 'network', 'external'])
    expect(permissionExecutionCategories('codemode', {}, project)).toHaveLength(5)
    expect(permissionExecutionCategories('oneiron_generate_image', { referenced_image_paths: ['a.png'] }, project)).toEqual(['network', 'write', 'read'])
  })
})
