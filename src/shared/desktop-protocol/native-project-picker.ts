import { isAbsolute } from 'node:path'
import { parseDesktopJson } from './handshake'
import { parseNativeConversationParams, validateNativeConversationParams, type NativeConversationParameters } from './native-conversation'

export function parseProjectMutation(raw: unknown): { cwd: string } {
  const parsed = parseDesktopJson(raw)
  return validateProjectMutation(parsed.ok ? parsed.value : null)
}
export function validateProjectMutation(value: unknown): { cwd: string } {
  const p = value as { cwd?: unknown } | null
  if (!p || typeof p !== 'object' || Object.keys(p).length !== 1 || !Object.hasOwn(p, 'cwd')
    || typeof p.cwd !== 'string' || !isAbsolute(p.cwd) || p.cwd.includes('\0')) {
    throw new Error('Invalid project picker path')
  }
  return { cwd: p.cwd }
}

export function parseProjectSelection(raw: unknown) {
  return projectSelection(parseNativeConversationParams('conversation.select', raw))
}
export function validateProjectSelection(value: unknown) {
  return projectSelection(validateNativeConversationParams('conversation.select', value))
}
function projectSelection(p: NativeConversationParameters['conversation.select']) {
  if (p.viewEpoch === undefined || !isAbsolute(p.target.cwd) || p.target.sessionPath !== null || p.target.sessionId !== null) {
    throw new Error('Project picker requires a new draft target')
  }
  return p
}
