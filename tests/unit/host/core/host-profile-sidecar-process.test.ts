import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { build } from 'esbuild'
import { expect, it } from 'vitest'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

it('runs the SDK-free entry over real child pipes with contention, persistent settings and actual close receipts', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-profile-process-'))
  type Fixture = { child: ChildProcessWithoutNullStreams; closed: Promise<number | null>; peer: ProfilePipePeer; stderr(): string }
  const processes: Fixture[] = []
  function start(entry: string, profile: string): Fixture {
    const child = spawn(process.execPath, [entry, '--user-data', profile], { stdio: ['pipe', 'pipe', 'pipe'], shell: false })
    let stderr = ''
    child.stderr.on('data', chunk => { stderr += String(chunk) })
    const closed = new Promise<number | null>((resolve, reject) => {
      child.once('error', reject)
      child.once('close', code => resolve(code))
    })
    void closed.catch(() => {})
    const result = { child, closed, peer: new ProfilePipePeer(child.stdout, child.stdin), stderr: () => stderr }
    processes.push(result)
    return result
  }
  try {
    const entry = join(root, 'profile-sidecar.mjs')
    await build({ entryPoints: [resolve('src/host/profile-sidecar.ts')], outfile: entry,
      bundle: true, packages: 'external', platform: 'node', format: 'esm', target: 'node22', logLevel: 'silent' })
    const bundle = await readFile(entry, 'utf8')
    expect(bundle).not.toMatch(/(?:from\s*|import\s*\(|require\s*\()\s*["'](?:electron|@earendil-works\/pi-coding-agent)/)
    const profile = join(root, 'profile')
    const first = start(entry, profile)
    await first.peer.handshake()
    const auth = join(profile, 'auth.json')
    await writeFile(auth, 'synthetic credential sentinel; preserve unchanged')
    await first.peer.send({ kind: 'request', id: 1, method: 'theme.set', params: 'division-dark' })
    expect(await first.peer.next()).toMatchObject({ ok: true, value: 'division-dark' })
    expect(await first.peer.next()).toMatchObject({ kind: 'event', sequence: 1 })
    const second = start(entry, profile)
    await expect(second.peer.handshake()).rejects.toThrow()
    expect(await second.closed).toBe(1)
    await first.peer.send({ kind: 'request', id: 2, method: 'control.status', params: null })
    expect(await first.peer.next()).toMatchObject({ ok: true, value: { agentEnabled: false } })
    await first.peer.send({ kind: 'shutdown' })
    expect(await first.peer.next()).toEqual({ kind: 'stopped' })
    expect(await first.closed).toBe(0)
    const next = start(entry, profile)
    await next.peer.handshake()
    await next.peer.send({ kind: 'request', id: 1, method: 'theme.get', params: null })
    expect(await next.peer.next()).toMatchObject({ ok: true, value: 'division-dark' })
    await next.peer.send({ kind: 'shutdown' })
    expect(await next.peer.next()).toEqual({ kind: 'stopped' })
    expect(await next.closed).toBe(0)
    expect(await readFile(auth, 'utf8')).toBe('synthetic credential sentinel; preserve unchanged')
    expect(first.stderr()).toBe('')
    expect(next.stderr()).toBe('')
  } finally {
    // Exact synthetic children only; no product worker, user profile or SDK participates.
    for (const { child } of processes) if (child.exitCode === null && child.signalCode === null) child.kill('SIGTERM')
    await Promise.allSettled(processes.map(process => process.closed))
    await rm(root, { recursive: true, force: true })
  }
}, 20_000)
