import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { duplexPair } from 'node:stream'
import { attachPolicyOwnerPipe, connectPermissionRuntimeChannel } from '../../../../src/host/policy-pipe'
import { createPermissionToolWrapper } from '../../../../src/main/agent/permission-runtime'
import { ToolPermissionStore } from '../../../../src/main/tool-permissions'
import { expect, it, vi } from 'vitest'
import type { ToolPermissionRisk } from '../../../../src/shared/types'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { parseDesktopJson } from '../../../../src/shared/desktop-protocol/handshake'

it('accepts escaped business text within the shared G1 frame budget', () => {
  const message = '\\'.repeat(9000)
  const text = JSON.stringify({ kind: 'request', id: 1, method: 'agent.send', params: { message } })
  expect(text.length).toBeGreaterThan(16384)
  expect(parseDesktopJson(text).ok).toBe(true)
  expect(parseAgentRequest(text).params).toEqual({ message })
  const largerMessage = 'x'.repeat(12001)
  expect(parseAgentRequest(JSON.stringify({ kind: 'request', id: 2, method: 'agent.send', params: { message: largerMessage } })).params)
    .toEqual({ message: largerMessage })
})

it.each([
  { toolName: 'read', risks: [], canRemember: true },
  { toolName: 'screenshot', risks: [], canRemember: true },
  { toolName: 'codemode', risks: [], canRemember: false },
  { toolName: 'bash', risks: ['destructive-command'] as ToolPermissionRisk[], canRemember: false }
])('preserves actual $toolName permission classification', async ({ toolName, risks, canRemember }) => {
  const { recordPermissionIntent, takePermissionIntent } = await import('../../../../src/host/policy-client')
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '1')
  try {
    const input = { path: 'note.txt' }, cwd = '/fixture'
    recordPermissionIntent({ toolName, toolCallId: 'call', input }, { cwd }, {
      toolName, category: 'external', policyCategories: ['external'], summary: 'fixture', detail: 'fixture', risks
    })
    expect(takePermissionIntent('call', toolName, input, cwd)).toMatchObject({
      toolName, category: 'external', policyCategories: ['external'], risks, canRemember
    })
    expect(() => takePermissionIntent('call', toolName, input, cwd)).toThrow('SDK tool admission changed')
  } finally { vi.unstubAllEnvs() }
})

it('preserves the generated gate API at the actual configured policy-client entry', async () => {
  const config = await readFile(new URL('../../../../scripts/native-dev-runtime.mjs', import.meta.url), 'utf8')
  expect(config).toMatch(/'policy-client':\s*'src\/host\/policy-client\.ts'/)
  expect(config).toContain("preserveEntrySignatures: 'strict'")
  const policy = await import('../../../../src/host/policy-client')
  expect(typeof policy.recordPermissionIntent).toBe('function')
  expect(typeof policy.takePermissionIntent).toBe('function')
  const pipe = await readFile(new URL('../../../../src/host/policy-pipe.ts', import.meta.url), 'utf8')
  expect(pipe).toContain('connectPermissionRuntimeChannel(new Socket({ fd: 3, readable: true, writable: true }), runDesktop)')
})

it('enforces owner policy deny on the actual private framed channel before tool execution', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-policy-entry-'))
  const store = new ToolPermissionStore(() => root)
  const [ownerStream, runtimeStream] = duplexPair()
  const authorize = vi.fn(async () => () => {})
  const owner = attachPolicyOwnerPipe(ownerStream, { cwd: root, store,
    questions: async () => ({ timeoutMinutes: null }), authorize, assertCurrent: () => {} })
  const runtime = connectPermissionRuntimeChannel(runtimeStream)
  vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '1')
  try {
    await Promise.all([owner.ready, runtime.ready])
    const { recordPermissionIntent } = await import('../../../../src/host/policy-client')
    const execute = vi.fn(async () => ({ content: [{ type: 'text', text: 'executed' }], details: {} }))
    const wrapped = createPermissionToolWrapper(runtime.channel, { cwd: root, categories: () => ['write'] })({
      name: 'write', execute
    } as never) as unknown as { execute(id: string, input: object): Promise<unknown> }
    await store.setPolicy(root, { write: 'deny' })
    const input = { path: 'note.txt', content: 'fixture' }
    recordPermissionIntent({ toolCallId: 'denied', toolName: 'write', input }, { cwd: root })
    await expect(wrapped.execute('denied', input)).rejects.toThrow()
    expect(execute).not.toHaveBeenCalled()
    expect(authorize).toHaveBeenCalledOnce() // Captured owner admission runs before Store's independent deny.

    await store.setPolicy(root, { write: 'allow' })
    recordPermissionIntent({ toolCallId: 'allowed', toolName: 'write', input }, { cwd: root })
    await expect(wrapped.execute('allowed', input)).resolves.toMatchObject({ content: [{ text: 'executed' }] })
    expect(execute).toHaveBeenCalledExactlyOnceWith('allowed', input)
    expect(authorize).toHaveBeenCalledTimes(2)
  } finally {
    vi.unstubAllEnvs()
    await owner.confirmProcessExit()
    ownerStream.destroy(); runtimeStream.destroy()
    await store.shutdown()
    await rm(root, { recursive: true, force: true })
  }
})
