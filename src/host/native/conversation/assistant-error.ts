import { isContextOverflow, isRetryableAssistantError, type AssistantMessage } from '@earendil-works/pi-ai'

// Only fixed display categories cross the native pipe. Provider diagnostics can
// contain credentials, request bodies and private paths even on the first line.
export const ASSISTANT_ERROR = '_pionAssistantError'
// The bridge's display-only object spreads retain symbol keys; the SDK's JSON
// transport and the native serializer never accept them from input.
export const LIVE_ASSISTANT_ERROR = Symbol('native final assistant error')
export function assistantErrorKind(message: AssistantMessage | Record<string, unknown>): string {
  if (typeof message.errorMessage !== 'string') return 'unknown'
  // Both callers have the failed assistant envelope, before display redaction.
  const failed = message as AssistantMessage
  const sample = message.errorMessage
  if (isContextOverflow(failed) || /context_length_exceeded/i.test(sample)) return 'context'
  const retryable = isRetryableAssistantError(failed)
  if (/workplace_individual_usage_limit_exceeded/i.test(sample)) return 'workspace-limit'
  if (!retryable && /quota|usage[ _]?limit|available balance|billing|allowance|out of budget|"code"\s*:\s*"?1308\b/i.test(sample)) return 'quota'
  if (/token expired|expired token|invalid_grant|refresh token|session expired|unauthorized|^401\b/i.test(sample)) return 'auth'
  if (/forbidden|^403\b/i.test(sample)) return 'permission'
  if (/rate[ _-]?limit|too many requests|^429\b/i.test(sample)) return 'rate-limit'
  if (/model (?:not found|does not exist|is not available)|unsupported model/i.test(sample)) return 'model'
  if (/timed? ?out|ETIMEDOUT|^504\b/i.test(sample)) return 'timeout'
  if (/stream.*(?:closed|disconnect|interrupted)|ended the response before|incomplete response/i.test(sample)) return 'interrupted'
  if (/fetch failed|network error|ECONNREFUSED|EAI_AGAIN|socket hang up/i.test(sample)) return 'network'
  if (/\b(?:status(?: code)?[: ]+|HTTP )401\b|\binvalid_api_key\b/i.test(sample)) return 'auth'
  if (/\b(?:status(?: code)?[: ]+|HTTP )403\b|\bpermission_denied\b/i.test(sample)) return 'permission'
  if (/\b(?:status(?: code)?[: ]+|HTTP )429\b|\brate_limit_exceeded\b/i.test(sample)) return 'rate-limit'
  if (/\bmodel_not_found\b/i.test(sample)) return 'model'
  if (/\b(?:ECONNRESET|ENOTFOUND|ETIMEDOUT)\b/i.test(sample)) return 'network'
  if (/\b(?:status(?: code)?[: ]+|HTTP )5\d\d\b/i.test(sample)) return 'service'
  if (/\bcontent_policy_violation\b/i.test(sample)) return 'policy'
  if (/\binvalid_request_error\b/i.test(sample)) return 'request'
  return retryable ? 'retryable' : 'unknown'
}

export const historyAssistantErrors = new WeakMap<object, string>()
