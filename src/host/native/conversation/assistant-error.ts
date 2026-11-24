// Only fixed display categories cross the native pipe. Provider diagnostics can
// contain credentials, request bodies and private paths even on the first line.
export const ASSISTANT_ERROR = '_pionAssistantError'
// The bridge's display-only object spreads retain symbol keys; the SDK's JSON
// transport and the native serializer never accept them from input.
export const LIVE_ASSISTANT_ERROR = Symbol('native final assistant error')
export function assistantErrorKind(value: unknown): string {
  const sample = typeof value === 'string' && value.length <= 4096 ? value : ''
  if (/\binsufficient_quota\b|\bquota exceeded\b/i.test(sample)) return 'quota'
  if (/\bcontext_length_exceeded\b|\bmaximum context length\b/i.test(sample)) return 'context'
  if (/\b(?:status(?: code)?[: ]+|HTTP )401\b|\binvalid_api_key\b/i.test(sample)) return 'auth'
  if (/\b(?:status(?: code)?[: ]+|HTTP )403\b|\bpermission_denied\b/i.test(sample)) return 'permission'
  if (/\b(?:status(?: code)?[: ]+|HTTP )429\b|\brate_limit_exceeded\b/i.test(sample)) return 'rate-limit'
  if (/\bmodel_not_found\b/i.test(sample)) return 'model'
  if (/\b(?:ECONNRESET|ENOTFOUND|ETIMEDOUT)\b/i.test(sample)) return 'network'
  if (/\b(?:status(?: code)?[: ]+|HTTP )5\d\d\b/i.test(sample)) return 'service'
  if (/\bcontent_policy_violation\b/i.test(sample)) return 'policy'
  if (/\binvalid_request_error\b/i.test(sample)) return 'request'
  return 'unknown'
}

export const historyAssistantErrors = new WeakMap<object, string>()
