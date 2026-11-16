import { describe, expect, it } from 'vitest'
import { parseNativeHistoryParams } from '../../../../src/shared/desktop-protocol/native-history'

const target = { cwd: '/project', sessionPath: '/sessions/a.jsonl', sessionId: 'sdk-session-a', selectionRevision: 1 }
const page = { target, before: null, limit: 200, sourceRevision: null }
const parsePage = (value: unknown) => parseNativeHistoryParams('session.history.page', JSON.stringify(value))
const parseIndex = (value: unknown) => parseNativeHistoryParams('session.history.index', JSON.stringify(value))

describe('native history parameter schema (unregistered)', () => {
  it('preserves exact targets, opaque receipts and safe cursor boundaries', () => {
    expect(parsePage(page)).toEqual(page)
    const bounded = { ...page, target: { ...target, selectionRevision: Number.MAX_SAFE_INTEGER },
      before: Number.MAX_SAFE_INTEGER, limit: 1, sourceRevision: 'opaque receipt: v1/xyz' }
    expect(parsePage(bounded)).toEqual(bounded)
    expect(parsePage({ ...page, before: 0 }).before).toBe(0)
    const index = { target, sourceRevision: 'r'.repeat(512) }
    expect(parseIndex(index)).toEqual(index)
    expect(parseIndex({ target, sourceRevision: null }).sourceRevision).toBeNull()
  })

  it('requires every field and rejects unknown target/parameter fields', () => {
    for (const value of [null, [], {}, { ...page, owner: 'claimed' },
      { ...page, target: { ...target, backend: 'claimed' } },
      { ...page, target: { ...target, sessionPath: undefined } },
      ...Object.keys(page).map(key => ({ ...page, [key]: undefined })),
      ...Object.keys(target).map(key => ({ ...page, target: { ...target, [key]: undefined } })),
    ]) expect(() => parsePage(value)).toThrow('Invalid native history parameters')
    expect(() => parseIndex(page)).toThrow()
    expect(() => parseIndex({ target })).toThrow()
    expect(() => parseIndex({ target, sourceRevision: null, before: null })).toThrow()
  })

  it('bounds paths, IDs, revisions and page numbers without coercion', () => {
    expect(parsePage({ ...page, target: { ...target, cwd: 'c'.repeat(4096), sessionPath: 'p'.repeat(4096),
      sessionId: 's'.repeat(512) } }).target.cwd.length).toBe(4096)
    for (const key of ['cwd', 'sessionPath', 'sessionId'] as const) {
      for (const value of ['', '\0', 1, 'x'.repeat(key === 'sessionId' ? 513 : 4097)]) {
        expect(() => parsePage({ ...page, target: { ...target, [key]: value } })).toThrow()
      }
    }
    for (const value of [0, -1, 1.5, Number.MAX_SAFE_INTEGER + 1, '1', null]) {
      expect(() => parsePage({ ...page, target: { ...target, selectionRevision: value } })).toThrow()
    }
    for (const value of [-1, 1.5, Number.MAX_SAFE_INTEGER + 1, '0']) {
      expect(() => parsePage({ ...page, before: value })).toThrow()
    }
    for (const value of [0, 201, 1.5, '1', null]) expect(() => parsePage({ ...page, limit: value })).toThrow()
    for (const value of ['', 'x'.repeat(513), '\0', 1, {}]) {
      expect(() => parsePage({ ...page, sourceRevision: value })).toThrow()
      expect(() => parseIndex({ target, sourceRevision: value })).toThrow()
    }
  })

  it('uses raw JSON duplicate, depth and canonical numeric-token checks', () => {
    const raw = JSON.stringify(page)
    for (const text of [
      raw.replace('"limit":200', '"limit":200,"limit":200'),
      raw.replace('"sessionId":', '"sessionId":"other","\\u0073essionId":'),
      raw.replace('"selectionRevision":1', '"selectionRevision":1,"selectionRevision":1'),
      raw.replace('"sourceRevision":null', '"sourceRevision":' + '['.repeat(10) + 'null' + ']'.repeat(10)),
      ...['-0', '1.0', '1e0', '9007199254740992', '1.0000000000000001'].map(token => raw.replace('"selectionRevision":1', `"selectionRevision":${token}`)),
      ...['-0', '0.0', '0e0', '9007199254740992'].map(token => raw.replace('"before":null', `"before":${token}`)),
      '{', ' '.repeat(64 * 1024 + 1),
    ]) expect(() => parseNativeHistoryParams('session.history.page', text)).toThrow()
    const index = JSON.stringify({ target, sourceRevision: null })
    expect(() => parseNativeHistoryParams('session.history.index', index.replace('"sourceRevision":null',
      '"sourceRevision":null,"sourceRevision":null'))).toThrow()
  })

  it('accepts primitive JSON only without reading supplied objects', () => {
    let reads = 0
    const object = new Proxy({}, { get() { reads++; throw new Error('getter') }, ownKeys() { reads++; throw new Error('keys') } })
    expect(() => parseNativeHistoryParams('session.history.page', object)).toThrow()
    expect(() => parseNativeHistoryParams('session.history.index', object)).toThrow()
    expect(reads).toBe(0)
  })
})
