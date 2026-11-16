import { describe, expect, it } from 'vitest'
import { EXTERNAL_LINK_MAX_BYTES, isAllowedExternalLink } from '../../../src/shared/external-link'
import { isAllowedBrowserUrl } from '../../../src/shared/browser'

describe('explicit external URL admission', () => {
  it.each(['https://example.test/', 'http://localhost:3000/a?q=x#b', 'HTTPS://example.test/'])('accepts %s', url => {
    expect(isAllowedExternalLink(url)).toBe(true)
    expect(isAllowedBrowserUrl(url)).toBe(true)
  })
  it.each([undefined, null, {}, '', 'about:blank', 'file:///tmp/a', 'javascript:alert(1)',
    'mailto:user@example.test', '//example.test', '/relative', 'https://user:secret@example.test',
    'https://@example.test', 'https://example.test\\path', 'https://example.test/\n',
    ' https://example.test', 'https:///example.test/@user', 'https://'])('rejects %s', value => {
    // URL may repair malformed authorities; explicit syntax still requires an actual authority.
    expect(isAllowedExternalLink(value)).toBe(false)
  })
  it('bounds UTF-8 bytes, including Unicode paths, rather than only code units', () => {
    const prefix = 'https://example.test/'
    expect(isAllowedExternalLink(prefix + 'a'.repeat(EXTERNAL_LINK_MAX_BYTES - prefix.length))).toBe(true)
    expect(isAllowedExternalLink(prefix + 'a'.repeat(EXTERNAL_LINK_MAX_BYTES - prefix.length + 1))).toBe(false)
    expect(isAllowedExternalLink(prefix + '界'.repeat(3000))).toBe(false)
  })
  it('retains the legacy blank display URL without admitting it for external dispatch', () => {
    expect(isAllowedBrowserUrl('about:blank')).toBe(true)
    expect(isAllowedExternalLink('about:blank')).toBe(false)
  })
})
