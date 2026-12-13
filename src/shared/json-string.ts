// With Unicode matching a valid surrogate pair is a single non-surrogate scalar.
export function isUnicodeText(value: unknown): value is string {
  return typeof value === 'string' && !/[\uD800-\uDFFF]/u.test(value)
}

/** Largest whole-code-point prefix within JSON.stringify's escaped UTF-8 byte allowance, excluding quotes. */
export function jsonStringEnd(json: string, offset: number, remaining: number, finalCredit = 0): number {
  let end = offset, bytes = 0, fit = offset
  while (end < json.length) {
    const code = json.charCodeAt(end)
    let width = 1, size: number
    if (code === 0x22 || code === 0x5c) size = 2
    else if (code < 0x20) size = code === 8 || code === 9 || code === 10 || code === 12 || code === 13 ? 2 : 6
    else if (code < 0x80) size = 1
    else if (code < 0x800) size = 2
    else if (code >= 0xd800 && code <= 0xdfff) {
      const next = json.charCodeAt(end + 1)
      if (code <= 0xdbff && next >= 0xdc00 && next <= 0xdfff) { width = 2; size = 4 }
      else size = 6 // JSON.stringify's well-formed lone-surrogate escape.
    } else size = 3
    bytes += size
    if (bytes > remaining + finalCredit) return fit
    end += width
    // A terminal null cursor can save several scalars, not just the last byte.
    if (bytes <= remaining) fit = end
  }
  return end
}
