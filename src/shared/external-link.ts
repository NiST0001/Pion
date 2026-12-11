/** Explicit HTTP(S) URLs only; validation never repairs or dispatches input. */
export function isAllowedExternalLink(input: unknown): input is string {
  if (typeof input !== 'string' || !input) return false
  try {
    const url = new URL(input)
    return (url.protocol === 'http:' || url.protocol === 'https:') && !!url.hostname
  } catch { return false }
}
