export const PION_MESSAGE_IDENTITY_TYPE = 'pion-message-identity'

/** Display correlation only; these identifiers carry no authorization. */
export interface MessageIdentity {
  version: 1
  runtimeId: string
  inputId: string
  entryId: string
  role: 'user' | 'assistant' | 'toolResult'
  cwd: string
  sessionId: string
  sessionPath: string
}

const fields = ['version', 'runtimeId', 'inputId', 'entryId', 'role', 'cwd', 'sessionId', 'sessionPath']
const identity = (value: unknown, max = 512): value is string => typeof value === 'string'
  && value.length > 0 && value.length <= max && !value.includes('\0')

/** Exact payload schema; JSON syntax/duplicate-key validation belongs to the transport. */
export function parseMessageIdentity(raw: unknown): MessageIdentity | undefined {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return
  const value = raw as Record<string, unknown>
  const keys = Reflect.ownKeys(value)
  if (keys.length !== fields.length || fields.some(key => !Object.hasOwn(value, key))
    || keys.some(key => typeof key !== 'string' || !fields.includes(key))) return
  if (value.version !== 1 || !identity(value.runtimeId) || !identity(value.inputId) || !identity(value.entryId)
    || !identity(value.sessionId) || !identity(value.cwd, 32768) || !identity(value.sessionPath, 32768)
    || (value.role !== 'user' && value.role !== 'assistant' && value.role !== 'toolResult')) return
  return { version: 1, runtimeId: value.runtimeId, inputId: value.inputId, entryId: value.entryId,
    role: value.role, cwd: value.cwd, sessionId: value.sessionId, sessionPath: value.sessionPath }
}
