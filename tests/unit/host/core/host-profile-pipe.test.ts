import { PassThrough, Writable } from 'node:stream'
import { encodeFrame } from '../../../../src/host/frame-codec'
import { mkdtemp, lstat, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { serveProfilePipe } from '../../../../src/host/profile-pipe'
import { openProfileService } from '../../../../src/host/profile-service'
import { parseProfileRequest, PROFILE_HELLO } from '../../../../src/shared/desktop-protocol/profile'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

const roots: string[] = []
async function root() { const path = await mkdtemp(join(tmpdir(), 'pion-profile-pipe-')); roots.push(path); return path }
afterEach(async () => { await Promise.all(roots.splice(0).map(path => rm(path, { recursive: true, force: true }))) })

it('negotiates both ways, persists through domain stores, emits real changes and closes before stopped', async () => {
  const path = await root(), input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input)
  const marker = join(path, '.pion-profile-writer.lock')
  await writeFile(marker, 'existing marker\n')
  const server = serveProfilePipe(input, output, path)
  void server.catch(() => {})
  try {
    await peer.handshake()
    await peer.send({ kind: 'request', id: 1, method: 'theme.set', params: 'division-dark' })
    expect(await peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true, value: 'division-dark' })
    expect(await peer.next()).toMatchObject({ kind: 'event', sequence: 1, causeId: 1, topic: 'theme.changed' })
    expect(JSON.parse(await readFile(join(path, 'pion-theme.json'), 'utf8'))).toBe('division-dark')
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
    expect(await readFile(marker, 'utf8')).toBe('existing marker\n')
  } finally { input.destroy(); await server.catch(() => {}) }
})

it('rejects duplicate request identities instead of replaying a mutation', async () => {
  const path = await root(), input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input)
  const server = serveProfilePipe(input, output, path)
  void server.catch(() => {})
  await peer.handshake()
  await peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
  expect(await peer.next()).toMatchObject({ id: 1, ok: true })
  await peer.send({ kind: 'request', id: 1, method: 'theme.set', params: 'division-dark' })
  await expect(server).rejects.toThrow('identity reused')
  await expect(lstat(join(path, 'pion-theme.json'))).rejects.toMatchObject({ code: 'ENOENT' })
})

it('closes an otherwise idle connection when its output pipe closes', async () => {
  const path = await root(), input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input)
  const server = serveProfilePipe(input, output, path)
  void server.catch(() => {})
  await peer.handshake()
  output.destroy()
  await expect(server).rejects.toThrow()
  expect(input.destroyed).toBe(true)
  await expect(lstat(join(path, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
})

it('keeps a slow Store load on its original pending owner without a handshake deadline', async () => {
  vi.useFakeTimers()
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input)
  let finish!: () => void, entered!: () => void
  const loading = new Promise<void>(resolve => { finish = resolve })
  const started = new Promise<void>(resolve => { entered = resolve })
  const service = { retire: vi.fn(), shutdown: vi.fn(async () => {}), request: vi.fn(async () => null) }
  const open = vi.fn<typeof openProfileService>().mockImplementation(async () => { entered(); await loading; return service })
  const server = serveProfilePipe(input, output, '/fixture/unused-profile', open)
  const observed = server.catch(error => error)
  try {
    const handshake = peer.handshake()
    await started
    await vi.advanceTimersByTimeAsync(6000)
    expect(input.destroyed).toBe(false)
    expect(service.shutdown).not.toHaveBeenCalled()
    finish()
    await handshake
    await peer.send({ kind: 'shutdown' })
    expect(await peer.next()).toEqual({ kind: 'stopped' })
    await server
  } finally {
    finish()
    input.destroy()
    await observed
    vi.useRealTimers()
  }
})

it('accepts large extension fields throughout the private profile protocol', async () => {
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input)
  const service = { retire: vi.fn(), shutdown: vi.fn(async () => {}), request: vi.fn(async () => 'division-dark') }
  const open = vi.fn<typeof openProfileService>().mockResolvedValue(service)
  const server = serveProfilePipe(input, output, '/fixture/unused-profile', open)
  const future = 'x'.repeat(20_000)
  await peer.send({ ...JSON.parse(PROFILE_HELLO), future })
  await peer.next(); await peer.next()
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['control', 'profile-settings'], future })
  expect(await peer.next()).toMatchObject({ kind: 'ready' })
  await peer.send({ kind: 'request', id: 1, method: 'theme.get', params: null, future })
  expect(await peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true })
  await peer.send({ kind: 'shutdown', future })
  expect(await peer.next()).toEqual({ kind: 'stopped' })
  await server
})

it('requires the negotiated protocol version before opening a profile', async () => {
  const path = join(await root(), 'unopened'), input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input)
  const open = vi.fn<typeof openProfileService>()
  const server = serveProfilePipe(input, output, path, open)
  void server.catch(() => {})
  await peer.text(PROFILE_HELLO)
  await peer.next(); await peer.next()
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 1, families: ['control', 'profile-settings'] })
  await expect(server).rejects.toThrow('acknowledgement')
  expect(open).not.toHaveBeenCalled()
  await expect(lstat(path)).rejects.toMatchObject({ code: 'ENOENT' })
})

it('retires a disconnected owner without releasing a real pending operation or publishing late output', async () => {
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input)
  let finish!: (value: unknown) => void, enter!: () => void
  const pending = new Promise(resolve => { finish = resolve })
  const entered = new Promise<void>(resolve => { enter = resolve })
  const service = { retire: vi.fn(), shutdown: vi.fn(async () => {}), request: vi.fn(async () => { enter(); return pending }) }
  const open = vi.fn<typeof openProfileService>().mockResolvedValue(service)
  const server = serveProfilePipe(input, output, await root(), open)
  const observed = server.catch(error => error)
  await peer.handshake()
  await peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
  await entered
  input.destroy()
  await new Promise(resolve => setImmediate(resolve))
  expect(service.retire).toHaveBeenCalled()
  expect(service.shutdown).not.toHaveBeenCalled()
  finish('late result')
  expect(await observed).toBeInstanceOf(Error)
  expect(service.shutdown).toHaveBeenCalledOnce()
})

it.each(['utf8', 'oversize', 'truncated'] as const)('rejects %s framing before admitting profile I/O', async kind => {
  const path = join(await root(), 'unopened'), input = new PassThrough(), output = new PassThrough()
  const open = vi.fn<typeof openProfileService>().mockRejectedValue(new Error('unexpected profile admission'))
  const server = serveProfilePipe(input, output, path, open)
  void server.catch(() => {})
  if (kind === 'utf8') input.write(Buffer.from([0, 0, 0, 2, 0xc3, 0x28]))
  else if (kind === 'oversize') input.write(Buffer.from([1, 0, 0, 1]))
  else input.end(Buffer.from([0, 0]))
  await expect(server).rejects.toThrow()
  expect(open).not.toHaveBeenCalled()
  await expect(lstat(path)).rejects.toMatchObject({ code: 'ENOENT' })
})

it('holds one real blocked write without dispatching a buffered acknowledgement', async () => {
  const input = new PassThrough()
  let entered!: () => void, release!: () => void
  const writing = new Promise<void>(resolve => { entered = resolve })
  const output = new Writable({ write(_chunk, _encoding, callback) { release = () => callback(); entered() } })
  const open = vi.fn<typeof openProfileService>().mockRejectedValue(new Error('unexpected profile admission'))
  const server = serveProfilePipe(input, output, await root(), open)
  const result = server.catch(error => error)
  input.write(Buffer.concat([
    Buffer.from(encodeFrame(Buffer.from(PROFILE_HELLO), 16_384)),
    Buffer.from(encodeFrame(Buffer.from(JSON.stringify({ kind: 'desktop-accept', major: 1, minor: 0, families: ['control', 'profile-settings'] })), 16_384))
  ]))
  await writing
  expect(open).not.toHaveBeenCalled()
  let ended = false
  void result.then(() => { ended = true })
  input.destroy()
  await new Promise(resolve => setImmediate(resolve))
  expect(ended).toBe(false)
  release()
  expect(await result).toBeInstanceOf(Error)
  expect(open).not.toHaveBeenCalled()
})

it.each([
  '{"kind":"request","id":1,"id":2,"method":"control.status","params":null}',
  '{"kind":"request","id":1,"method":"agent.send","params":null}',
  '{"kind":"request","id":1,"method":"theme.get","params":{"path":"/arbitrary"}}',
  '{"kind":"request","id":1,"method":"questions.set","params":{"timeoutMinutes":"slow"}}'
])('rejects malformed or unsupported business input: %s', text => {
  expect(() => parseProfileRequest(text)).toThrow()
})
