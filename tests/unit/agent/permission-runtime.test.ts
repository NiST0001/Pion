import { describe, expect, it, vi } from 'vitest'
import { Type } from 'typebox'
import { Agent, type AgentTool } from '@earendil-works/pi-agent-core'
import { createFauxCore, fauxAssistantMessage, fauxToolCall } from '@earendil-works/pi-ai/providers/faux'
import type { PermissionRuntimeChannel } from '../../../src/shared/desktop-protocol/policy-runtime'
import { createPermissionToolWrapper, installPermissionExecutionBoundary } from '../../../src/main/agent/permission-runtime'
import { recordPermissionIntent } from '../../../src/host/policy-client'

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => { resolve = done })
  return { promise, resolve }
}
function channel() {
  return {
    beginExecution: vi.fn(async () => ({ leaseId: 'lease' })),
    endExecution: vi.fn(async () => {}),
    getQuestionSettings: vi.fn(), retire: vi.fn(), shutdown: vi.fn()
  } as unknown as PermissionRuntimeChannel & { beginExecution: ReturnType<typeof vi.fn>; endExecution: ReturnType<typeof vi.fn> }
}
function tool(name: string, execute: AgentTool['execute']): AgentTool {
  return { name, label: name, description: name, parameters: Type.Object({}), execute }
}

describe('permission execution boundary', () => {
  it('forwards the gate intent at actual execution once, including forced single-use risk', async () => {
    vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '1')
    try {
      const api = channel()
      const execute = vi.fn(async () => ({ content: [], details: undefined }))
      const wrapped = createPermissionToolWrapper(api, { cwd: '/w', categories: () => ['read'] })(tool('read', execute))
      const input = { path: 'secret' }
      const permission = { toolName: 'read', category: 'read' as const, policyCategories: ['read' as const], summary: 'read', detail: 'secret', risks: ['sensitive-path' as const] }
      recordPermissionIntent({ toolCallId: 'call', toolName: 'read', input }, { cwd: '/w' }, permission)
      await wrapped.execute('call', input)
      expect(api.beginExecution).toHaveBeenCalledWith({ toolCallId: 'call', toolName: 'read', cwd: '/w', categories: ['read'], permission: { ...permission, canRemember: false, subagent: false } })
      await expect(wrapped.execute('call', input)).rejects.toThrow('admission changed')
      expect(execute).toHaveBeenCalledOnce()
      expect(api.beginExecution).toHaveBeenCalledOnce()
    } finally { vi.unstubAllEnvs() }
  })

  it('rejects gate intents whose input, tool or cwd changes before admission', async () => {
    vi.stubEnv('PION_POLICY_OWNER_REQUIRED', '1')
    try {
      const api = channel()
      const execute = vi.fn(async () => ({ content: [], details: undefined }))
      const wrapped = createPermissionToolWrapper(api, { cwd: '/w', categories: () => ['read'] })(tool('read', execute))
      const changed = { path: 'a' }
      recordPermissionIntent({ toolCallId: 'changed', toolName: 'read', input: changed }, { cwd: '/w' })
      changed.path = 'b'
      await expect(wrapped.execute('changed', changed)).rejects.toThrow('admission changed')
      const wrongTool = {}
      recordPermissionIntent({ toolCallId: 'tool', toolName: 'write', input: wrongTool }, { cwd: '/w' })
      await expect(wrapped.execute('tool', wrongTool)).rejects.toThrow('admission changed')
      const wrongCwd = {}
      recordPermissionIntent({ toolCallId: 'cwd', toolName: 'read', input: wrongCwd }, { cwd: '/elsewhere' })
      await expect(wrapped.execute('cwd', wrongCwd)).rejects.toThrow('admission changed')
      expect(api.beginExecution).not.toHaveBeenCalled()
      expect(execute).not.toHaveBeenCalled()
    } finally { vi.unstubAllEnvs() }
  })

  it('rejects same-category input changes while execution admission waits', async () => {
    const admission = deferred<{ leaseId: string }>()
    const api = channel()
    api.beginExecution.mockReturnValue(admission.promise)
    const execute = vi.fn(async () => ({ content: [], details: undefined }))
    const input = { path: 'approved.txt' }
    const wrapped = createPermissionToolWrapper(api, { cwd: '/w', categories: () => ['read'] })(tool('read', execute))
    const pending = wrapped.execute('call', input)
    input.path = 'different.txt'
    admission.resolve({ leaseId: 'lease' })
    await expect(pending).rejects.toThrow('identity changed')
    expect(execute).not.toHaveBeenCalled()
    expect(api.endExecution).toHaveBeenCalledWith('lease')
  })

  it('holds the lease until the original promise settles even after abort', async () => {
    const pending = deferred<{ content: []; details: undefined }>()
    const api = channel()
    const args = { path: 'x' }
    let receiver: unknown
    const original = tool('read', function (this: unknown, _id, input) {
      receiver = this
      expect(input).toBe(args)
      return pending.promise
    })
    Object.freeze(original)
    const wrap = createPermissionToolWrapper(api, { cwd: '/work', categories: () => ['read'] })
    const controller = new AbortController()
    const execution = wrap(original).execute('call', args, controller.signal)
    await vi.waitFor(() => expect(receiver).toBe(original))
    controller.abort()
    expect(api.endExecution).not.toHaveBeenCalled()
    expect(api.beginExecution).toHaveBeenCalledWith({ toolCallId: 'call', toolName: 'read', cwd: '/work', categories: ['read'] })
    pending.resolve({ content: [], details: undefined })
    await execution
    expect(api.endExecution).toHaveBeenCalledOnce()
    expect(api.endExecution).toHaveBeenCalledWith('lease')
  })

  it('releases after a throw; rejects admission before execute', async () => {
    const api = channel()
    const execute = vi.fn(async () => { throw new Error('tool failure') })
    const wrapped = createPermissionToolWrapper(api, { cwd: '/w', categories: () => ['write'] })(tool('write', execute))
    await expect(wrapped.execute('id', {})).rejects.toThrow('tool failure')
    expect(api.endExecution).toHaveBeenCalledOnce()
    api.beginExecution.mockRejectedValueOnce(new Error('denied'))
    await expect(wrapped.execute('id2', {})).rejects.toThrow('denied')
    expect(execute).toHaveBeenCalledOnce()
    expect(api.endExecution).toHaveBeenCalledOnce()
  })

  it('ends an admitted lease without executing when cancellation wins during admission', async () => {
    const api = channel()
    const admission = deferred<{ leaseId: string }>()
    api.beginExecution.mockReturnValueOnce(admission.promise)
    const execute = vi.fn(async () => ({ content: [], details: undefined }))
    const wrapped = createPermissionToolWrapper(api, { cwd: '/w', categories: () => ['read'] })(tool('read', execute))
    const controller = new AbortController()
    const execution = wrapped.execute('id', {}, controller.signal)
    controller.abort()
    admission.resolve({ leaseId: 'late' })
    await expect(execution).rejects.toThrow('aborted')
    expect(execute).not.toHaveBeenCalled()
    expect(api.endExecution).toHaveBeenCalledWith('late')
  })

  it('covers state replacement, array mutation and the separate callable registry', async () => {
    const api = channel()
    const run = vi.fn(async () => ({ content: [], details: undefined }))
    let list = [tool('read', run)]
    const state = { get tools() { return list }, set tools(value: AgentTool[]) { list = value.slice() } }
    let callable = [tool('mcp__server__run', run)]
    const session = {
      agent: { state },
      getAllTools: () => [{ name: 'read', sourceInfo: { source: 'builtin' } }, { name: 'mcp__server__run', sourceInfo: { source: 'extension' } }],
      _getCallableTools: () => callable
    }
    installPermissionExecutionBoundary(session, api, { cwd: '/work' })
    await session.agent.state.tools[0].execute('a', {})
    session.agent.state.tools = [tool('write', run)]
    await session.agent.state.tools[0].execute('b', {})
    session.agent.state.tools.push(tool('bash', run))
    await session.agent.state.tools[1].execute('c', {})
    callable = [tool('mcp__server__run', run)]
    await session._getCallableTools()[0].execute('d', {})
    expect(api.beginExecution.mock.calls.map(([request]) => request.categories)).toEqual([
      ['read'], ['write'], ['shell'], ['read', 'write', 'shell', 'network', 'external']
    ])
    expect(api.endExecution).toHaveBeenCalledTimes(4)
  })

  it('wraps tools returned by hooks installed after the boundary', async () => {
    const api = channel()
    const run = vi.fn(async () => ({ content: [], details: undefined }))
    let list: AgentTool[] = []
    const state = { get tools() { return list }, set tools(value: AgentTool[]) { list = value.slice() } }
    const session = { agent: { state, prepareRequest: undefined as undefined | (() => Promise<{ context: { tools: AgentTool[] } }>) }, getAllTools: () => [], _getCallableTools: () => [] }
    installPermissionExecutionBoundary(session, api, { cwd: '/w' })
    session.agent.prepareRequest = async () => ({ context: { tools: [tool('read', run)] } })
    const result = await session.agent.prepareRequest()
    await result.context.tools[0].execute('hook', {})
    expect(api.beginExecution).toHaveBeenCalledOnce()
    expect(api.endExecution).toHaveBeenCalledOnce()
  })

  it('copies frozen closure arrays before the SDK snapshots them and preserves frozen accessor receivers', async () => {
    const api = channel()
    const execute = vi.fn(async () => ({ content: [], details: undefined }))
    const original = tool('read', execute)
    Object.defineProperty(original, 'description', { enumerable: true, configurable: false, get() {
      expect(this).toBe(original)
      return 'getter'
    } })
    Object.freeze(original)
    let list = Object.freeze([original]) as unknown as AgentTool[]
    const state = { get tools() { return list }, set tools(value: AgentTool[]) { list = value.slice() } }
    const session = { agent: { state }, getAllTools: () => [], _getCallableTools: () => [] }
    installPermissionExecutionBoundary(session, api, { cwd: '/w' })
    expect(session.agent.state.tools[0].description).toBe('getter')
    expect(Object.getOwnPropertyDescriptor(session.agent.state.tools[0], 'description')?.configurable).toBe(false)
    await session.agent.state.tools[0].execute('frozen', {})
    expect(api.beginExecution).toHaveBeenCalledOnce()
  })

  it('preserves inherited private accessor receivers on frozen tools', () => {
    class ToolDescriptor {
      #description = 'private'
      get description() { return this.#description }
    }
    const item = Object.assign(new ToolDescriptor(), { name: 'read', label: 'read', parameters: Type.Object({}), execute: async () => ({ content: [], details: undefined }) })
    Object.freeze(item)
    const wrapped = createPermissionToolWrapper(channel(), { cwd: '/w', categories: () => ['read'] })(item)
    expect(wrapped.description).toBe('private')
    expect(Object.getOwnPropertyDescriptor(wrapped, 'description')?.get).toBeTypeOf('function')
  })

  it('retains one category lease for each inherited child execution', async () => {
    const api = channel()
    const wrap = createPermissionToolWrapper(api, { cwd: '/w', categories: (name) => name === 'oneiron_subagents' ? [] : name === 'read' ? ['read'] : ['write'] })
    const pending = deferred<{ content: []; details: undefined }>()
    const read = wrap(tool('read', () => pending.promise))
    const write = wrap(tool('write', async () => ({ content: [], details: undefined })))
    const subagents = wrap(tool('oneiron_subagents', async () => {
      // The child adapter copies each already wrapped parent tool and forwards
      // execution; it does not install another permission boundary.
      const childRead = { ...read, execute: (...args: Parameters<AgentTool['execute']>) => read.execute(...args) }
      const childWrite = { ...write, execute: (...args: Parameters<AgentTool['execute']>) => write.execute(...args) }
      await Promise.all([childRead.execute('child-read', {}), childWrite.execute('child-write', {})])
      return { content: [], details: undefined }
    }))
    const running = subagents.execute('batch', {})
    await vi.waitFor(() => expect(api.beginExecution).toHaveBeenCalledTimes(3))
    expect(api.beginExecution.mock.calls.map(([request]) => request.categories)).toEqual([[], ['read'], ['write']])
    expect(api.endExecution).toHaveBeenCalledTimes(1)
    pending.resolve({ content: [], details: undefined })
    await running
    expect(api.endExecution).toHaveBeenCalledTimes(3)
  })

  it('rejects replacement execute and changed categories after queued admission', async () => {
    const api = channel()
    const admission = deferred<{ leaseId: string }>()
    api.beginExecution.mockReturnValueOnce(admission.promise)
    const original = vi.fn(async () => ({ content: [], details: undefined }))
    const replacement = vi.fn(async () => ({ content: [], details: undefined }))
    let current = original
    const item = tool('read', original)
    Object.defineProperty(item, 'execute', { get() { expect(this).toBe(item); return current }, configurable: true })
    const wrapped = createPermissionToolWrapper(api, { cwd: '/w', categories: () => ['read'] })(item)
    const execution = wrapped.execute('replace', {})
    current = replacement
    admission.resolve({ leaseId: 'replacement' })
    await expect(execution).rejects.toThrow('identity changed')
    expect(original).not.toHaveBeenCalled()
    expect(replacement).not.toHaveBeenCalled()
    expect(api.endExecution).toHaveBeenCalledWith('replacement')

    const next = deferred<{ leaseId: string }>()
    api.beginExecution.mockReturnValueOnce(next.promise)
    const input = { write: false }
    const classified = createPermissionToolWrapper(api, { cwd: '/w', categories: (_name, args) => (args as typeof input).write ? ['write'] : ['read'] })(tool('read', original))
    const second = classified.execute('changed', input)
    input.write = true
    next.resolve({ leaseId: 'changed' })
    await expect(second).rejects.toThrow('identity changed')
    expect(original).not.toHaveBeenCalled()
    expect(api.endExecution).toHaveBeenCalledWith('changed')
  })

  it('rejects a source change while admission is pending', async () => {
    const api = channel()
    const admission = deferred<{ leaseId: string }>()
    api.beginExecution.mockReturnValueOnce(admission.promise)
    const execute = vi.fn(async () => ({ content: [], details: undefined }))
    let source = 'builtin'
    let list = [tool('read', execute)]
    const state = { get tools() { return list }, set tools(value: AgentTool[]) { list = value.slice() } }
    const session = { agent: { state }, getAllTools: () => [{ name: 'read', sourceInfo: { source } }], _getCallableTools: () => [] }
    installPermissionExecutionBoundary(session, api, { cwd: '/w' })
    const running = state.tools[0].execute('source', {})
    source = 'extension'
    admission.resolve({ leaseId: 'source' })
    await expect(running).rejects.toThrow('source changed')
    expect(execute).not.toHaveBeenCalled()
    expect(api.endExecution).toHaveBeenCalledWith('source')
  })

  it('does not report completion until end acknowledgement and propagates failure', async () => {
    const api = channel()
    const end = deferred<void>()
    api.endExecution.mockReturnValueOnce(end.promise)
    let settled = false
    const wrapped = createPermissionToolWrapper(api, { cwd: '/w', categories: () => ['write'] })(tool('write', async () => ({ content: [], details: undefined })))
    const result = wrapped.execute('id', {}).finally(() => { settled = true })
    await vi.waitFor(() => expect(api.endExecution).toHaveBeenCalledOnce())
    expect(settled).toBe(false)
    end.resolve()
    await result
    api.endExecution.mockRejectedValueOnce(new Error('end unknown'))
    await expect(wrapped.execute('id2', {})).rejects.toThrow('end unknown')
  })

  it('wraps the real SDK Agent closure snapshot without a request hook', async () => {
    const api = channel()
    const fixture = createFauxCore({ api: 'p1-fixture', provider: 'p1-fixture', models: [{ id: 'p1-fixture' }] })
    fixture.setResponses([fauxAssistantMessage([fauxToolCall('read', {}, { id: 'snapshot' })], { stopReason: 'toolUse' }), fauxAssistantMessage('done')])
    const execute = vi.fn(async () => ({ content: [], details: undefined }))
    const agent = new Agent({ initialState: { model: fixture.models[0], tools: [tool('read', execute)] }, streamFn: fixture.streamSimple })
    const session = { agent, getAllTools: () => [], _getCallableTools: () => [] }
    installPermissionExecutionBoundary(session, api, { cwd: '/w' })
    await agent.prompt('fixture')
    expect(execute).toHaveBeenCalledOnce()
    expect(api.beginExecution).toHaveBeenCalledWith(expect.objectContaining({ toolCallId: 'snapshot', categories: ['read'] }))
  })

  it('uses the real SDK Agent context snapshot and hook replacement for tool execution', async () => {
    const api = channel()
    const fixture = createFauxCore({ api: 'p1-fixture', provider: 'p1-fixture', models: [{ id: 'p1-fixture' }] })
    fixture.setResponses([fauxAssistantMessage([fauxToolCall('read', {}, { id: 'sdk-call' })], { stopReason: 'toolUse' }), fauxAssistantMessage('done')])
    const execute = vi.fn(async () => ({ content: [], details: undefined }))
    const agent = new Agent({ initialState: { model: fixture.models[0], tools: [tool('read', execute)] }, streamFn: fixture.streamSimple })
    const session = { agent, getAllTools: () => [], _getCallableTools: () => [] }
    installPermissionExecutionBoundary(session, api, { cwd: '/w' })
    // A late hook supplies a fresh, otherwise unwrapped executable context.
    agent.prepareRequest = async (request) => ({ context: { ...request.context, tools: [tool('read', execute)] } })
    await agent.prompt('fixture')
    expect(execute).toHaveBeenCalledOnce()
    expect(api.beginExecution).toHaveBeenCalledWith(expect.objectContaining({ toolCallId: 'sdk-call', categories: ['read'] }))
    expect(api.endExecution).toHaveBeenCalledOnce()
    expect(agent.state.messages.some((message) => message.role === 'toolResult')).toBe(true)
  })

  it('fails closed for an unknown SDK layout', () => {
    const session = { agent: { state: { tools: [] } }, getAllTools: () => [] }
    expect(() => installPermissionExecutionBoundary(session, channel(), { cwd: '/work' })).toThrow('Unsupported SDK')
  })
})
