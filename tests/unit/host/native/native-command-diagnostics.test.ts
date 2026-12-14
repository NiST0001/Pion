import { expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { createNativeConversationService } from '../../../../src/host/native/conversation/conversation'
import { projectRuntimeStderr } from '../../../../src/main/agent/native-diagnostics'

interface RuntimeDiagnosticsBridge {
  readNativeRuntimeDiagnostics: AgentBridge['readNativeRuntimeDiagnostics']
}

const target = { cwd: '/fixture/project', sessionPath: '/fixture/session.jsonl', sessionId: 'session', selectionRevision: 1 }

it('recognizes Oneiron runtime failures without exposing the error details', () => {
  const stderr = '[oneiron runtime] Startup failed: fixture-private\n[oneiron runtime] Runtime cleanup failed.'
  expect(projectRuntimeStderr(() => stderr).entries).toEqual(['cleanup', 'startup'])
})

it('takes a bounded newest-first stderr projection without any variable text', () => {
  expect(projectRuntimeStderr(() => '')).toEqual({ status: 'empty', truncated: false, entries: [] })
  expect(projectRuntimeStderr(() => { throw new Error('private') })).toEqual({ status: 'unavailable', truncated: false, entries: [] })
  expect(projectRuntimeStderr(() => 'AUTHORIZATION: Bearer fixture')).toEqual({ status: 'filtered', truncated: false, entries: [] })
  const old = '[oneiron runtime] Startup failed: fixture-private\n'
  const actual = 'Error: connect ECONNREFUSED fixture-host\nError [ERR_MODULE_NOT_FOUND]: /fixture/module\n'
  expect(projectRuntimeStderr(() => old + 'x'.repeat(8192) + actual)).toEqual({ status: 'available', truncated: true, entries: ['missingModule'] })
  expect(projectRuntimeStderr(() => old + 'x'.repeat(8192) + '\n' + actual)).toEqual({ status: 'available', truncated: true, entries: ['missingModule', 'network'] })
  expect(projectRuntimeStderr(() => old.repeat(7))).toEqual({ status: 'available', truncated: true, entries: Array(6).fill('startup') })
})

it('reads only the real selected client/process receipt and retires it on backend replacement', () => {
  const makeBackend = () => ({ key: 'same-key', cwd: target.cwd, sessionPath: target.sessionPath, phase: 'running',
    liveState: { backendId: 'view' }, client: { process: {}, getStderr: vi.fn(() => 'Error: connect ECONNREFUSED fixture') } })
  const original = makeBackend(), replacement = makeBackend()
  const unrelated = { ...makeBackend(), cwd: '/another' }
  const pool = new Map([[original.key, original], ['another', unrelated]])
  const sources = new WeakMap([original, unrelated].map(b => [b, { client: b.client, process: b.client.process,
    path: b.sessionPath, id: target.sessionId }] as const))
  const fields = {
    backendPool: pool, host: { nativeScopedEvents: true }, nativeStderrSources: sources,
    activeKey: 'another'
  }
  const bridge = Object.assign(Object.create(AgentBridge.prototype) as RuntimeDiagnosticsBridge, fields)
  expect(bridge.readNativeRuntimeDiagnostics({ ...target, sessionId: 'other' }).stderr.status).toBe('unavailable')
  expect(original.client.getStderr).not.toHaveBeenCalled()
  expect(bridge.readNativeRuntimeDiagnostics(target).stderr.entries).toEqual(['network'])
  pool.set(original.key, replacement)
  expect(bridge.readNativeRuntimeDiagnostics(target).stderr.status).toBe('unavailable')
  expect(replacement.client.getStderr).not.toHaveBeenCalled()
  expect(unrelated.client.getStderr).not.toHaveBeenCalled()
  expect(original.client.getStderr).toHaveBeenCalledTimes(1)
})

it('records actual resume preparation, then a scoped redacted failure, and clears on a new selection', async () => {
  let started!: () => void, fail!: (reason: Error) => void
  const entered = new Promise<void>(resolve => { started = resolve })
  const history = new Promise<void>((_, reject) => { fail = reject })
  const prepareResume = vi.fn(async () => { started(); await history; throw new Error('unexpected success') })
  const invoke = vi.fn(async () => ({ decision: 'trusted' }))
  const service = createNativeConversationService({ invoke, assertCurrent: () => {}, prepare: vi.fn(), prepareResume })
  const select = (t: typeof target) => service.request('conversation.select', JSON.stringify({ target: t }))
  await select(target)
  const resume = service.request('conversation.resume', JSON.stringify({ target }))
  await entered
  expect(service.diagnostics(target)).toMatchObject({ activity: 'preparing-resume', recent: [] })
  fail(new Error('fixture-private-path'))
  await resume
  const report = service.diagnostics(target)
  expect(report).toMatchObject({ activity: 'idle', recent: [{ operation: 'resume', outcome: 'not-sent', category: 'preparation-failed' }] })
  expect(JSON.stringify(report)).not.toContain('fixture-private-path')
  expect(invoke).toHaveBeenCalledTimes(1)
  expect(prepareResume).toHaveBeenCalledOnce()
  const next = { ...target, selectionRevision: 2 }
  await select(next)
  expect(service.diagnostics(next).recent).toEqual([])
  expect(() => service.diagnostics(target)).toThrow('stale-selection')
})
