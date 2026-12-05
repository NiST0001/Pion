import { execFileSync } from 'node:child_process'
import { lstat, mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises'
import { devNull, tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { openAgentService } from '../../../../src/host/agent-service'
import * as nativeConversation from '../../../../src/host/native/conversation/conversation'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import type { CapabilitySettingsSnapshot } from '../../../../src/shared/capability-settings'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { GitService } from '../../../../src/main/git-service'
import { VerificationService } from '../../../../src/main/verification'
import { RunStore } from '../../../../src/main/run-store'
import { IPC_EVENTS } from '../../../../src/shared/ipc'
import type { HostEventSink } from '../../../../src/host/event-sink'
import { NativeAttachmentPreviewService } from '../../../../src/host/native/media/attachment-preview'
import { AGENT_READ_ONLY_METHODS, isAgentReadOnlyMethod } from '../../../../src/host/agent-read-only'

const roots: string[] = []
afterEach(async () => { await Promise.all(roots.splice(0).map(path => rm(path, { recursive: true, force: true }))) })

it('reports cached status without opening SDK or taking a profile-wide lease', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-agent-service-')); roots.push(root)
  const userData = join(root, 'profile'), sdkAgentDir = join(root, 'unopened-sdk')
  const paths = { userData, sdkAgentDir, nodeExecutable: join(root, 'absent-node'), runtimeEntry: join(root, 'absent-entry') }
  await mkdir(userData)
  const marker = join(userData, '.pion-profile-writer.lock')
  await writeFile(marker, 'existing marker\n')
  const service = await openAgentService(paths, () => {})
  try {
    const status = await service.request({ kind: 'request', id: 1, method: 'control.status', params: null })
    expect(status).toMatchObject({ agentEnabled: true, clipboard: 'unavailable',
      externalUrl: process.platform === 'linux' ? 'available' : 'unavailable', hardware: 'unavailable' })
    await expect(lstat(sdkAgentDir)).rejects.toMatchObject({ code: 'ENOENT' })
    expect(await service.request({ kind: 'request', id: 2, method: 'question.settings.get', params: null })).toEqual({ timeoutMinutes: 10 })
    await service.request({ kind: 'request', id: 3, method: 'question.settings.set', params: { timeoutMinutes: null } })
    expect(await service.request({ kind: 'request', id: 4, method: 'question.settings.get', params: null })).toEqual({ timeoutMinutes: null })
    const snapshot = await service.request({ kind: 'request', id: 5, method: 'capability.get', params: null }) as CapabilitySettingsSnapshot
    expect(snapshot.revision).toBe(0)
    const updated = await service.request({ kind: 'request', id: 6, method: 'capability.update', params: {
      expectedRevision: snapshot.revision, catalogueRevision: snapshot.catalogueRevision, change: { type: 'preset', preset: 'minimal' }
    } }) as CapabilitySettingsSnapshot
    expect(updated.revision).toBe(1)
    service.retire()
    await expect(service.request({ kind: 'request', id: 2, method: 'control.status', params: null })).rejects.toThrow()
    await service.shutdown()
    expect(await readFile(marker, 'utf8')).toBe('existing marker\n')
  } finally { await service.shutdown().catch(() => {}) }
})

it.each([true, false])('host owns native scoped-event opt-in for readOnly=%s without opening SDK', async readOnly => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-scoped-service-')); roots.push(root)
  const sdkAgentDir = join(root, 'unopened-sdk')
  const bind = AgentBridge.prototype.bind
  let nativeScopedEvents: boolean | undefined
  const bound = vi.spyOn(AgentBridge.prototype, 'bind').mockImplementation(function (this: AgentBridge, ...args) {
    nativeScopedEvents = (this as unknown as { host: { nativeScopedEvents?: boolean } }).host.nativeScopedEvents
    return bind.apply(this, args)
  })
  let service: Awaited<ReturnType<typeof openAgentService>> | undefined
  try {
    service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir,
      nodeExecutable: join(root, 'absent-node'), runtimeEntry: join(root, 'absent-runtime'), readOnly }, () => {})
    expect(nativeScopedEvents).toBe(!readOnly)
    await expect(lstat(sdkAgentDir)).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { await service?.shutdown(); bound.mockRestore() }
})

it.skipIf(process.platform === 'win32')('binds a symlinked Pi root and preserves an existing generated extension at startup', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-existing-')); roots.push(root)
  const userData = join(root, 'profile'), sdk = join(root, 'sdk'), sdkAgentDir = join(root, 'agent-link')
  const extension = join(userData, 'runtime', 'pion-tool-permission-extension.ts')
  await mkdir(join(userData, 'runtime'), { recursive: true }); await mkdir(sdk, { mode: 0o755 })
  await writeFile(extension, 'previous version'); await symlink(sdk, sdkAgentDir, 'dir')
  const bind = AgentBridge.prototype.bind
  let sdkRoot: string | undefined
  const bound = vi.spyOn(AgentBridge.prototype, 'bind').mockImplementation(function (this: AgentBridge, ...args) {
    sdkRoot = (this as unknown as { host: { sdkAgentDirPath(): string } }).host.sdkAgentDirPath()
    return bind.apply(this, args)
  })
  let service: Awaited<ReturnType<typeof openAgentService>> | undefined
  try {
    const mode = (await lstat(sdk)).mode
    service = await openAgentService({ userData, sdkAgentDir, nodeExecutable: join(root, 'absent-node'), runtimeEntry: join(root, 'absent-runtime') }, () => {})
    expect(sdkRoot).toBe(await realpath(sdk))
    expect((await lstat(sdk)).mode).toBe(mode)
    expect(await readFile(extension, 'utf8')).toBe('previous version')
  } finally { await service?.shutdown(); bound.mockRestore() }
})

it('registers private reference and bounded preview schemas while preserving the eight-method read-only gate', () => {
  const target = { cwd: '/project', sessionPath: null, sessionId: null, selectionRevision: 1 }
  const requests = [
    { method: 'references.prepare', params: { target, path: 'src/index.ts' } },
    { method: 'references.release', params: { target, ids: ['reference-00000000-0000-4000-8000-000000000001'] } },
    { method: 'attachments.preview', params: { target, id: 'attachment-00000000-0000-4000-8000-000000000001' } }
  ]
  expect(AGENT_READ_ONLY_METHODS).toHaveLength(8)
  for (const request of requests) {
    const wire = { kind: 'request', id: 1, ...request }
    expect(parseAgentRequest(JSON.stringify(wire))).toEqual(wire)
    expect(isAgentReadOnlyMethod(request.method)).toBe(false)
  }
})

it('keeps reference snapshots metadata-only and selected state pure without SDK startup', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-references-service-')); roots.push(root)
  const sdkAgentDir = join(root, 'unopened-sdk')
  const source = 'private reference source text'
  await writeFile(join(root, 'notes.txt'), source)
  const state = vi.spyOn(AgentBridge.prototype, 'getNativeConversationState').mockResolvedValue(null)
  const service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir,
    nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, () => {})
  try {
    const request = (method: Parameters<typeof service.request>[0]['method'], params: unknown) =>
      service.request({ kind: 'request', id: 1, method, params })
    expect(await request('session.state', null)).toBeNull()
    expect(state).not.toHaveBeenCalled()
    const target = { cwd: root, sessionPath: null, sessionId: null, selectionRevision: 1 }
    await request('conversation.select', { target })
    const prepared = await request('references.prepare', { target, path: 'notes.txt' }) as { reference: { id: string } }
    expect(prepared).toMatchObject({ target, reference: { path: 'notes.txt', byteLength: Buffer.byteLength(source), mimeType: 'text/plain' } })
    expect(JSON.stringify(prepared)).not.toContain(source)
    expect(await request('session.state', null)).toBeNull()
    expect(state).toHaveBeenCalledWith(target)
    await request('references.release', { target, ids: [prepared.reference.id] })
    await expect(request('references.prepare', { target, path: '../notes.txt' })).rejects.toThrow()
    await expect(lstat(sdkAgentDir)).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { await service.shutdown(); state.mockRestore() }
})

it('waits for the actual preview producer before completing shutdown', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-preview-service-')); roots.push(root)
  let entered!: () => void, finish!: (value: never) => void
  const started = new Promise<void>(resolve => { entered = resolve })
  const pending = new Promise<never>(resolve => { finish = resolve })
  const preview = vi.spyOn(NativeAttachmentPreviewService.prototype, 'preview').mockImplementation(() => { entered(); return pending })
  const paths = { userData: join(root, 'profile'), sdkAgentDir: join(root, 'sdk'), nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }
  const service = await openAgentService(paths, () => {})
  try {
    const target = { cwd: root, sessionPath: null, sessionId: null, selectionRevision: 1 }
    await service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target } })
    const request = service.request({ kind: 'request', id: 2, method: 'attachments.preview', params: {
      target, id: 'attachment-00000000-0000-4000-8000-000000000001' } })
    const rejected = expect(request).rejects.toThrow()
    await started
    const closing = service.shutdown()
    let closed = false
    void closing.then(() => { closed = true }, () => { closed = true })
    await expect(lstat(join(paths.userData, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
    expect(closed).toBe(false)
    finish({} as never)
    await rejected; await closing
    await expect(lstat(join(paths.userData, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
  } finally { finish({} as never); await service.shutdown(); preview.mockRestore() }
})

it('routes explicit project trust through the owned typed agent handlers', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-agent-trust-')); roots.push(root)
  await mkdir(join(root, '.pi'))
  await writeFile(join(root, '.pi', 'settings.json'), '{}')
  const service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir: join(root, 'sdk'),
    nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, () => {})
  try {
    const before = await service.request({ kind: 'request', id: 1, method: 'project.trust.get', params: { cwd: root } })
    expect(before).toMatchObject({ cwd: root, requiresTrust: true, decision: 'ask' })
    const after = await service.request({ kind: 'request', id: 2, method: 'project.trust.set', params: { cwd: root, trusted: true } })
    expect(after).toMatchObject({ cwd: root, decision: 'trusted', source: 'saved' })
    expect(await service.request({ kind: 'request', id: 3, method: 'project.trust.get', params: { cwd: root } }))
      .toMatchObject({ cwd: root, decision: 'trusted' })
    service.retire()
    await expect(service.request({ kind: 'request', id: 4, method: 'project.trust.set', params: { cwd: root, trusted: false } })).rejects.toThrow()
  } finally { await service.shutdown() }
})

it('stops before waiting for an admitted session producer and rejects its late result', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-agent-stop-')); roots.push(root)
  let entered!: () => void, finish!: () => void
  const started = new Promise<void>(resolve => { entered = resolve })
  const pending = new Promise<void>(resolve => { finish = resolve })
  const create = vi.spyOn(AgentBridge.prototype, 'newSession').mockImplementation(() => { entered(); return pending })
  const originalStop = AgentBridge.prototype.stop
  const stop = vi.spyOn(AgentBridge.prototype, 'stop').mockImplementation(async function (this: AgentBridge) {
    const stopping = originalStop.call(this)
    finish()
    await stopping
  })
  const service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir: join(root, 'sdk'),
    nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, () => {})
  try {
    const request = service.request({ kind: 'request', id: 1, method: 'session.new', params: null })
    const rejected = expect(request).rejects.toThrow()
    await started
    service.retire()
    await expect(service.request({ kind: 'request', id: 2, method: 'session.new', params: null })).rejects.toThrow()
    expect(create).toHaveBeenCalledOnce()
    await service.shutdown()
    await rejected
    expect(stop).toHaveBeenCalledOnce()
  } finally { await service.shutdown().catch(() => {}); create.mockRestore(); stop.mockRestore() }
})

it.each(['send', 'queue'] as const)('preserves resolved %s acceptance during owner retirement while fencing publication and retaining RPC errors', async kind => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-acceptance-')); roots.push(root)
  const target = { cwd: root, sessionPath: null, sessionId: null, selectionRevision: 1 }
  const info = { sessionId: 'fixture-session', sessionFile: join(root, 'session.jsonl'),
    liveState: { backendId: 'fixture-backend', cwd: root, sessionPath: join(root, 'session.jsonl') } }
  const receipts: unknown[] = []
  const create = nativeConversation.createNativeConversationService
  const spies = [
    vi.spyOn(nativeConversation, 'createNativeConversationService').mockImplementation(deps => {
      const conversation = create(deps)
      return { ...conversation, request: async (...args) => {
        const value = await conversation.request(...args); receipts.push(value); return value
      } }
    }),
    vi.spyOn(AgentBridge.prototype, 'start').mockResolvedValue(),
    vi.spyOn(AgentBridge.prototype, 'newSession').mockResolvedValue(),
    vi.spyOn(AgentBridge.prototype, 'prepareNativeConversation').mockResolvedValue(info as never),
    vi.spyOn(AgentBridge.prototype, 'getNativeConversationState').mockResolvedValue(info as never),
    vi.spyOn(AgentBridge.prototype, 'getSessionInfo').mockResolvedValue(info as never),
    vi.spyOn(AgentBridge.prototype, 'getProjectTrust').mockReturnValue({ decision: 'trusted' } as never),
    vi.spyOn(AgentBridge.prototype, 'setYoloMode').mockResolvedValue(),
    vi.spyOn(AgentBridge.prototype, 'setMode').mockResolvedValue()
  ]
  let service: Awaited<ReturnType<typeof openAgentService>> | undefined
  const dispatch = vi.spyOn(AgentBridge.prototype, kind).mockImplementation(async () => { service!.retire() })
  try {
    service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir: join(root, 'sdk'),
      nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, () => {})
    await service.request({ kind: 'request', id: 1, method: 'conversation.select', params: { target } })
    await expect(service.request({ kind: 'request', id: 2, method: 'conversation.send',
      params: { target, message: 'synthetic acceptance', mode: 'build', kind } })).rejects.toThrow()
    expect(receipts.at(-1)).toMatchObject({ phase: 'accepted' })
    expect(dispatch).toHaveBeenCalledOnce()
    await service.shutdown()
    service = undefined
    dispatch.mockRejectedValue(new Error('actual RPC rejection'))
    service = await openAgentService({ userData: join(root, 'profile-failure'), sdkAgentDir: join(root, 'sdk-failure'),
      nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, () => {})
    await service.request({ kind: 'request', id: 3, method: 'conversation.select', params: { target } })
    expect(await service.request({ kind: 'request', id: 4, method: 'conversation.send',
      params: { target, message: 'synthetic failure', mode: 'build', kind } })).toMatchObject({ phase: 'unknown', errorCode: 'dispatch-unknown' })
  } finally {
    await service?.shutdown()
    dispatch.mockRestore()
    for (const spy of spies) spy.mockRestore()
  }
})

it.each([true, false])('reports unverified shutdown only for unknown backend stop: closeUnknown=%s', async closeUnknown => {
  const root = await mkdtemp(join(tmpdir(), 'pion-agent-stop-error-')); roots.push(root)
  const error = new Error('backend stop failure')
  if (closeUnknown) Object.assign(error, { closeUnknown: true })
  const stop = vi.spyOn(AgentBridge.prototype, 'stop').mockRejectedValue(error)
  const warning = vi.spyOn(console, 'warn').mockImplementation(() => {})
  const paths = { userData: join(root, 'profile'), sdkAgentDir: join(root, 'sdk'), nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }
  const service = await openAgentService(paths, () => {})
  try {
    const closing = service.shutdown()
    if (closeUnknown) {
      await expect(closing).rejects.toThrow('shutdown unverified')
      expect(warning).not.toHaveBeenCalled()
    } else {
      await expect(closing).resolves.toBeUndefined()
      expect(warning).toHaveBeenCalledWith('[pion] shared service shutdown completed with an error:', error)
    }
    expect(service.shutdown()).toBe(closing)
    await expect(lstat(join(paths.userData, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
    expect(stop).toHaveBeenCalledOnce()
  } finally { stop.mockRestore(); warning.mockRestore() }
})

it('routes domain calls and fences all domain event sinks on retirement', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-agent-domains-')); roots.push(root)
  const sinks: HostEventSink[] = []
  const gitBind = GitService.prototype.bind, verificationBind = VerificationService.prototype.bind
  const spies = [
    vi.spyOn(GitService.prototype, 'bind').mockImplementation(function (this: GitService, sink) { sinks.push(sink); gitBind.call(this, sink) }),
    vi.spyOn(VerificationService.prototype, 'bind').mockImplementation(function (this: VerificationService, sink) { sinks.push(sink); verificationBind.call(this, sink) })
  ]
  const published: string[] = []
  const service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir: join(root, 'sdk'),
    nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, channel => published.push(channel))
  try {
    const request = (method: Parameters<typeof service.request>[0]['method'], params: unknown) =>
      service.request({ kind: 'request', id: 1, method, params })
    const cwd = join(root, 'repo')
    await mkdir(cwd)
    execFileSync('git', ['init', '-q'], { cwd, env: { ...process.env, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: devNull } })
    await request('git.status', { cwd })
    await request('verification.discover', { cwd, force: true })
    expect(await request('verification.list', null)).toEqual([])
    expect(sinks).toHaveLength(2)
    for (const [i, channel] of [IPC_EVENTS.GitSnapshot, IPC_EVENTS.VerificationRuns].entries()) {
      sinks[i].send(channel, {})
      expect(published).toContain(channel)
    }
    const count = published.length
    service.retire()
    for (const sink of sinks) sink.send(IPC_EVENTS.VerificationRuns, {})
    expect(published).toHaveLength(count)
    await expect(request('verification.list', null)).rejects.toThrow()
  } finally {
    await service.shutdown()
    for (const spy of spies) spy.mockRestore()
  }
})

it('reserves verification start, leaves cancel independent, and preserves domain failures', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-agent-domain-routing-')); roots.push(root)
  const startError = new Error('verification start'), cancelError = new Error('verification cancel')
  const start = vi.spyOn(VerificationService.prototype, 'start').mockRejectedValue(startError)
  const cancel = vi.spyOn(VerificationService.prototype, 'cancel').mockImplementation(() => { throw cancelError })
  const reserve = vi.spyOn(AgentBridge.prototype, 'withSessionOperation')
  const service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir: join(root, 'sdk'),
    nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, () => {})
  const params = { cwd: root, options: { kinds: ['test'] } }
  const requestStart = (id: number) => service.request({ kind: 'request', id, method: 'verification.start', params })
  let admit!: () => void
  const admitted = new Promise<void>(resolve => { admit = resolve })
  try {
    await expect(requestStart(1)).rejects.toBe(startError)
    expect(start).toHaveBeenCalledExactlyOnceWith(root, params.options)
    expect(reserve).toHaveBeenCalledOnce()
    await expect(service.request({ kind: 'request', id: 2, method: 'verification.cancel', params: { runId: 'v' } })).rejects.toBe(cancelError)
    expect(cancel).toHaveBeenCalledExactlyOnceWith('v')
    expect(reserve).toHaveBeenCalledOnce()

    reserve.mockImplementationOnce(async operation => { await admitted; return operation() })
    const late = expect(requestStart(3)).rejects.toThrow('Desktop connection retired')
    expect(reserve).toHaveBeenCalledTimes(2)
    service.retire()
    admit()
    await late
    expect(start).toHaveBeenCalledOnce()
  } finally {
    admit()
    try { await service.shutdown() } finally { reserve.mockRestore(); cancel.mockRestore(); start.mockRestore() }
  }
})

it('drains domain producers before store shutdown and rejects unknown shutdown', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-agent-domain-close-')); roots.push(root)
  let release!: () => void, entered!: () => void
  const gate = new Promise<void>(resolve => { release = resolve })
  const started = new Promise<void>(resolve => { entered = resolve })
  const original = VerificationService.prototype.shutdown
  const verification = vi.spyOn(VerificationService.prototype, 'shutdown').mockImplementation(async function (this: VerificationService) {
    const done = original.call(this); entered(); await gate; await done
  })
  const store = vi.spyOn(RunStore.prototype, 'shutdown')
  const service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir: join(root, 'sdk'),
    nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, () => {})
  try {
    const closing = service.shutdown()
    await started
    expect(store).not.toHaveBeenCalled()
    release(); await closing
    expect(store).toHaveBeenCalledOnce()
  } finally { release(); await service.shutdown().catch(() => {}); verification.mockRestore(); store.mockRestore() }

  const failure = vi.spyOn(VerificationService.prototype, 'shutdown').mockRejectedValue(Object.assign(new Error('unknown producer'), { closeUnknown: true }))
  const second = await openAgentService({ userData: join(root, 'second'), sdkAgentDir: join(root, 'sdk'),
    nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, () => {})
  try {
    const closing = second.shutdown()
    await expect(closing).rejects.toThrow('shutdown unverified')
    expect(second.shutdown()).toBe(closing)
  } finally { failure.mockRestore() }
})

it('completes shutdown after a settled shared-service save failure', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-agent-settled-close-')); roots.push(root)
  const failure = vi.spyOn(VerificationService.prototype, 'shutdown').mockRejectedValue(new Error('settled save failure'))
  const warning = vi.spyOn(console, 'warn').mockImplementation(() => {})
  const service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir: join(root, 'sdk'),
    nodeExecutable: join(root, 'node'), runtimeEntry: join(root, 'entry') }, () => {})
  try {
    await expect(service.shutdown()).resolves.toBeUndefined()
    await expect(lstat(join(root, 'profile', '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
    expect(warning).toHaveBeenCalled()
  } finally { await service.shutdown().catch(() => {}); failure.mockRestore(); warning.mockRestore() }
})

it('accepts only the bounded domain method schemas', () => {
  const parse = (method: string, params: unknown) => parseAgentRequest(JSON.stringify({ kind: 'request', id: 1, method, params }))
  expect(parse('verification.start', { cwd: '/repo', options: { kinds: ['test'], sessionPath: '/s', repairAttempt: 0 } }).method).toBe('verification.start')
  for (const [method, params] of [
    ['git.status', { cwd: '/repo', extra: true }],
    ['verification.start', { cwd: '/repo', options: { kinds: ['shell'] } }],
    ['verification.start', { cwd: '/repo', options: { command: 'rm' } }],
    ['verification.discover', { cwd: '/repo', force: 'yes' }],
    ['workflow.list', null],
    ['workflow.create', { cwd: '/repo', goal: 'Implement' }],
    ['workflow.start', { id: 'x' }],
    ['workflow.cancel', { id: 'x' }],
    ['workflow.merge', { id: 'x' }]
  ] as const) expect(() => parse(method, params)).toThrow()
})
