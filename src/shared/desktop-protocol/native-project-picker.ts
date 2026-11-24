import { isAbsolute } from 'node:path'
import { parseDesktopJson } from './handshake'
import { parseNativeConversationParams } from './native-conversation'

export function parseProjectMutation(raw: unknown): { cwd: string } {
  const parsed = parseDesktopJson(raw, 32 * 1024)
  const p = parsed.ok ? parsed.value as { cwd?: unknown } | null : null
  if (!p || typeof p !== 'object' || Object.keys(p).length !== 1 || !Object.hasOwn(p, 'cwd')
    || typeof p.cwd !== 'string' || !isAbsolute(p.cwd) || p.cwd.length > 4096 || p.cwd.includes('\0')) {
    throw new Error('Invalid project picker path')
  }
  return { cwd: p.cwd }
}

export function parseProjectSelection(raw: unknown) {
  const p = parseNativeConversationParams('conversation.select', raw)
  if (p.viewEpoch === undefined || !isAbsolute(p.target.cwd) || p.target.sessionPath !== null || p.target.sessionId !== null) {
    throw new Error('Project picker requires a new draft target')
  }
  return p
}
