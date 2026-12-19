import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { appendFile, cp, lstat, mkdir, mkdtemp, readFile, readdir, realpath, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { build } from 'esbuild'
import { expect, it } from 'vitest'
import { AGENT_HELLO } from '../../../../src/shared/desktop-protocol/agent'
import type { NativeConversationTarget } from '../../../../src/shared/desktop-protocol/native-conversation'
import type { NativeP4ModelsOperation, NativeP4ModelsSnapshot } from '../../../../src/shared/desktop-protocol/native-p4-models'
import { FrameDecoder, encodeFrame } from '../../../../src/host/frame-codec'

const AGENT_FRAME_BYTES = 1024 * 1024

type Message = Record<string, any>
const fixtureModel = { provider: 'pion-p1-fixture', id: 'pion-p1-fixture', transport: 'pion-p1-fixture' }

// One reader preserves asynchronous events while independently matching RPC replies.
class AgentPeer {
  private messages: Message[] = []
  private listeners: (() => void)[] = []
  private failure?: Error
  private nextId = 0
  private modelsIntentRevision = 0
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
  async models(operation: Extract<NativeP4ModelsOperation, 'snapshot' | 'pageSnapshot' | 'setModel' | 'setThinking'>,
    target: NativeConversationTarget, args: Record<string, unknown> = {}): Promise<NativeP4ModelsSnapshot> {
    const intent = { domain: 'models', operation, target, intentRevision: ++this.modelsIntentRevision }
    const value = await this.request('business.request', { ...intent, args }).catch((error: Error) => {
      throw new Error(`models.${operation}: ${error.message}`, { cause: error })
    })
    expect(value).toEqual({ ...intent, payload: expect.any(Object) })
    return value.payload
  }
  event(channel: string, predicate: (value: any) => boolean, label: string) {
    return this.take(m => m.kind === 'event' && m.channel === channel && predicate(m.value), label)
  }
}

const botCases = process.env.PION_BOT_RUNTIME_ROOT ? ['direct', 'cognition'] as const : []
it.each(['legacy', 'scoped', ...botCases] as const)('runs the actual Agent sidecar and SDK child across restart (%s)', async (kind) => {
  const root = await mkdtemp(join(await realpath(tmpdir()), 'pion-agent-g1-'))
  const children: { child: ChildProcessWithoutNullStreams; closed: Promise<number | null>; isClosed: () => boolean; stderr: () => string }[] = []
  let failed = true
  const project = join(root, 'project'), sdk = join(root, 'sdk'), profile = join(root, 'profile')
  const auth = '{"pion-sentinel":{"type":"api_key","key":"synthetic-fixture-only"}}\n'
  const start = (userData = profile) => {
    const child = spawn(process.execPath, [join(root, 'agent-sidecar.mjs'), '--user-data', userData, '--sdk-agent-dir', sdk,
      '--node', process.execPath, '--runtime-entry', join(root, 'p1-agent-runtime.mjs')], {
      stdio: ['pipe', 'pipe', 'pipe'], detached: true,
      // Both runs inherit no real HOME, provider keys, shell hooks or Node overrides.
      cwd: project, env: { HOME: root, TMPDIR: root, PATH: '/usr/bin:/bin',
        PION_BOT_RUNTIME_ROOT: process.env.PION_BOT_RUNTIME_ROOT }
    })
    let stderr = ''
    child.stderr.on('data', chunk => { stderr += String(chunk).slice(0, Math.max(0, 64 * 1024 - stderr.length)) })
    let didClose = false
    const closed = new Promise<number | null>((resolveClose, reject) => {
      child.once('error', reject); child.once('close', code => { didClose = true; resolveClose(code) })
    })
    void closed.catch(() => {})
    const fixture = { child, closed, isClosed: () => didClose, stderr: () => stderr }; children.push(fixture)
    return { ...fixture, userData, peer: new AgentPeer(child) }
  }
  const stop = async (sidecar: ReturnType<typeof start>, label: string) => {
    await sidecar.peer.wire.send({ kind: 'shutdown' })
    await sidecar.peer.take(m => m.kind === 'stopped', label)
    expect(await sidecar.closed).toBe(0)
    await expect(lstat(join(sidecar.userData, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
    expect(await readFile(join(sdk, 'auth.json'), 'utf8')).toBe(auth)
  }
  try {
    await Promise.all([mkdir(project), mkdir(sdk), mkdir(profile)])
    await symlink(await realpath(resolve('node_modules')), join(root, 'node_modules'), 'dir')
    await writeFile(join(project, 'fixture.txt'), 'P1 fixture input\n')
    await writeFile(join(sdk, 'auth.json'), auth)
    await writeFile(join(sdk, 'settings.json'), JSON.stringify({ defaultProvider: 'pion-p1-fixture', defaultModel: 'pion-p1-fixture',
      defaultTools: ['read', 'write', 'bash'], enabledModels: ['pion-p1-fixture/pion-p1-fixture'], cacheWarming: 'off' }))
    await build({ define: { __PION_APP_VERSION__: JSON.stringify(JSON.parse(await readFile('package.json', 'utf8')).version) },
      entryPoints: { 'agent-sidecar': resolve('src/host/agent-sidecar.ts'), 'p1-agent-runtime': resolve('tests/fixtures/p1-agent-runtime.ts'),
      'policy-client': resolve('src/host/policy-client.ts') }, outdir: root, outExtension: { '.js': '.mjs' }, splitting: true,
      bundle: true, packages: 'external', platform: 'node', format: 'esm', target: 'node22', logLevel: 'silent' })
    const first = start(); await first.peer.handshake()
    expect(await first.peer.request('control.status', null)).toMatchObject({ agentEnabled: true })
    expect((await readdir(sdk)).sort()).toEqual(['auth.json', 'settings.json'])
    await first.peer.request('project.trust.set', { cwd: project, trusted: true })
    await first.peer.request('permission.policy.set', { cwd: project, updates: { read: 'allow', write: 'ask', shell: 'ask', network: 'deny', external: 'deny' } })
    if (kind === 'direct' || kind === 'cognition') {
      let revision = 0, sidecar = first
      const bots = async (operation: string, args = {}) => {
        const { payload } = await sidecar.peer.request('business.request', { domain: 'bots', operation, target: null, intentRevision: ++revision, args })
        expect(payload.error).toBeUndefined()
        return payload
      }
      const { draft } = await bots('list')
      draft.settings.mode = kind
      const { bot } = await bots('create', { draft: { ...draft, name: 'Test', model: { provider: fixtureModel.provider, id: fixtureModel.id } } })
      const original = await bots('open', { botId: bot.botId })
      await writeFile(join(original.cwd, 'fixture.txt'), 'P1 fixture input\n')
      await stop(first, 'before profile migration')
      const migrated = join(root, 'oneiron')
      const history = JSON.stringify({ type: 'custom', customType: 'fixture', id: 'abcd1234', parentId: null,
        timestamp: new Date().toISOString(), data: '迁移前的记录' }) + '\n'
      await appendFile(original.sessionPath, history)
      const source = await readFile(original.sessionPath)
      await cp(profile, migrated, { recursive: true })
      sidecar = start(migrated)
      await sidecar.peer.handshake()
      const { cwd, sessionPath, sessionId } = await bots('open', { botId: bot.botId })
      expect((await readFile(sessionPath, 'utf8')).split('\n').slice(1).join('\n')).toBe(history)
      const target = { cwd, sessionPath, sessionId, selectionRevision: 1 }
      expect(await sidecar.peer.request('conversation.select', { target })).toMatchObject({ phase: 'accepted' })
      const resumed = await sidecar.peer.request('conversation.resume', { target })
      expect(resumed).toMatchObject({ phase: 'accepted', info: { sessionId, sessionFile: sessionPath } })
      expect(sessionId).toBe(original.sessionId)
      expect(sessionPath).toBe(original.sessionPath.replace(profile, migrated))
      const backendId = resumed.info.liveState.backendId
      const current = { availability: 'available', backendId, selected: fixtureModel }
      expect(await sidecar.peer.models('snapshot', target)).toMatchObject(current)
      expect(await sidecar.peer.models('setModel', target, { backendId, ...fixtureModel })).toMatchObject(current)
      expect(await bots('open', { botId: bot.botId })).toMatchObject({ cwd, sessionPath, sessionId })
      if (kind === 'direct') {
        const sent = await sidecar.peer.request('conversation.send', { target, message: 'Reply to the migrated Bot.', kind: 'send', mode: 'build' })
        expect(sent).toMatchObject({ phase: 'accepted', target })
        await sidecar.peer.event('pion:agent-event', value => value?.type === 'message_end' && value.message?.role === 'assistant'
          && JSON.stringify(value.message.content).includes('P1 fixture complete'), 'Bot reply')
      }
      await stop(sidecar, 'stopped after Bot resume')
      expect(await readFile(original.sessionPath)).toEqual(source)
      failed = false
      return
    }
    const preRuntimeSdkFiles = (await readdir(sdk)).sort()
    const key = { cwd: project, sessionPath: null, sessionId: null, localDraftId: randomUUID() }
    const target = { cwd: project, sessionPath: null, sessionId: null, selectionRevision: 2 }
    const emptyDraft = { key, present: false, text: '', attachments: [], references: [] }
    let active = first
    let recovered: { text: string; revision: number } | undefined
    if (kind === 'scoped') {
      const initialTarget = { ...target, selectionRevision: 1 }
      expect(await first.peer.request('conversation.select', { target: initialTarget })).toMatchObject({ target: initialTarget, phase: 'accepted' })
      const empty = await first.peer.request('drafts.load', { key, target: initialTarget })
      expect(empty).toEqual({ ...emptyDraft, target: initialTarget, revision: 0 })
      const text = 'Run the fixture tools.\nRecovered draft: 合成 fixture.'
      const saved = await first.peer.request('drafts.save', {
        key, target: initialTarget, expectedRevision: empty.revision, text, attachmentIds: [], referenceIds: []
      })
      expect(saved).toEqual({ key, target: initialTarget, revision: 1, present: true })
      await stop(first, 'stopped before scoped send')
      active = start(); await active.peer.handshake()
      expect(await active.peer.request('conversation.select', { target })).toMatchObject({ target, phase: 'accepted' })
      const loaded = await active.peer.request('drafts.load', { key, target })
      expect(loaded).toEqual({ ...emptyDraft, target, text, revision: saved.revision, present: true })
      const cold = await active.peer.models('snapshot', target)
      expect(cold).toMatchObject({ availability: 'unavailable', backendId: null, selected: null,
        models: [], thinking: null, thinkingLevels: [], catalogAvailability: 'available',
        catalog: { source: 'fixed-sdk-builtin-and-models-json' },
        pagination: { snapshotId: expect.any(String), providerOffset: 0, modelOffset: 0, runtimeModelTotal: 0 } })
      const { snapshotId, catalogModelTotal } = cold.pagination
      expect(catalogModelTotal).toBeGreaterThan(2)
      const next = await active.peer.models('pageSnapshot', target, { snapshotId, provider: null, providerOffset: 0, modelOffset: 2 })
      expect(next).toMatchObject({ availability: 'unavailable', backendId: null, models: [],
        pagination: { snapshotId, modelOffset: 2, catalogModelTotal, runtimeModelTotal: 0 } })
      for (const page of [cold, next]) {
        const { pageSize, providerTotal, modelOffset } = page.pagination
        expect(pageSize).toBeGreaterThan(0)
        expect(page.catalog!.providers.map(provider => provider.configured)).toEqual(Array(Math.min(providerTotal, pageSize)).fill('unknown'))
        expect(page.catalog!.models).toHaveLength(Math.min(catalogModelTotal - modelOffset, pageSize))
        expect(JSON.stringify(page)).not.toContain('synthetic-fixture-only')
      }
      expect(next.catalog!.models).not.toEqual(cold.catalog!.models)
      await expect(active.peer.models('setModel', target, { backendId: 'no-runtime', ...fixtureModel })).rejects.toThrow('operation-failed')
      expect(await active.peer.request('control.status', null)).toMatchObject({ status: { phase: 'stopped' } })
      expect((await readdir(sdk)).sort()).toEqual(preRuntimeSdkFiles)
      expect(await readFile(join(sdk, 'auth.json'), 'utf8')).toBe(auth)
      recovered = loaded
    } else {
      await active.peer.request('agent.start', { cwd: project })
    }
    const peer = active.peer
    const send = recovered
      ? peer.request('conversation.send', { target, message: recovered.text, kind: 'send', mode: 'build' }).then(value => {
        expect(value).toMatchObject({ phase: 'accepted', target: { cwd: project, selectionRevision: target.selectionRevision,
          sessionPath: expect.any(String), sessionId: expect.any(String) } })
        expect(value.info).toMatchObject({ sessionId: value.target.sessionId, sessionFile: value.target.sessionPath,
          liveState: { cwd: project, sessionPath: value.target.sessionPath, backendId: expect.any(String) } })
        return value
      })
      : peer.request('agent.send', { message: 'Run the fixture tools.' })
    // Observe the original RPC failure while tools run; successful Send may precede events.
    const sendFailure = send.then(() => new Promise<never>(() => {}))
    const toolEvent = (channel: string, predicate: (value: any) => boolean, label: string) =>
      Promise.race([peer.event(channel, predicate, label), sendFailure])
    const tools: Message[] = []
    for (const name of ['read', 'write', 'bash']) {
      if (name !== 'read') {
        await toolEvent('pion:tool-permission-requests', value => Array.isArray(value) && value.some((r: Message) => r.toolName === name), `${name} permission event`)
        const pending = await peer.request('permission.pending', null) as Message[]
        const request = pending.find(r => r.toolName === name)
        expect(request).toMatchObject({ cwd: project, toolName: name })
        expect(typeof request!.id).toBe('string')
        if (recovered && name === 'write') {
          // The SDK is blocked on this real write approval while the peer looks it up.
          const { target: allocated, info } = await send
          const { cwd, sessionPath, sessionId } = allocated
          const click = { kind: 'permission', requestId: request!.id, cwd, sessionPath }
          expect(request).toMatchObject({ cwd: project, sessionPath })
          const state = { sessionFile: sessionPath, sessionId, isStreaming: true,
            liveState: { cwd: project, sessionPath, backendId: info.liveState.backendId } }
          expect(await peer.request('session.state', null)).toMatchObject(state)
          const before = await readFile(sessionPath)
          const policy = await peer.request('permission.policy.get', { cwd: project })
          const trust = await peer.request('project.trust.get', { cwd: project })
          await expect(peer.request('pending.target', { ...click, cwd: join(root, 'other-project') }))
            .rejects.toThrow('pending.target: operation-failed')
          await expect(peer.request('pending.target', { ...click, sessionPath: join(sdk, 'other.jsonl') }))
            .rejects.toThrow('pending.target: operation-failed')
          expect(await peer.request('pending.target', click)).toEqual({ cwd: project, sessionPath, sessionId })
          expect(await peer.request('permission.pending', null)).toEqual(pending)
          expect(await peer.request('session.state', null)).toMatchObject(state)
          expect(await peer.request('permission.policy.get', { cwd: project })).toEqual(policy)
          expect(await peer.request('project.trust.get', { cwd: project })).toEqual(trust)
          expect(await readFile(sessionPath)).toEqual(before)
          await expect(lstat(join(project, 'result.txt'))).rejects.toMatchObject({ code: 'ENOENT' })
          await peer.request('permission.resolve', { requestId: click.requestId, resolution: 'allow-once' })
          expect((await peer.request('permission.pending', null) as Message[]).map(r => r.id)).not.toContain(click.requestId)
          await expect(peer.request('pending.target', click)).rejects.toThrow('pending.target: operation-failed')
        } else {
          await peer.request('permission.resolve', { requestId: request!.id, resolution: 'allow-once' })
        }
      }
      const end = await toolEvent('pion:agent-event', value => value?.type === 'tool_execution_end' && value.toolName === name, `${name} end`)
      expect(end.value).toMatchObject({ toolName: name, isError: false })
      tools.push(end.value)
    }
    const sent = await send
    if (recovered) {
      // The allocated SDK target grants clear-only authority over the original local key.
      const clear = { key, target: sent.target, expectedRevision: recovered.revision }
      await expect(peer.request('drafts.clear', { ...clear, target })).rejects.toThrow('operation-failed')
      await expect(peer.request('drafts.clear', { ...clear, expectedRevision: recovered.revision - 1 })).rejects.toThrow('operation-failed')
      expect(await peer.request('drafts.clear', clear)).toEqual({
        key, target: sent.target, revision: recovered.revision + 1, present: false
      })
      await expect(peer.request('drafts.clear', { ...clear, expectedRevision: recovered.revision + 1 })).rejects.toThrow('operation-failed')
    }
    await peer.event('pion:agent-event', value => value?.type === 'message_end' && value.message?.role === 'assistant'
      && JSON.stringify(value.message.content).includes('P1 fixture complete'), 'final assistant')
    await peer.event('pion:agent-event', value => value?.type === 'agent_settled', 'settled')
    expect(tools[0].result).toMatchObject({ content: [] })
    expect(tools[2].result).toMatchObject({ content: [] })
    expect(await readFile(join(project, 'result.txt'), 'utf8')).toBe('P1 fixture result\n')
    if (recovered) {
      const { target: allocated, info } = sent
      const backendId = info.liveState.backendId
      expect(await peer.request('session.state', null)).toMatchObject({ sessionId: allocated.sessionId,
        sessionFile: allocated.sessionPath, isStreaming: false, liveState: { backendId } })
      const currentModel = { availability: 'available', backendId, selected: fixtureModel }
      const live = await peer.models('snapshot', allocated)
      expect(live).toMatchObject({ ...currentModel, models: [{ ...fixtureModel, reasoning: false }],
        thinking: 'off', thinkingLevels: ['off'], pagination: { runtimeModelTotal: 1 } })
      // The local fixture has one non-reasoning model; both supported applies reselect its current value.
      const modelApplied = await peer.models('setModel', allocated, { backendId, ...fixtureModel })
      expect(modelApplied).toMatchObject(currentModel)
      expect(await peer.models('setThinking', allocated, { backendId, level: 'high' })).toMatchObject({ ...currentModel, thinking: 'off' })
      const thinkingApplied = await peer.models('setThinking', allocated, { backendId, level: 'off' })
      expect(thinkingApplied).toMatchObject({ ...currentModel, thinking: 'off' })
    }
    await stop(active, 'stopped after send')
    const sessions = join(sdk, 'sessions')
    const files = await readdir(sessions, { recursive: true })
    const session = files.find(file => file.endsWith('.jsonl') && (!recovered || join(sessions, file) === sent.target.sessionPath))
    expect(session).toBeDefined()
    const log = await readFile(join(sessions, String(session)), 'utf8')
    expect(log).toContain('P1 fixture complete')
    if (recovered) expect(log).toContain(JSON.stringify(recovered.text))
    const restarted = start(); await restarted.peer.handshake()
    expect(await restarted.peer.request('project.trust.get', { cwd: project })).toMatchObject({ decision: 'trusted' })
    expect(await restarted.peer.request('permission.policy.get', { cwd: project })).toMatchObject({ rules: { read: 'allow', write: 'ask', shell: 'ask', network: 'deny', external: 'deny' } })
    if (recovered) {
      // Reopen the original local UUID on a fresh owner, independently of the SDK session.
      expect(await restarted.peer.request('conversation.select', { target })).toMatchObject({ target, phase: 'accepted' })
      expect(await restarted.peer.request('drafts.load', { key, target })).toEqual({
        ...emptyDraft, target, revision: recovered.revision + 1
      })
    }
    await stop(restarted, 'restart stopped')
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
