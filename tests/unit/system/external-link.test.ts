import { describe, expect, it } from 'vitest'
import { isAllowedExternalLink } from '../../../src/shared/external-link'

describe('explicit external URL admission', () => {
  it.each(['https://example.test/', 'http://localhost:3000/a?q=x#b', 'HTTPS://example.test/',
    'https://user:secret@example.test', 'https://@example.test', 'https://example.test\\path',
    'https://example.test/\n', ' https://example.test', 'https:///example.test/@user'])('accepts %s', url => {
    expect(isAllowedExternalLink(url)).toBe(true)
  })
  it.each([undefined, null, {}, '', 'about:blank', 'file:///tmp/a', 'javascript:alert(1)',
    'mailto:user@example.test', '//example.test', '/relative', 'https://'])('rejects %s', value => {
    expect(isAllowedExternalLink(value)).toBe(false)
  })
  it('accepts actual HTTP URLs beyond the retired byte cap', () => {
    const prefix = 'https://example.test/'
    expect(isAllowedExternalLink(prefix + 'a'.repeat(20_000))).toBe(true)
    expect(isAllowedExternalLink(prefix + '界'.repeat(20_000))).toBe(true)
  })
})
