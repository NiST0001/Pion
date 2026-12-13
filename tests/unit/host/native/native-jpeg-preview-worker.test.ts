import { Buffer } from 'node:buffer'
import { EventEmitter } from 'node:events'
import { describe, expect, it, vi } from 'vitest'
import { NativeJpegPreviewWorker } from '../../../../src/host/native/media/jpeg-preview-worker'

const mock = vi.hoisted(() => ({ spawn: vi.fn() }))
vi.mock('node:child_process', () => ({ spawn: mock.spawn }))
function childFixture() {
  const writes: Array<(error?: Error) => void> = []
  let ended = () => {}
  const stdin = Object.assign(new EventEmitter(), {
    write: vi.fn((_bytes: Buffer, callback: (error?: Error) => void) => { writes.push(callback); return true }),
    end: vi.fn((callback: () => void) => { ended = callback })
  })
  const child = Object.assign(new EventEmitter(), {
    stdin, stdout: new EventEmitter(), stderr: new EventEmitter(), kill: vi.fn(() => true)
  })
  return {
    child,
    finishInput: () => { for (const callback of writes.splice(0)) callback(); ended() },
    close: (code = 0) => {
      child.stdin.emit('close'); child.stdout.emit('end'); child.stdout.emit('close'); child.stderr.emit('close')
      child.emit('close', code, null)
    }
  }
}
function receipt(source: Uint8Array, size = 33) {
  // Full PNG verification belongs to NativeAttachmentPreviewService.
  const png = Buffer.alloc(size)
  Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]).copy(png)
  png.writeUInt32BE(1, 16); png.writeUInt32BE(1, 20)
  const header = Buffer.alloc(20); header.write('PJP1'); header.writeUInt32BE(source.length, 4)
  header.writeUInt32BE(1, 8); header.writeUInt32BE(1, 12); header.writeUInt32BE(png.length, 16)
  return Buffer.concat([header, png])
}
const guard = () => {}
const source = Uint8Array.from([255, 216, 255, 217])

describe('NativeJpegPreviewWorker private process lifetime', () => {
  it('requires an explicit absolute executable and exact owner without PATH fallback', () => {
    mock.spawn.mockReset()
    const owner = {}
    expect(() => new NativeJpegPreviewWorker(owner, 'pion')).toThrow('path')
    expect(() => new NativeJpegPreviewWorker(owner).encode(owner, source, guard)).toThrow('unsupported')
    expect(() => new NativeJpegPreviewWorker(owner, '/native/pion').encode({}, source, guard)).toThrow('owner')
    expect(mock.spawn).not.toHaveBeenCalled()
  })
  it('publishes only after actual child/stdio and all input callbacks close', async () => {
    const fixture = childFixture(); mock.spawn.mockReturnValue(fixture.child)
    const owner = {}, helper = new NativeJpegPreviewWorker(owner, '/native/pion')
    const operation = helper.encode(owner, source, guard)
    let settled = false; void operation.then(() => { settled = true })
    await Promise.resolve()
    expect(mock.spawn).toHaveBeenLastCalledWith('/native/pion', ['--jpeg-preview-worker'], expect.objectContaining({ env: {}, stdio: ['pipe', 'pipe', 'pipe'] }))
    fixture.child.stderr.emit('data', Buffer.from('ordinary diagnostic'))
    expect(fixture.child.kill).not.toHaveBeenCalled()
    fixture.child.stdout.emit('data', receipt(source))
    fixture.close()
    await Promise.resolve(); expect(settled).toBe(false)
    const next = childFixture()
    mock.spawn.mockReturnValueOnce(next.child)
    const queued = helper.encode(owner, source, guard)
    await Promise.resolve()
    expect(next.child.stdin.write).not.toHaveBeenCalled()
    fixture.finishInput()
    expect((await operation).length).toBe(33)
    await Promise.resolve()
    expect(next.child.stdin.write).toHaveBeenCalledTimes(2)
    next.child.stdout.emit('data', receipt(source))
    next.finishInput(); next.close()
    expect((await queued).length).toBe(33)
    await helper.shutdown()
  })
  it('retirement requests kill yet shutdown retains the real slot until close', async () => {
    const fixture = childFixture(); mock.spawn.mockReturnValue(fixture.child)
    const owner = {}, helper = new NativeJpegPreviewWorker(owner, '/native/pion')
    const operation = helper.encode(owner, source, guard)
    const rejected = expect(operation).rejects.toThrow('failed')
    await Promise.resolve()
    let shutdownClosed = false
    const shutdown = helper.shutdown().then(() => { shutdownClosed = true })
    expect(fixture.child.kill).toHaveBeenCalledWith('SIGKILL')
    fixture.finishInput()
    fixture.child.emit('exit', null, 'SIGKILL')
    await Promise.resolve(); expect(shutdownClosed).toBe(false)
    fixture.close(1)
    await rejected; await shutdown
    expect(shutdownClosed).toBe(true)
  })
  it('has no output-byte or twelve-second host cap and still joins the real callbacks', async () => {
    vi.useFakeTimers()
    try {
      const fixture = childFixture(); mock.spawn.mockReset().mockReturnValue(fixture.child)
      const owner = {}, helper = new NativeJpegPreviewWorker(owner, '/native/pion')
      const operation = helper.encode(owner, source, guard)
      await Promise.resolve()
      fixture.child.stdout.emit('data', receipt(source, 1024 * 1024 + 21))
      await vi.advanceTimersByTimeAsync(600_000)
      expect(fixture.child.kill).not.toHaveBeenCalled()
      let current = true
      const queued = helper.encode(owner, source, () => { if (!current) throw new Error('retired selection') })
      current = false
      fixture.finishInput(); fixture.close()
      await expect(queued).rejects.toThrow('retired selection')
      expect((await operation).length).toBe(1024 * 1024 + 21)
      expect(mock.spawn).toHaveBeenCalledTimes(1)
      await helper.shutdown()
    } finally { vi.useRealTimers() }
  })
})
