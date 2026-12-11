export interface QuestionSettings { timeoutMinutes: number | null }
export const DEFAULT_QUESTION_SETTINGS: Readonly<QuestionSettings> = Object.freeze({ timeoutMinutes: 10 })
export const QUESTION_WAIT_WIDGET_KEY = 'pion:question-wait:v1'
/** Node/SDK setTimeout accepts a signed 32-bit millisecond delay. */
export const QUESTION_TIMEOUT_MAX_MS = 0x7fffffff

export function validateQuestionSettings(value: unknown): QuestionSettings {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('AI 提问设置无效')
  const timeoutMinutes = (value as QuestionSettings).timeoutMinutes
  if (timeoutMinutes !== null && (!Number.isInteger(timeoutMinutes) || timeoutMinutes < 1 || timeoutMinutes * 60_000 > QUESTION_TIMEOUT_MAX_MS)) {
    throw new Error('AI 提问等待时间须为正整数分钟且在计时器范围内，或不自动超时')
  }
  return { timeoutMinutes }
}

/** Private host metadata; not a title-based permission or authentication boundary. */
export interface QuestionWaitMetadata {
  version: 1
  nonce: string
  toolCallId: string
  phase: 'begin' | 'end'
  timeoutMs: number | null
}

export function parseQuestionWaitMetadata(lines: unknown): QuestionWaitMetadata | undefined {
  if (!Array.isArray(lines) || lines.length !== 1 || typeof lines[0] !== 'string') return undefined
  try {
    const value = JSON.parse(lines[0]) as QuestionWaitMetadata
    if (!value || typeof value !== 'object' || Array.isArray(value)
      || value.version !== 1 || typeof value.nonce !== 'string' || !value.nonce
      || typeof value.toolCallId !== 'string' || !value.toolCallId
      || (value.phase !== 'begin' && value.phase !== 'end')
      || (value.timeoutMs !== null && (!Number.isInteger(value.timeoutMs) || value.timeoutMs < 1 || value.timeoutMs > QUESTION_TIMEOUT_MAX_MS))) return undefined
    return { version: 1, nonce: value.nonce, toolCallId: value.toolCallId, phase: value.phase, timeoutMs: value.timeoutMs }
  } catch { return undefined }
}
