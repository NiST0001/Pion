import { EventEmitter } from 'node:events'
import { PassThrough } from 'node:stream'
import { constants } from 'node:fs'
import { afterEach, expect, it, vi } from 'vitest'
import { readImageInputFile, readImageReferences, type ImageInputFileSystem } from '../../../../src/main/agent/image-inputs'
import { NativeSystemHelperRunner } from '../../../../src/host/native/system/helper-runner'
import { NativeSystemUrlOpener } from '../../../../src/host/native/system/system-url'
import { NativeRemoteResourceService } from '../../../../src/host/native/media/remote-resources'
import { isAllowedExternalLink } from '../../../../src/shared/external-link'

const mocks = vi.hoisted(() => ({ spawn: vi.fn() }))
vi.mock('node:child_process', () => ({ spawn: mocks.spawn }))
vi.mock('../../../../src/shared/tool-images', () => ({ inspectRasterImage: () => ({ width: 1, height: 1 }) }))
afterEach(() => { vi.useRealTimers(); vi.clearAllMocks() })
const tick = async () => { for (let n = 0; n < 6; n++) await Promise.resolve() }
function child() {
  return Object.assign(new EventEmitter(), { kill: vi.fn(() => true), stdout: new PassThrough(), stderr: new PassThrough() })
}
function filesFor(text: string) {
  const source = Buffer.from(text)
  const handle = { stat: vi.fn(async () => ({ isFile: () => true })), close: vi.fn(async () => {}),
    read: vi.fn(async (bytes: Uint8Array, offset: number, length: number, position: number) => {
      const part = source.subarray(position, position + length)
      bytes.set(part, offset); return { bytesRead: part.length }
    }) }
  const files = { realpath: vi.fn(async () => '/real/input'), lstat: vi.fn(async () => { throw new Error('No path snapshot needed') }),
    open: vi.fn(async () => handle) }
  return { handle, files: files as unknown as ImageInputFileSystem, raw: files }
}

it('uses one ordinary realpath/open/stat/read-to-EOF with no nofollow or stamp proofs', async () => {
  const h = filesFor('x'.repeat(150_000))
  expect(Buffer.from(await readImageInputFile('/selected/link', h.files)).toString()).toBe('x'.repeat(150_000))
  expect(h.raw.realpath).toHaveBeenCalledOnce()
  expect(h.raw.open).toHaveBeenCalledWith('/real/input', constants.O_RDONLY)
  expect(h.raw.lstat).not.toHaveBeenCalled()
  expect(h.handle.stat).toHaveBeenCalledOnce()
  expect(h.handle.close).toHaveBeenCalledOnce()
  expect(h.handle.read.mock.calls.every(([, , length]) => length === 64 * 1024)).toBe(true)
})

it('keeps independent image reference reads available during an original FD close', async () => {
  const first = filesFor('image-a'), next = filesFor('image-b')
  let close!: () => void
  first.handle.close.mockImplementationOnce(() => new Promise(resolve => { close = resolve }))
  const root = { cwd: '/fixture', root: '/fixture', rootIdentity: { dev: 1, ino: 1 } }
  const original = readImageReferences(root, ['a.png'], new AbortController().signal, { files: first.files })
  await tick()
  expect(first.handle.close).toHaveBeenCalledOnce()
  const other = await readImageReferences(root, ['b.png'], new AbortController().signal, { files: next.files })
  expect(other).toHaveLength(1)
  expect(next.handle.close).toHaveBeenCalledOnce()
  close()
  expect(await original).toHaveLength(1)
})

it('ends a returned close failure locally and permits another explicit read', async () => {
  const h = filesFor('text')
  h.handle.close.mockRejectedValueOnce(new Error('close returned failure'))
  await expect(readImageInputFile('/selected', h.files)).rejects.toThrow('close returned failure')
  expect(Buffer.from(await readImageInputFile('/selected', h.files)).toString()).toBe('text')
  expect(h.handle.close).toHaveBeenCalledTimes(2)
})

it('joins a late opened FD close even when its original owner check fails', async () => {
  const h = filesFor('text')
  let opened!: (value: typeof h.handle) => void, closed!: () => void
  h.raw.open.mockImplementation(() => new Promise(resolve => { opened = resolve }))
  h.handle.close.mockImplementation(() => new Promise(resolve => { closed = resolve }))
  let active = true, settled = false
  const work = readImageInputFile('/selected', h.files, () => { if (!active) throw new Error('owner retired') })
  void work.then(() => { settled = true }, () => { settled = true })
  await tick(); active = false; opened(h.handle); await tick()
  expect(h.handle.close).toHaveBeenCalledOnce()
  expect(settled).toBe(false)
  closed(); await expect(work).rejects.toThrow('owner retired')
})

it('keeps desktop helper work pending beyond the old deadlines and preserves stdout incrementally', async () => {
  vi.useFakeTimers()
  const process = child(); mocks.spawn.mockReturnValue(process)
  const runner = new NativeSystemHelperRunner(), output = vi.fn()
  let settled = false
  const work = runner.run('one', { executable: '/fixture/helper', args: [], cwd: '/', timeoutMs: 0 }, output)
  void work.then(() => { settled = true })
  process.stdout.write(Buffer.from([0xe7, 0x95])); process.stdout.write(Buffer.from([0x8c]))
  expect(output).toHaveBeenCalledWith({ stream: 'stdout', text: '界' })
  await vi.advanceTimersByTimeAsync(600_000)
  expect(settled).toBe(false); expect(process.kill).not.toHaveBeenCalled()
  process.stdout.end(); process.stderr.end(); process.emit('close', 0, null)
  expect(await work).toMatchObject({ exitCode: 0, timedOut: false, closeConfirmed: true })
})

it('cancellation joins the same original child instead of substituting a synthetic completion', async () => {
  const process = child(); mocks.spawn.mockReturnValue(process)
  const runner = new NativeSystemHelperRunner()
  const work = runner.run('one', { executable: '/fixture/helper', args: [], cwd: '/', timeoutMs: 0, captureOutput: false }, () => {})
  expect(mocks.spawn).toHaveBeenCalledWith('/fixture/helper', [], expect.objectContaining({
    shell: false, windowsHide: true, stdio: ['ignore', 'ignore', 'ignore']
  }))
  let cancelled = false
  const stopping = runner.cancel('one').then(() => { cancelled = true })
  await tick()
  expect(process.kill).toHaveBeenCalledWith('SIGTERM'); expect(cancelled).toBe(false)
  process.emit('close', null, 'SIGTERM')
  expect(await work).toMatchObject({ cancelled: true, timedOut: false })
  await stopping
})

it('has no remote header-count quota and joins the original failed HTTP request close', async () => {
  const request = Object.assign(new EventEmitter(), { maxHeadersCount: 32, end: vi.fn(), destroy: vi.fn() })
  const dispatch = vi.fn(() => request as never)
  const owner = {}, service = new NativeRemoteResourceService(owner, {
    request: dispatch
  })
  const work = service.preview(owner, { target: { cwd: '/fixture', sessionPath: null,
    sessionId: null, selectionRevision: 1 }, url: 'https://example.test/image.png' }, () => {})
  const failed = expect(work).rejects.toThrow('request failed')
  await tick()
  expect(dispatch).toHaveBeenCalledOnce()
  expect(request.maxHeadersCount).toBe(0)
  request.emit('error', new Error('ordinary HTTP error'))
  expect(service.actualPending).toBe(true)
  expect(request.destroy).toHaveBeenCalled()
  request.emit('close')
  await failed
  expect(service.actualPending).toBe(false)
  await service.shutdown()
})

it('allows long HTTP URLs and independent explicitly activated opener requests', async () => {
  const url = 'https://example.test/' + 'x'.repeat(20_000)
  expect(isAllowedExternalLink(url)).toBe(true)
  expect(isAllowedExternalLink('file:///tmp/x')).toBe(false)
  expect(isAllowedExternalLink('https://user:password@example.test/path')).toBe(true)
  let first!: (value: unknown) => void
  const pending = new Promise(resolve => { first = resolve })
  const runner = { run: vi.fn().mockReturnValueOnce(pending).mockResolvedValueOnce({ exitCode: 0,
    closeReceipt: { version: 1, boundary: 'child-and-stdio-closed' } }), cancel: vi.fn(async () => true) }
  const opener = new NativeSystemUrlOpener('/fixture/opener', () => {}, runner)
  const original = opener.openExternal(url, () => {})
  await tick()
  await opener.openExternal('http://example.test/next', () => {})
  expect(runner.run).toHaveBeenCalledTimes(2)
  expect(runner.run.mock.calls.every(([, spec]) => spec.timeoutMs === undefined)).toBe(true)
  first({ exitCode: 0, closeReceipt: { version: 1, boundary: 'child-and-stdio-closed' } })
  await original; await opener.shutdown()
})
