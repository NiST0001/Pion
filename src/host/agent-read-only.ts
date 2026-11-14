import type { AgentMethod } from '../shared/desktop-protocol/agent'
import type { AgentRuntimeFactory } from './agent-runtime'

export const AGENT_READ_ONLY_METHODS = Object.freeze([
  'display.read', 'display.collections', 'control.status', 'session.list', 'session.state', 'session.entries', 'session.history.page', 'session.history.index',
  'permission.pending', 'question.pending'
] as const satisfies readonly AgentMethod[])

export function agentReadOnlyMode(value: unknown): boolean {
  if (value !== undefined && typeof value !== 'boolean') throw new Error('Invalid read-only mode')
  return value === true
}
export function isAgentReadOnlyMethod(method: string): boolean {
  return (AGENT_READ_ONLY_METHODS as readonly string[]).includes(method)
}

/** No SDK client object or filesystem preflight is created, even on an accidental start path. */
export function createReadOnlyAgentRuntime(runtimeEntry: string): AgentRuntimeFactory {
  return Object.freeze({
    cliPath: () => runtimeEntry,
    createClient: () => { throw new Error('Read-only host refuses SDK client creation') }
  })
}
