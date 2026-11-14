import { EXTERNAL_LINK_MAX_BYTES, isAllowedExternalLink } from './external-link'

// Legacy URL helpers remain pure; no guest session or partition is allocated.
export const BROWSER_BLANK_URL = 'about:blank'
export const BROWSER_URL_MAX_LENGTH = EXTERNAL_LINK_MAX_BYTES

export function isAllowedBrowserUrl(input: unknown): input is string {
  return input === BROWSER_BLANK_URL || isAllowedExternalLink(input)
}

/** Legacy address-bar convenience; external-link dispatch uses strict validation. */
export function normalizeBrowserUrl(input: unknown): string | null {
  if (typeof input !== 'string' || input.length > BROWSER_URL_MAX_LENGTH) return null
  let value = input.trim()
  if (value === BROWSER_BLANK_URL) return value
  const local = /^(?:localhost|127\.0\.0\.1)(?::\d+)?(?:[/?#]|$)/i.test(value)
  if (local) value = `http://${value}`
  else if (/^[^/:?#]+\.\w+:\d+(?:[/?#]|$)/.test(value) || !/^[a-z][a-z\d+.-]*:/i.test(value)) value = `https://${value}`
  if (!isAllowedExternalLink(value)) return null
  const normalized = new URL(value).href
  return isAllowedExternalLink(normalized) ? normalized : null
}
