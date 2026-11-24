export const EXTERNAL_LINK_MAX_BYTES = 8192

/** Explicit HTTP(S) URLs only; validation never repairs or dispatches input. */
export function isAllowedExternalLink(input: unknown): input is string {
  if (typeof input !== 'string' || !input || input.length > EXTERNAL_LINK_MAX_BYTES
    || new TextEncoder().encode(input).byteLength > EXTERNAL_LINK_MAX_BYTES
    || /[\p{Cc}\p{White_Space}\\]/u.test(input)
    || !/^https?:\/\/[^/?#]+(?:[/?#]|$)/i.test(input) || /^https?:\/\/[^/?#]*@/i.test(input)) return false
  try {
    const url = new URL(input)
    return (url.protocol === 'http:' || url.protocol === 'https:') && !!url.hostname && !url.username && !url.password
  } catch { return false }
}
