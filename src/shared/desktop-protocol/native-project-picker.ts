import { isAbsolute } from 'node:path'
import { validateNativeConversationParams } from './native-conversation'

export function validateProjectMutation(value: unknown): { cwd: string } {
  const p = value as { cwd?: unknown } | null
  if (!p || typeof p !== 'object' || Object.keys(p).length !== 1 || !Object.hasOwn(p, 'cwd')
    || typeof p.cwd !== 'string' || !isAbsolute(p.cwd) || p.cwd.includes('\0')) {
    throw new Error('Invalid project picker path')
  }
  return { cwd: p.cwd }
}

export function validateProjectSelection(value: unknown) {
  const p = validateNativeConversationParams('conversation.select', value)
  if (p.viewEpoch === undefined || !isAbsolute(p.target.cwd) || p.target.sessionPath !== null || p.target.sessionId !== null) {
    throw new Error('Project picker requires a new draft target')
  }
  return p
}
