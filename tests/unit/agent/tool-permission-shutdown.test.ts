import { beforeEach, describe, expect, it, vi } from 'vitest'
import { join } from 'node:path'

const fs = vi.hoisted(() => ({
  files: new Map<string, string>(),
  onRead: async (_path: string) => {},
  onWrite: async (_path: string) => {},
  onClose: async (_path: string, _mode: string) => {},
  onRename: (_from: string, _to: string) => {},
  opens: 0
}))

vi.mock('node:fs/promises', () => ({
  mkdir: async () => undefined,
  readFile: async (path: string) => {
    fs.opens++
    if (!fs.files.has(path)) throw Object.assign(new Error('missing'), { code: 'ENOENT' })
    await fs.onRead(path)
    return fs.files.get(path)
  },
  writeFile: async (path: string, content: string) => { await fs.onWrite(path); fs.files.set(path, content) },
  unlink: async (path: string) => { fs.files.delete(path) },
  open: async (path: string, mode: string) => {
    fs.opens++
    if (mode === 'r' && !fs.files.has(path)) throw Object.assign(new Error('missing'), { code: 'ENOENT' })
    if (mode === 'wx') {
      if (fs.files.has(path)) throw Object.assign(new Error('exists'), { code: 'EEXIST' })
      fs.files.set(path, '')
    }
    return {
      readFile: async () => { await fs.onRead(path); return fs.files.get(path) },
      writeFile: async (content: string) => { await fs.onWrite(path); fs.files.set(path, content) },
      sync: async () => {},
      close: async () => { await fs.onClose(path, mode) }
    }
  },
  rename: async (from: string, to: string) => {
    fs.onRename(from, to)
    fs.files.set(to, fs.files.get(from)!)
    fs.files.delete(from)
  }
}))

vi.mock('node:fs', async (importOriginal) => {
  const original = await importOriginal<typeof import('node:fs')>()
  return {
    ...original,
    renameSync: (from: string, to: string) => {
      fs.onRename(from, to)
      fs.files.set(to, fs.files.get(from)!)
      fs.files.delete(from)
    }
  }
})

import { ToolPermissionStore } from '../../../src/main/tool-permissions'

const root = join('/mock', 'profile')
const source = join(root, 'pion-tool-permissions.json')
const extension = join(root, 'runtime', 'pion-tool-permission-extension.ts')
const initial = JSON.stringify({ version: 1, projects: {} })

function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>((done) => { resolve = done })
  return { promise, resolve }
}

beforeEach(() => {
  fs.files.clear()
  fs.files.set(source, initial)
  fs.onRead = async () => {}
  fs.onWrite = async () => {}
  fs.onClose = async () => {}
  fs.onRename = () => {}
  fs.opens = 0
})

describe('tool permission shutdown', () => {
  it('registers before starting I/O, shares shutdown, rejects all new external operations', async () => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred()
    const release = deferred()
    fs.onRead = async () => { entered.resolve(); await release.promise }
    const loading = store.load()
    expect(store.load()).toBe(loading)
    const stopping = store.shutdown()
    expect(store.shutdown()).toBe(stopping)
    await entered.promise
    let stopped = false
    void stopping.then(() => { stopped = true })
    const opens = fs.opens
    await expect(store.load()).rejects.toThrow('已关闭')
    await expect(store.getPolicy('/project')).rejects.toThrow('已关闭')
    await expect(store.setPolicy('/project', null)).rejects.toThrow('已关闭')
    await expect(store.allowProjectCategories('/project', ['read'])).rejects.toThrow('已关闭')
    await expect(store.ensureExtension()).rejects.toThrow('已关闭')
    expect(fs.opens).toBe(opens)
    expect(stopped).toBe(false)
    release.resolve()
    await loading
    await stopping
    expect(Object.values(store.getPolicySnapshot('/project').rules)).toEqual(Array(5).fill('deny'))
  })

  it('waits for the actual readFile promise, including its internal close', async () => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred()
    const release = deferred()
    fs.onRead = async () => { entered.resolve(); await release.promise }
    const reading = store.getPolicy('/project')
    await entered.promise
    const stopping = store.shutdown()
    let stopped = false
    void stopping.then(() => { stopped = true })
    await Promise.resolve()
    expect(stopped).toBe(false)
    release.resolve()
    await reading
    await stopping
  })

  it('drains both admitted writes in queue after shutdown, including their internal reads', async () => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred()
    const release = deferred()
    let writes = 0
    fs.onWrite = async () => { if (++writes === 1) { entered.resolve(); await release.promise } }
    const first = store.setPolicy('/project', { write: 'ask' })
    const second = store.allowProjectCategories('/project', ['network'])
    await entered.promise
    const stopping = store.shutdown()
    let stopped = false
    void stopping.then(() => { stopped = true })
    await Promise.resolve()
    expect(stopped).toBe(false)
    expect(writes).toBe(1)
    release.resolve()
    await Promise.all([first, second, stopping])
    expect(writes).toBe(2)
    expect(JSON.parse(fs.files.get(source)!).projects['/project']).toMatchObject({ write: 'ask', network: 'allow' })
  })

  it('waits for admitted extension writeFile materialization', async () => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred()
    const release = deferred()
    fs.onWrite = async path => {
      if (path === extension) { entered.resolve(); await release.promise }
    }
    const materializing = store.ensureExtension()
    await entered.promise
    const stopping = store.shutdown()
    let stopped = false
    void stopping.then(() => { stopped = true })
    await Promise.resolve()
    expect(stopped).toBe(false)
    release.resolve()
    expect(await materializing).toBe(extension)
    await stopping
    expect(fs.files.has(extension)).toBe(true)
  })

  it.each(['write', 'close', 'rename'] as const)('preserves source after ordinary %s failure and allows an explicit retry', async (failure) => {
    const store = new ToolPermissionStore(() => root)
    const error = new Error(failure)
    if (failure === 'write') fs.onWrite = async () => { throw error }
    if (failure === 'close') fs.onClose = async (_path, mode) => { if (mode === 'wx') throw error }
    if (failure === 'rename') fs.onRename = () => { throw error }
    await expect(store.setPolicy('/project', { write: 'ask' })).rejects.toBe(error)
    expect(fs.files.get(source)).toBe(initial)
    expect([...fs.files.keys()].some(path => path.includes('.pion-tool-permissions.json.tmp-'))).toBe(failure === 'close')
    fs.onWrite = async () => {}
    fs.onClose = async () => {}
    fs.onRename = () => {}
    await expect(store.setPolicy('/project', { write: 'ask' })).resolves.toMatchObject({ rules: { write: 'ask' } })
    await store.shutdown()
  })

  it('latches explicit closeUnknown and waits for the real leases before rejecting shutdown with the same error', async () => {
    const store = new ToolPermissionStore(() => root)
    const first = await store.beginExecution('/project', ['read'], () => {})
    const second = await store.beginExecution('/project', ['write'], () => {})
    const failure = Object.assign(new Error('staging close unknown'), { closeUnknown: true })
    fs.onClose = async (_path, mode) => { if (mode === 'wx') throw failure }
    try {
      await expect(store.setPolicy('/project', { write: 'ask' })).rejects.toBe(failure)
      fs.onClose = async () => {}
      const opens = fs.opens
      await expect(store.getPolicy('/project')).rejects.toBe(failure)
      await expect(store.setPolicy('/project', { write: 'ask' })).rejects.toBe(failure)
      expect(fs.opens).toBe(opens)
      expect(fs.files.get(source)).toBe(initial)

      const stopping = store.shutdown()
      const settled = vi.fn()
      const observed = stopping.then(settled, settled)
      expect(store.shutdown()).toBe(stopping)
      first.release()
      await new Promise<void>(resolve => setImmediate(resolve))
      expect(settled).not.toHaveBeenCalled()
      second.release()
      await observed
      await expect(stopping).rejects.toBe(failure)
    } finally {
      first.release()
      second.release()
    }
  })

  it('holds shutdown and queued operations while the staging FD close is actually pending', async () => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred(), release = deferred()
    fs.onClose = async (_path, mode) => {
      if (mode === 'wx') { entered.resolve(); await release.promise }
    }
    const writing = store.setPolicy('/project', { write: 'ask' })
    await entered.promise
    const queued = store.getPolicy('/project')
    let stopped = false, read = false
    void queued.then(() => { read = true })
    const stopping = store.shutdown().then(() => { stopped = true })
    await Promise.resolve()
    expect(stopped).toBe(false)
    expect(read).toBe(false)
    expect(fs.files.get(source)).toBe(initial)
    await expect(store.beginExecution('/project', ['write'], () => {})).rejects.toThrow('已关闭')
    release.resolve()
    await Promise.all([writing, queued, stopping])
  })
})
