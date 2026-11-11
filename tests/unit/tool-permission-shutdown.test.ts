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

import { ToolPermissionStore } from '../../src/main/tool-permissions'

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

  it('waits for the real read close even after the data arrives', async () => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred()
    const release = deferred()
    fs.onClose = async (_path, mode) => { if (mode === 'r') { entered.resolve(); await release.promise } }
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

  it('waits for admitted extension materialization and its close', async () => {
    const store = new ToolPermissionStore(() => root)
    const entered = deferred()
    const release = deferred()
    fs.onClose = async (path, mode) => {
      if (mode === 'wx' && path.startsWith(extension)) { entered.resolve(); await release.promise }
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

  it.each(['write', 'close', 'rename'] as const)('retains source and recovery temp and rejects shutdown after %s failure', async (failure) => {
    const store = new ToolPermissionStore(() => root)
    const error = new Error(failure)
    if (failure === 'write') fs.onWrite = async () => { throw error }
    if (failure === 'close') fs.onClose = async (_path, mode) => { if (mode === 'wx') throw error }
    if (failure === 'rename') fs.onRename = () => { throw error }
    await expect(store.setPolicy('/project', { write: 'ask' })).rejects.toThrow(failure)
    expect(fs.files.get(source)).toBe(initial)
    expect([...fs.files.keys()].some((path) => path.startsWith(source + '.') && path.endsWith('.tmp'))).toBe(true)
    const stopping = store.shutdown()
    await expect(stopping).rejects.toThrow('收尾未知')
    expect(store.shutdown()).toBe(stopping)
  })

  it('keeps close uncertainty sticky for reads, including an ENOENT-shaped close error', async () => {
    const store = new ToolPermissionStore(() => root)
    fs.onClose = async () => { throw Object.assign(new Error('close'), { code: 'ENOENT' }) }
    await expect(store.getPolicy('/project')).rejects.toThrow('工具权限配置')
    await expect(store.setPolicy('/project', null)).rejects.toThrow()
    expect(fs.files.get(source)).toBe(initial)
    await expect(store.shutdown()).rejects.toThrow('收尾未知')
  })
})
