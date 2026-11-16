import { createHash } from 'node:crypto'
import { join, parse } from 'node:path'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createNativePtyLoader } from '../../../../src/host/native/system/node-pty'
import { parseAgentSidecarOptions } from '../../../../src/host/agent-sidecar-options'

const mocks = vi.hoisted(() => ({ open: vi.fn(), factory: vi.fn(), load: vi.fn() }))
vi.mock('node:fs/promises', () => ({ open: mocks.open }))
vi.mock('../../../../scripts/native-node-pty.mjs', () => ({ createNativeNodePtyLoader: mocks.factory }))
const root = join(parse(process.cwd()).root, 'private pty')
const identity = { version: 'v22.1.0', modules: '127', platform: 'linux', arch: 'x64', sha256: 'a'.repeat(64) }
beforeEach(() => { vi.resetAllMocks(); mocks.factory.mockReturnValue(mocks.load) })

describe('explicit native PTY loader', () => {
  it('does no IO at construction and retains a failed attempt without require retries', async () => {
    const failure = new Error('manifest unavailable')
    mocks.open.mockRejectedValue(failure)
    const load = createNativePtyLoader({ addonRoot: root, nodeExecutable: join(root, 'node') })
    expect(mocks.open).not.toHaveBeenCalled()
    expect(mocks.factory).not.toHaveBeenCalled()
    const first = load()
    expect(load()).toBe(first)
    await expect(first).rejects.toBe(failure)
    await expect(load()).rejects.toBe(failure)
    expect(mocks.open).toHaveBeenCalledTimes(1)
    expect(mocks.factory).not.toHaveBeenCalled()
  })
  it('pins the identity-selecting manifest and delegates ABI and addon loading to the shared loader', async () => {
    const bytes = Buffer.from(JSON.stringify({ node: identity }))
    const close = vi.fn().mockResolvedValue(undefined)
    let offset = 0
    mocks.open.mockResolvedValue({ stat: async () => ({ isFile: () => true, size: bytes.length }), close,
      read: async (buffer: Buffer, start: number, length: number) => {
        const count = bytes.copy(buffer, start, offset, offset + length); offset += count
        return { bytesRead: count }
      } })
    const module = { spawn: vi.fn() }
    mocks.load.mockResolvedValue(module)
    const load = createNativePtyLoader({ addonRoot: root, nodeExecutable: join(root, 'node') })
    await expect(load()).resolves.toBe(module)
    expect(mocks.factory).toHaveBeenCalledWith({ addonRoot: root, nodeExecutable: join(root, 'node'), identity,
      manifestSha256: createHash('sha256').update(bytes).digest('hex') })
    expect(close).toHaveBeenCalledTimes(1)
    await load()
    expect(mocks.load).toHaveBeenCalledTimes(1)
  })
})

describe('native system helper CLI', () => {
  const base = ['--user-data', root, '--sdk-agent-dir', root, '--node', join(root, 'node'), '--runtime-entry', join(root, 'runtime')]
  it('passes optional absolute helper paths without touching them', () => {
    expect(parseAgentSidecarOptions(base).nodePtyRoot).toBeUndefined()
    const result = parseAgentSidecarOptions([...base, '--node-pty-root', root, '--notification-executable', join(root, 'notify-send')])
    expect(result.nodePtyRoot).toBe(root)
    expect(result.notificationExecutable).toBe(join(root, 'notify-send'))
    expect(mocks.open).not.toHaveBeenCalled()
  })
  it('rejects read-only helper injection, duplicates and relative paths', () => {
    for (const flag of ['--node-pty-root', '--notification-executable']) {
      expect(() => parseAgentSidecarOptions([...base, flag, root, '--read-only'])).toThrow()
      expect(() => parseAgentSidecarOptions([...base, flag, 'relative'])).toThrow()
      expect(() => parseAgentSidecarOptions([...base, flag, root, flag, root])).toThrow()
    }
  })
})
