import { mkdtemp, lstat, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { openAgentService } from '../../../../src/host/agent-service'
import { AGENT_READ_ONLY_METHODS, createReadOnlyAgentRuntime } from '../../../../src/host/agent-read-only'
import { AGENT_METHODS } from '../../../../src/shared/desktop-protocol/agent'

it('rejects mutation before handlers and freezes read-only mode across external path changes', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-readonly-service-'))
  const start = vi.spyOn(AgentBridge.prototype, 'start')
  const send = vi.spyOn(AgentBridge.prototype, 'send')
  const trust = vi.spyOn(AgentBridge.prototype, 'setProjectTrust')
  const paths = { userData: join(root, 'profile'), sdkAgentDir: join(root, 'unopened-sdk'),
    nodeExecutable: join(root, 'absent-node'), runtimeEntry: join(root, 'absent-runtime'), readOnly: true }
  let service: Awaited<ReturnType<typeof openAgentService>> | undefined
  let closed = false
  try {
    service = await openAgentService(paths, () => {})
    paths.readOnly = false
    expect(AGENT_READ_ONLY_METHODS).toEqual([
      'display.read', 'display.collections', 'control.status', 'session.list', 'session.state', 'session.entries',
      'session.history.page', 'session.history.index', 'permission.pending', 'question.pending'
    ])
    for (const method of AGENT_METHODS.filter(method => !(AGENT_READ_ONLY_METHODS as readonly string[]).includes(method))) {
      await expect(service.request({ kind: 'request', id: 1, method, params: null })).rejects.toThrow('Read-only')
    }
    expect(start).not.toHaveBeenCalled(); expect(send).not.toHaveBeenCalled(); expect(trust).not.toHaveBeenCalled()
    const status = await service.request({ kind: 'request', id: 2, method: 'control.status', params: null })
    expect(status).toMatchObject({ agentEnabled: false, readOnly: true, methods: [...AGENT_READ_ONLY_METHODS] })
    await expect(lstat(paths.sdkAgentDir)).rejects.toMatchObject({ code: 'ENOENT' })
    await service.shutdown(); closed = true
    await expect(lstat(join(paths.userData, '.pion-profile-writer.lock'))).rejects.toMatchObject({ code: 'ENOENT' })
  } finally {
    if (service && !closed) { try { await service.shutdown(); closed = true } catch { /* retain unknown profile */ } }
    start.mockRestore(); send.mockRestore(); trust.mockRestore()
    if (closed) await rm(root, { recursive: true, force: true })
  }
})

it('read-only runtime refuses client creation before SDK construction or OS preflight', () => {
  const runtime = createReadOnlyAgentRuntime('/fixture/absent-runtime')
  expect(runtime.cliPath()).toBe('/fixture/absent-runtime')
  expect(() => runtime.createClient({} as never)).toThrow('refuses SDK client creation')
})
