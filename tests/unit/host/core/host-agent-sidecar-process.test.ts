import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process'
import { lstat, mkdir, mkdtemp, readFile, readdir, realpath, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { build } from 'esbuild'
import { expect, it } from 'vitest'
import { AGENT_HELLO } from '../../../../src/shared/desktop-protocol/agent'
import { FrameDecoder, encodeFrame } from '../../../../src/host/frame-codec'

const AGENT_FRAME_BYTES = 1024 * 1024

type Message = Record<string, any>

// One reader preserves asynchronous events while independently matching RPC replies.
class AgentPeer {
  private messages: Message[] = []
  private listeners: (() => void)[] = []
  private failure?: Error
  private nextId = 0
  readonly wire: { text(text: string): Promise<void>; send(value: unknown): Promise<void> }
  constructor(child: ChildProcessWithoutNullStreams) {
    const decoder = new FrameDecoder(AGENT_FRAME_BYTES)
    const fail = (error: Error) => {
      this.failure ??= error
      for (const wake of this.listeners.splice(0)) wake()
    }
    child.stdout.on('data', (chunk: Buffer) => {
      try {
        let offset = 0
        while (offset < chunk.length) {
          const result = decoder.read(chunk.subarray(offset)); offset += result.bytesRead
          if (!result.frame) continue
          if (this.messages.length >= 1000) throw new Error('fixture message budget exceeded')
          this.messages.push(JSON.parse(Buffer.from(result.frame).toString('utf8')))
          for (const wake of this.listeners.splice(0)) wake()
        }
      } catch (error) { fail(error as Error) }
    })
    child.stdout.on('end', () => fail(new Error('fixture stdout ended')))
    child.stdout.on('error', fail)
    child.stdin.on('error', fail)
    const text = (value: string) => new Promise<void>((resolveWrite, reject) =>
      child.stdin.write(encodeFrame(Buffer.from(value), AGENT_FRAME_BYTES), error => error ? reject(error) : resolveWrite()))
    this.wire = { text, send: value => text(JSON.stringify(value)) }
  }
  async take(match: (message: Message) => boolean, label: string): Promise<Message> {
    const deadline = Date.now() + 25_000
    for (;;) {
      const index = this.messages.findIndex(match)
      if (index >= 0) return this.messages.splice(index, 1)[0]
      if (this.failure) throw new Error(`${label}: ${this.failure.message}; event types: ${this.messages.filter(m => m.kind === 'event').map(m => `${m.channel}:${m.value?.type ?? ''}`).slice(-30).join(', ')}`)
      const remaining = deadline - Date.now()
      if (remaining <= 0) throw new Error(`${label}: timed out; event types: ${this.messages.filter(m => m.kind === 'event').map(m => `${m.channel}:${m.value?.type ?? ''}`).slice(-30).join(', ')}`)
      await new Promise<void>(resolveWake => {
        const wake = () => { clearTimeout(timer); resolveWake() }
        const timer = setTimeout(() => { this.listeners = this.listeners.filter(item => item !== wake); resolveWake() }, remaining)
        this.listeners.push(wake)
      })
    }
  }
  async handshake() {
    await this.wire.text(AGENT_HELLO)
    expect((await this.take(m => m.kind === 'desktop-hello', 'hello')).kind).toBe('desktop-hello')
    expect(await this.take(m => m.kind === 'desktop-selected', 'selected')).toMatchObject({ major: 1, minor: 0, families: ['agent', 'control'] })
    await this.wire.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'] })
    expect(await this.take(m => m.kind === 'ready', 'ready')).toMatchObject({ agentEnabled: true })
  }
  async request(method: string, params: unknown): Promise<any> {
    const id = ++this.nextId
    await this.wire.send({ kind: 'request', id, method, params })
    const reply = await this.take(m => m.kind === 'response' && m.id === id, method)
    if (!reply.ok) throw new Error(`${method}: ${reply.error}`)
    return reply.value
  }
  event(channel: string, predicate: (value: any) => boolean, label: string) {
    return this.take(m => m.kind === 'event' && m.channel === channel && predicate(m.value), label)
  }
}

it('runs the actual Agent sidecar and SDK child through permissions, tools and clean restart', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-agent-g1-'))
  const children: { child: ChildProcessWithoutNullStreams; closed: Promise<number | null>; isClosed: () => boolean; stderr: () => string }[] = []
  let failed = true
  const project = join(root, 'project'), sdk = join(root, 'sdk'), profile = join(root, 'profile')
  const auth = '{"pion-sentinel":{"type":"api_key","key":"synthetic-fixture-only"}}\n'
  const start = () => {
    const child = spawn(process.execPath, [join(root, 'agent-sidecar.mjs'), '--user-data', profile, '--sdk-agent-dir', sdk,
      '--node', process.execPath, '--runtime-entry', join(root, 'p1-agent-runtime.mjs')], { stdio: ['pipe', 'pipe', 'pipe'], detached: true })
    let stderr = ''
    child.stderr.on('data', chunk => { stderr += String(chunk).slice(0, Math.max(0, 64 * 1024 - stderr.length)) })
    let didClose = false
    const closed = new Promise<number | null>((resolveClose, reject) => {
      child.once('error', reject); child.once('close', code => { didClose = true; resolveClose(code) })
    })
    void closed.catch(() => {})
    const fixture = { child, closed, isClosed: () => didClose, stderr: () => stderr }; children.push(fixture)
    return { ...fixture, peer: new AgentPeer(child) }
  }
  try {
    await Promise.all([mkdir(project), mkdir(sdk), mkdir(profile)])
    await symlink(await realpath(resolve('node_modules')), join(root, 'node_modules'), 'dir')
    await writeFile(join(project, 'fixture.txt'), 'P1 fixture input\n')
    await writeFile(join(sdk, 'auth.json'), auth)
    await writeFile(join(sdk, 'settings.json'), JSON.stringify({ defaultProvider: 'pion-p1-fixture', defaultModel: 'pion-p1-fixture',
      defaultTools: ['read', 'write', 'bash'], enabledModels: ['pion-p1-fixture/pion-p1-fixture'], cacheWarming: 'off' }))
    await build({ entryPoints: { 'agent-sidecar': resolve('src/host/agent-sidecar.ts'), 'p1-agent-runtime': resolve('tests/fixtures/p1-agent-runtime.ts'),
      'policy-client': resolve('src/host/policy-client.ts') }, outdir: root, outExtension: { '.js': '.mjs' }, splitting: true,
      bundle: true, packages: 'external', platform: 'node', format: 'esm', target: 'node22', logLevel: 'silent' })
    const first = start(); await first.peer.handshake()
    expect(await first.peer.request('control.status', null)).toMatchObject({ agentEnabled: true })
    expect((await readdir(sdk)).sort()).toEqual(['auth.json', 'settings.json'])
    await first.peer.request('project.trust.set', { cwd: project, trusted: true })
    await first.peer.request('permission.policy.set', { cwd: project, updates: { read: 'allow', write: 'ask', shell: 'ask', network: 'deny', external: 'deny' } })
    await first.peer.request('agent.start', { cwd: project })
    const send = first.peer.request('agent.send', { message: 'Run the fixture tools.' })
    // Observe the original RPC failure while tools run; successful Send may precede events.
    const sendFailure = send.then(() => new Promise<never>(() => {}))
    const toolEvent = (channel: string, predicate: (value: any) => boolean, label: string) =>
      Promise.race([first.peer.event(channel, predicate, label), sendFailure])
    const tools: Message[] = []
    for (const name of ['read', 'write', 'bash']) {
      if (name !== 'read') {
        await toolEvent('pion:tool-permission-requests', value => Array.isArray(value) && value.some((r: Message) => r.toolName === name), `${name} permission event`)
        const pending = await first.peer.request('permission.pending', null) as Message[]
        const request = pending.find(r => r.toolName === name)
        expect(request).toMatchObject({ cwd: project, toolName: name })
        expect(typeof request!.id).toBe('string')
        await first.peer.request('permission.resolve', { requestId: request!.id, resolution: 'allow-once' })
      }
      const end = await toolEvent('pion:agent-event', value => value?.type === 'tool_execution_end' && value.toolName === name, `${name} end`)
      expect(end.value).toMatchObject({ toolName: name, isError: false })
      tools.push(end.value)
    }
    await send
    await first.peer.event('pion:agent-event', value => value?.type === 'message_end' && value.message?.role === 'assistant'
      && JSON.stringify(value.message.content).includes('P1 fixture complete'), 'final assistant')
    await first.peer.event('pion:agent-event', value => value?.type === 'agent_settled', 'settled')
    expect(JSON.stringify(tools[0].result)).toContain('P1 fixture input')
    expect(JSON.stringify(tools[2].result)).toContain('P1 fixture input')
    expect(await readFile(join(project, 'result.txt'), 'utf8')).toBe('P1 fixture result\n')
    await first.peer.wire.send({ kind: 'shutdown' })
    await first.peer.take(m => m.kind === 'stopped', 'stopped')
    expect(await first.closed).toBe(0)
    await expect(lstat(join(profile, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
    expect(await readFile(join(sdk, 'auth.json'), 'utf8')).toBe(auth)
    const files = await readdir(join(sdk, 'sessions'), { recursive: true })
    const session = files.find(file => String(file).endsWith('.jsonl'))
    expect(session).toBeDefined()
    expect(await readFile(join(sdk, 'sessions', String(session)), 'utf8')).toContain('P1 fixture complete')
    const second = start(); await second.peer.handshake()
    expect(await second.peer.request('project.trust.get', { cwd: project })).toMatchObject({ decision: 'trusted' })
    expect(await second.peer.request('permission.policy.get', { cwd: project })).toMatchObject({ rules: { read: 'allow', write: 'ask', shell: 'ask', network: 'deny', external: 'deny' } })
    await second.peer.wire.send({ kind: 'shutdown' })
    await second.peer.take(m => m.kind === 'stopped', 'restart stopped')
    expect(await second.closed).toBe(0)
    await expect(lstat(join(profile, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
    expect(await readFile(join(sdk, 'auth.json'), 'utf8')).toBe(auth)
    failed = false
  } finally {
    // Each process is a dedicated fixture process group; await actual stdio close.
    for (const { child, isClosed } of children) if (!isClosed() && child.pid) {
      try { process.kill(-child.pid, 'SIGKILL') } catch { /* already gone */ }
    }
    await Promise.allSettled(children.map(item => item.closed))
    if (failed) {
      const log = `${root}-failure.log`
      await writeFile(log, children.map(item => item.stderr()).join('\n'), { mode: 0o600 })
      console.error(`Fixture stderr retained at ${log}`)
    }
    await rm(root, { recursive: true, force: true })
  }
}, 120_000)
