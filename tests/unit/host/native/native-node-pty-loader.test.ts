import { createHash } from 'node:crypto'
import { constants } from 'node:fs'
import { join, parse } from 'node:path'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createNativePtyLoader } from '../../../../src/host/native/system/node-pty'
import { parseAgentSidecarOptions } from '../../../../src/host/agent-sidecar-options'

const fs = vi.hoisted(() => ({ lstat: vi.fn(), open: vi.fn(), readdir: vi.fn(), realpath: vi.fn() }))
vi.mock('node:fs/promises', () => fs)
const addon = vi.hoisted(() => ({ load: vi.fn() }))
vi.mock('node:module', () => ({ createRequire: () => addon.load }))
const root = join(parse(process.cwd()).root, 'private pty')
const manifestPath = join(root, 'manifest.json')
const sha256 = (bytes: Buffer) => createHash('sha256').update(bytes).digest('hex')
beforeEach(() => { vi.resetAllMocks() })

function snapshot(bytes: Buffer) {
  const stat = { isFile: () => true, size: bytes.length, dev: 1, ino: 2, mtimeMs: 3 }
  let offset = 0
  const handle = {
    stat: async () => stat,
    close: vi.fn(async () => {}),
    async read(buffer: Buffer, start: number, length: number) {
      const bytesRead = bytes.copy(buffer, start, offset, offset + length)
      offset += bytesRead
      return { bytesRead }
    },
  }
  return { stat, handle }
}

function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>(done => { resolve = done })
  return { promise, resolve }
}

describe('explicit native PTY loader', () => {
  it('does no IO at construction, shares actual pending and allows explicit retry after failure', async () => {
    const failure = new Error('manifest unavailable')
    fs.lstat.mockRejectedValue(failure)
    const load = createNativePtyLoader({ addonRoot: root, nodeExecutable: join(root, 'node') })
    expect(fs.lstat).not.toHaveBeenCalled()
    const first = load()
    expect(load()).toBe(first)
    await expect(first).rejects.toBe(failure)
    await expect(load()).rejects.toBe(failure)
    expect(fs.lstat).toHaveBeenCalledTimes(2)
    expect(fs.open).not.toHaveBeenCalled()
  })

  it('awaits manifest close and loads the ABI-compatible entry without repeated hash scans', async () => {
    const executable = Buffer.from('fixture executable bytes')
    const nativeDirectory = 'build/Release'
    const binaryNames = process.platform === 'win32' ? ['conpty.node', 'conpty_console_list.node'] : ['pty.node', 'spawn-helper']
    const manifest = JSON.stringify({
      schemaVersion: 1, entry: 'lib/index.js', nativeDirectory, packageVersion: '1.1.0',
      node: { version: process.version, modules: process.versions.modules, platform: process.platform, arch: process.arch, sha256: sha256(executable) },
      files: ['package.json', 'lib/index.js', ...binaryNames.map(name => `${nativeDirectory}/${name}`)]
        .map(path => ({ path, size: 0, sha256: sha256(Buffer.alloc(0)), executable: false })),
    })
    const firstBytes = Buffer.from(manifest + ' ')
    const firstManifest = snapshot(firstBytes)
    const changedManifest = snapshot(Buffer.from(manifest + '\n')) // same parsed manifest, different bytes
    const node = snapshot(executable)
    let currentManifest = firstManifest
    fs.lstat.mockImplementation(async (path: string) => path === manifestPath ? currentManifest.stat
      : path === root ? { isDirectory: () => true } : node.stat)
    fs.open.mockImplementation(async (path: string) => path === manifestPath ? currentManifest.handle : node.handle)
    fs.realpath.mockImplementation(async (path: string) => path)
    node.handle.close.mockImplementation(async () => { currentManifest = changedManifest })
    const closing = deferred(), release = deferred()
    firstManifest.handle.close.mockImplementation(() => { closing.resolve(); return release.promise })

    const load = createNativePtyLoader({ addonRoot: root, nodeExecutable: process.execPath, manifestSha256: sha256(firstBytes) })
    const first = load()
    try {
      await Promise.race([closing.promise, first])
      expect(fs.open).toHaveBeenCalledExactlyOnceWith(manifestPath,
        constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0))
      expect(fs.realpath).not.toHaveBeenCalled()
    } finally { release.resolve() }

    await expect(first).resolves.toBeUndefined()
    expect(addon.load).toHaveBeenCalledExactlyOnceWith(join(root, 'lib', 'index.js'))
    expect(fs.open.mock.calls.map(([path]) => path)).toEqual([manifestPath])
    expect(changedManifest.handle.close).not.toHaveBeenCalled()
    expect(fs.readdir).not.toHaveBeenCalled()
  })
})

describe('native system helper CLI', () => {
  const base = ['--user-data', root, '--sdk-agent-dir', root, '--node', join(root, 'node'), '--runtime-entry', join(root, 'runtime')]
  it('passes optional absolute helper paths without touching them', () => {
    expect(parseAgentSidecarOptions(base).nodePtyRoot).toBeUndefined()
    const result = parseAgentSidecarOptions([...base, '--node-pty-root', root, '--notification-executable', join(root, 'notify-send')])
    expect(result.nodePtyRoot).toBe(root)
    expect(result.notificationExecutable).toBe(join(root, 'notify-send'))
    expect(fs.lstat).not.toHaveBeenCalled()
  })
  it('rejects read-only helper injection, duplicates and relative paths', () => {
    for (const flag of ['--node-pty-root', '--notification-executable']) {
      expect(() => parseAgentSidecarOptions([...base, flag, root, '--read-only'])).toThrow()
      expect(() => parseAgentSidecarOptions([...base, flag, 'relative'])).toThrow()
      expect(() => parseAgentSidecarOptions([...base, flag, root, flag, root])).toThrow()
    }
  })
})
