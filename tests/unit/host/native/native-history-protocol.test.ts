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

  it('keeps escaped paths and live probes within the actual G1 frame budget', () => {
    const value = { ...page, target: { ...target, cwd: '\u0001'.repeat(4096), sessionPath: '\u0001'.repeat(4096),
      sessionId: '\u0001'.repeat(512) }, sourceRevision: '\u0001'.repeat(512),
      liveProbes: Array.from({ length: 40 }, (_, index) => `sdk:${index}-${'x'.repeat(480)}`) }
    const raw = JSON.stringify(value)
    expect(raw.length).toBeGreaterThan(64 * 1024)
    expect(Buffer.byteLength(raw, 'utf8')).toBeLessThan(1024 * 1024)
    expect(parseNativeHistoryParams('session.history.page', raw)).toEqual(value)
  })

  it('accepts private index pages only with safe offsets and pinned continuation revisions', () => {
    expect(parseIndex({ target, sourceRevision: null, cursor: 0, limit: 4096 }).cursor).toBe(0)
    expect(parseIndex({ target, sourceRevision: 'source', cursor: Number.MAX_SAFE_INTEGER, limit: 1 }).cursor)
      .toBe(Number.MAX_SAFE_INTEGER)
    for (const cursor of [-1, 0.5, '1', null, Number.MAX_SAFE_INTEGER + 1]) {
      expect(() => parseIndex({ target, sourceRevision: 'source', cursor })).toThrow()
    }
    expect(() => parseIndex({ target, sourceRevision: null, cursor: 1 })).toThrow()
    expect(parseIndex({ target, sourceRevision: 'source', limit: 4097 }).limit).toBe(4097)
    for (const limit of [0, -1, 0.5, '1', null]) {
      expect(() => parseIndex({ target, sourceRevision: 'source', limit })).toThrow()
    }
  })

  it('accepts an optional index snapshot UUID only with a non-null source revision', () => {
    const snapshotId = 'history-12345678-1234-1234-1234-123456789abc'
    const frozen = { target, sourceRevision: 'opaque receipt', snapshotId }
    expect(parseIndex(frozen)).toEqual(frozen)
    expect(parseIndex({ ...frozen, cursor: 10, limit: 20 })).toEqual({ ...frozen, cursor: 10, limit: 20 })
    expect(parseIndex({ target, sourceRevision: null })).not.toHaveProperty('snapshotId')
    expect(() => parseIndex({ ...frozen, sourceRevision: null })).toThrow()
    for (const snapshotId of [null, '', 1, [], {}, 'sdk-id', 'history-'.padEnd(44, '0'),
      frozen.snapshotId.toUpperCase(), `${frozen.snapshotId}\n`, `${frozen.snapshotId}\0`, `${frozen.snapshotId}a`]) {
      expect(() => parseIndex({ ...frozen, snapshotId })).toThrow()
    }
    expect(parsePage({ ...page, sourceRevision: frozen.sourceRevision, snapshotId })).not.toHaveProperty('snapshotId')
    expect(() => parseNativeHistoryParams('session.history.index', JSON.stringify(frozen)
      .replace('"snapshotId":', `"snapshotId":"${snapshotId}","snapshotId":`))).toThrow()
  })

  it('accepts fresh exact anchors alongside live probes and rejects pinned or positional anchors', () => {
    for (const anchorEntryId of ['sdk-entry', 'x'.repeat(513)]) {
      const anchored = { ...page, anchorEntryId, liveProbes: ['sdk:entry', 'input:message'] }
      expect(parsePage(anchored)).toEqual(anchored)
      expect(parsePage({ ...page, anchorEntryId }).anchorEntryId).toBe(anchorEntryId)
    }
    const span = { ...page, windowed: true, anchorEntryId: 'top', throughEntryId: 'bottom' }
    expect(parsePage(span)).toEqual(span)
    const cached = { ...span, cachedRevision: 'r1' }
    expect(parsePage(cached)).toEqual(cached)
    for (const patch of [{ windowed: undefined }, { before: 2 }, { sourceRevision: 'old' }, { cachedRevision: '' }, { windowPreview: true }]) {
      expect(() => parsePage({ ...cached, ...patch })).toThrow()
    }
    for (const patch of [{ windowed: undefined }, { anchorEntryId: undefined }, { throughEntryId: '' }, { throughEntryId: 1 }]) {
      expect(() => parsePage({ ...span, ...patch })).toThrow()
    }
    const tail = { ...page, windowed: true, tailFromEntryId: 'first-visible' }
    expect(parsePage(tail)).toEqual(tail)
    for (const patch of [{ windowed: undefined }, { before: 2 }, { sourceRevision: 'old' }, { anchorEntryId: 'jump' }, { windowPreview: true }]) {
      expect(() => parsePage({ ...tail, ...patch })).toThrow()
    }
    for (const anchorEntryId of ['', '\0', null, 1, []]) {
      expect(() => parsePage({ ...page, anchorEntryId })).toThrow()
    }
    expect(() => parsePage({ ...page, anchorEntryId: 'entry', before: 0 })).toThrow()
    expect(() => parsePage({ ...page, anchorEntryId: 'entry', sourceRevision: 'revision' })).toThrow()
    expect(() => parseIndex({ target, sourceRevision: null, anchorEntryId: 'entry' })).toThrow()
    expect(() => parsePage({ ...page, anchorEntryId: 'entry', liveProbes: ['sdk:'] })).toThrow()
    expect(() => parsePage({ ...page, anchorEntryId: 'entry', liveProbes: ['sdk:a', 'sdk:a'] })).toThrow()
    const raw = JSON.stringify({ ...page, anchorEntryId: 'entry' })
    expect(() => parseNativeHistoryParams('session.history.page',
      raw.replace('"anchorEntryId":"entry"', '"anchorEntryId":"entry","anchorEntryId":"other"'))).toThrow()
  })

  it('accepts fixed-transfer starts and pinned continuations through the existing page schema', () => {
    const transfer = { snapshotId: null, offset: 0, baseRevision: null }
    expect(parsePage({ ...page, transfer }).transfer).toEqual(transfer)
    const continuation = { snapshotId: 'history-12345678-1234-1234-1234-123456789abc', offset: 200, baseRevision: 'base' }
    expect(parsePage({ ...page, sourceRevision: 'pinned', transfer: continuation }).transfer).toEqual(continuation)
    expect(parsePage({ ...page, transfer: { ...transfer, extra: true } }).transfer).toEqual(transfer)
    for (const invalid of [null, {}, { ...transfer, offset: 1 },
      { ...transfer, offset: -1 }, { ...transfer, offset: 0.5 }, { ...transfer, baseRevision: '' },
      { ...continuation, snapshotId: 'invented-sdk-id' }]) {
      expect(() => parsePage({ ...page, transfer: invalid })).toThrow()
    }
    expect(() => parsePage({ ...page, transfer, sourceRevision: 'fresh-must-be-null' })).toThrow()
    expect(() => parsePage({ ...page, transfer: continuation })).toThrow()
    expect(() => parsePage({ ...page, transfer, before: 0 })).toThrow()
    expect(() => parsePage({ ...page, transfer, anchorEntryId: 'anchor' })).toThrow()
    expect(() => parseIndex({ target, sourceRevision: null, transfer })).toThrow()
    const raw = JSON.stringify({ ...page, transfer })
    expect(() => parseNativeHistoryParams('session.history.page', raw.replace('"offset":0', '"offset":0,"offset":0'))).toThrow()
  })

  it('requires every field and projects only history parameters', () => {
    expect(parsePage({ ...page, owner: 'claimed', target: { ...target, backend: 'claimed' } })).toEqual(page)
    for (const value of [null, [], {}, { ...page, target: { ...target, sessionPath: undefined } },
      ...Object.keys(page).map(key => ({ ...page, [key]: undefined })),
      ...Object.keys(target).map(key => ({ ...page, target: { ...target, [key]: undefined } })),
    ]) expect(() => parsePage(value)).toThrow('Invalid native history parameters')
    expect(parseIndex(page)).toEqual({ target, sourceRevision: null, limit: page.limit })
    expect(() => parseIndex({ target })).toThrow()
    expect(parseIndex({ target, sourceRevision: null, before: null })).not.toHaveProperty('before')
  })

  it('keeps long identities and validates page numbers without coercion', () => {
    const long = { ...page, target: { ...target, cwd: 'c'.repeat(4097), sessionPath: 'p'.repeat(4097),
      sessionId: 's'.repeat(513) }, sourceRevision: 'r'.repeat(513), limit: 201 }
    expect(parsePage(long)).toEqual(long)
    for (const key of ['cwd', 'sessionPath', 'sessionId'] as const) {
      for (const value of ['', '\0', 1]) {
        expect(() => parsePage({ ...page, target: { ...target, [key]: value } })).toThrow()
      }
    }
    for (const value of [0, -1, 1.5, Number.MAX_SAFE_INTEGER + 1, '1', null]) {
      expect(() => parsePage({ ...page, target: { ...target, selectionRevision: value } })).toThrow()
    }
    for (const value of [-1, 1.5, Number.MAX_SAFE_INTEGER + 1, '0']) {
      expect(() => parsePage({ ...page, before: value })).toThrow()
    }
    for (const value of [0, 1.5, '1', null]) expect(() => parsePage({ ...page, limit: value })).toThrow()
    for (const value of ['', '\0', 1, {}]) {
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
