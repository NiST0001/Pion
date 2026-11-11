import { createHash } from 'node:crypto'
import type { PolicyExecutionRequest } from '../shared/desktop-protocol/policy-runtime'

type Permission = NonNullable<PolicyExecutionRequest['permission']>
const intents = new WeakMap<object, Map<string, { name: string; cwd: string; digest: string; permission?: Permission }>>()
function digest(input: unknown): string { return createHash('sha256').update(JSON.stringify(input)).digest('hex') }

/** Called by the generated first-party gate in the same SDK runtime. Not a renderer API. */
export function recordPermissionIntent(event: { toolCallId: string; toolName: string; input: unknown }, ctx: { cwd: string }, request?: Omit<Permission, 'canRemember'>) {
  if (!event.input || typeof event.input !== 'object' || typeof event.toolCallId !== 'string' || !event.toolCallId) throw new Error('Missing actual SDK tool admission')
  const entries = intents.get(event.input) ?? new Map()
  const forced = request && (request.risks.length > 0 || request.toolName === 'codemode' || request.toolName === 'pion_computer_observe' || request.toolName === 'pion_computer_act')
  entries.set(event.toolCallId, { name: event.toolName, cwd: ctx.cwd, digest: digest(event.input), permission: request ? { ...request, summary: request.summary.slice(0, 180), detail: request.detail.slice(0, 4000), canRemember: !forced,
    subagent: event.toolCallId.startsWith('subagent-') } : undefined })
  intents.set(event.input, entries)
}

/** Single consumption binds the first-party classification to the actual validated execute arguments. */
export function takePermissionIntent(id: string, name: string, input: unknown, cwd: string): Permission | undefined {
  if (process.env.PION_POLICY_OWNER_REQUIRED !== '1') return undefined
  if (!input || typeof input !== 'object') throw new Error('SDK tool admission unavailable')
  const entries = intents.get(input), intent = entries?.get(id)
  entries?.delete(id)
  if (!intent || intent.name !== name || intent.cwd !== cwd || intent.digest !== digest(input)) throw new Error('SDK tool admission changed before execution')
  return intent.permission
}
