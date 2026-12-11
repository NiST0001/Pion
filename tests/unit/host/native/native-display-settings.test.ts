import { describe, expect, it, vi } from 'vitest'
import type * as fs from 'node:fs/promises'
import { NativeDisplaySettingsStore } from '../../../../src/host/native/system/display-settings'
import { projectRendererDisplay, nativeDisplayResponse, parseNativeDisplayDocument } from '../../../../src/shared/native-display-settings'
import { parseNativeDisplayReadParams } from '../../../../src/shared/desktop-protocol/native-display-settings'
import { parseNativeReadingDocument, parseNativeReadingParams } from '../../../../src/shared/desktop-protocol/native-reading'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { isAgentReadOnlyMethod } from '../../../../src/host/agent-read-only'
import { defaultDockLayout } from '../../../../src/shared/native-layout-migration'
import type { RendererMigrationSnapshot } from '../../../../src/shared/native-data-migration'

const snapshot = (entries: RendererMigrationSnapshot['entries'] = []): RendererMigrationSnapshot => ({ version: 1, origin: 'file://old-origin', entries, future: { untouched: true } })
const entry = (key: string, kind: RendererMigrationSnapshot['entries'][number]['kind'], value: unknown) => ({ key, kind, version: 1, value: JSON.stringify(value) })
const reading = (cwd: string, path: string, position: unknown) => entry('pion:conversation-reading-v1:' + JSON.stringify([cwd, path]), 'reading', position)

/** Synthetic descriptors only: no real filesystem, profile, system, SDK or network. */
function fixture() {
  let raw = JSON.stringify(projectRendererDisplay(snapshot()).display)
  let exists = true, closeError: unknown, readError: unknown
  let gate: Promise<void> | undefined
  let inode = 1n
  const stat = () => ({ dev: 1n, ino: inode, size: BigInt(Buffer.byteLength(raw)), nlink: 1n, mtimeNs: 1n, ctimeNs: 1n,
    isFile: () => true, isSymbolicLink: () => false })
  const close = vi.fn(async () => { if (closeError) throw closeError })
  const io = { readFile: vi.fn(async () => {
    if (gate) await gate
    if (readError) throw readError
    if (!exists) throw Object.assign(new Error('absent'), { code: 'ENOENT' })
    return raw
  }), lstat: vi.fn(async () => { if (!exists) throw Object.assign(new Error('absent'), { code: 'ENOENT' }); return stat() }),
    open: vi.fn(async () => ({ stat: async () => stat(), close,
      read: async (buffer: Buffer, offset: number, length: number, position: number) => {
        if (gate) await gate
        if (readError) throw readError
        const bytes = Buffer.from(raw).subarray(position, position + length)
        bytes.copy(buffer, offset)
        return { bytesRead: bytes.length, buffer }
      } })) } as unknown as typeof fs
  return { io, close, raw: (v: string) => { raw = v }, exists: (v: boolean) => { exists = v },
    closeError: (v: unknown) => { closeError = v }, readError: (v: unknown) => { readError = v },
    gate: (v: Promise<void>) => { gate = v }, changeIdentity: () => { inode++ } }
}

describe('native display metadata (source-only regressions)', () => {
  it('freezes collections per successful read and pages actual JSON bytes without truncating items', async () => {
    const f = fixture()
    const favorites = Array.from({ length: 100 }, (_, i) => `/session/${i}-${'中'.repeat(300)}`)
    f.raw(JSON.stringify(projectRendererDisplay(snapshot([
      entry('pion:session-favorites-v1', 'favorites', favorites),
      entry('pion:session-order-v2', 'sort', { '/cwd': ['/session/2', '/session/1'] })
    ])).display))
    const store = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io)
    await expect(store.collections('{"kind":"snapshot"}', () => {})).rejects.toThrow('read required')
    const display = await store.read('{}', () => {})
    const frozen = await store.collections('{"kind":"snapshot"}', () => {}) as any
    expect(frozen.display).toEqual(display)
    const collected: string[] = []
    let offset: number | null = 0
    while (offset !== null) {
      const page = await store.collections(JSON.stringify({ kind: 'favorites', snapshotId: frozen.snapshotId, offset, limit: 64 }), () => {}) as any
      expect(page.items.length).toBeLessThanOrEqual(64)
      collected.push(...page.items); offset = page.nextOffset
    }
    expect(collected).toEqual(favorites)
    const sort = await store.collections(JSON.stringify({ kind: 'sort', snapshotId: frozen.snapshotId, offset: 0, limit: 1 }), () => {}) as any
    expect(sort.items).toEqual([{ key: 'pion:session-order-v2', order: { '/cwd': ['/session/2', '/session/1'] } }])
    f.exists(false)
    await store.read('{}', () => {})
    await expect(store.collections(JSON.stringify({ kind: 'sort', snapshotId: frozen.snapshotId, offset: 0, limit: 1 }), () => {})).rejects.toThrow('retired')
    expect(await store.collections('{"kind":"snapshot"}', () => {})).toMatchObject({ totalFavorites: 0, totalSort: 0 })
    await store.shutdown()
  })
  it('keeps the last successful frozen snapshot when a subsequent read fails closed', async () => {
    const f = fixture(), store = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io)
    await store.read('{}', () => {})
    const before = await store.collections('{"kind":"snapshot"}', () => {})
    f.readError(new Error('closed read failed'))
    await expect(store.read('{}', () => {})).rejects.toThrow('closed read failed')
    expect(await store.collections('{"kind":"snapshot"}', () => {})).toEqual(before)
    await store.shutdown()
  })
  it('keeps complete same-cwd sort arrays beyond the old fragment and collection budgets', async () => {
    const f = fixture(), paths = Array.from({ length: 300 }, (_, i) => `/session/${i}-${'中'.repeat(100)}`)
    f.raw(JSON.stringify(projectRendererDisplay(snapshot([entry('pion:session-order-v2', 'sort', { '/cwd': paths })])).display))
    const store = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io)
    await store.read('{}', () => {})
    const snap = await store.collections('{"kind":"snapshot"}', () => {}) as any
    expect(snap.display.preserved.sort).toBe(1); expect(snap.totalSort).toBe(1)
    const restored: string[] = []; let offset: number | null = 0
    while (offset !== null) {
      const page = await store.collections(JSON.stringify({ kind: 'sort', snapshotId: snap.snapshotId, offset, limit: 64 }), () => {}) as any
      expect(Buffer.byteLength(JSON.stringify(page))).toBeGreaterThan(32768)
      for (const item of page.items) restored.push(...item.order['/cwd'])
      offset = page.nextOffset
    }
    expect(restored).toEqual(paths); await store.shutdown()
  })
  it('keeps large individual entries and rejects malformed collection requests', async () => {
    const f = fixture()
    f.raw(JSON.stringify(projectRendererDisplay(snapshot([entry('pion:session-favorites-v1', 'favorites', ['x'.repeat(33000)])])).display))
    const store = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io)
    await store.read('{}', () => {})
    const snap = await store.collections('{"kind":"snapshot"}', () => {}) as any
    await expect(store.collections(JSON.stringify({ kind: 'favorites', snapshotId: snap.snapshotId, offset: 0, limit: 1 }), () => {})).resolves.toMatchObject({ items: ['x'.repeat(33000)] })
    for (const raw of ['{"kind":"snapshot","fileRoot":"/"}', '{"kind":"snapshot","kind":"snapshot"}', JSON.stringify({ kind: 'favorites', snapshotId: snap.snapshotId, offset: 0, limit: 0 })]) {
      await expect(store.collections(raw, () => {})).rejects.toThrow()
    }
    await store.shutdown()
  })
  it('uses the actual theme Store before an imported display cache or absent snapshot', async () => {
    const f = fixture()
    f.raw(JSON.stringify(projectRendererDisplay(snapshot([
      { key: 'pion:theme', kind: 'display', version: 1, value: 'terracotta-light' }
    ])).display))
    const store = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io, async () => 'division-dark')
    expect(await store.read('{}', () => {})).toMatchObject({ state: 'ready', themeId: 'division-dark' })
    f.exists(false)
    expect(await store.read('{}', () => {})).toMatchObject({ state: 'ready', themeId: 'division-dark' })
    const broken = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io, async () => { throw new Error('bad theme source') })
    await expect(broken.read('{}', () => {})).rejects.toThrow('bad theme source')
    await store.shutdown(); await broken.shutdown()
  })

  it('preserves full origin/source/extension fields and projects only known fields', () => {
    const source = snapshot([
      { key: 'pion:theme', kind: 'display', version: 1, value: 'division-dark' },
      entry('pion:dock-visibility-v1', 'visibility', { projects: false, chat: true, browser: true, future: 'private' }),
      entry('pion:session-favorites-v1', 'favorites', ['/actual/session']),
      entry('pion:session-order-v2', 'sort', { '/actual/cwd': ['/actual/session'] }),
      { key: 'pion:metrics:show-duration', kind: 'display', version: 1, value: 'false' },
      { key: 'pion:dock-layout-v3', kind: 'layout', version: 3, value: JSON.stringify(defaultDockLayout()) }
    ])
    const { display } = projectRendererDisplay(source)
    expect(display.sourceSnapshot).toEqual(source)
    expect(display.legacyOrigin).toBe(source.origin)
    expect(parseNativeDisplayDocument(JSON.stringify({ ...display, future: 7 })).future).toBe(7)
    const response = nativeDisplayResponse(display)
    expect(response).toMatchObject({ state: 'ready', themeId: 'division-dark', visibility: { projects: false, chat: true },
      preferences: { showDuration: false }, preserved: { favorites: 1, sort: 1, unsupported: ['layout-metadata-only'] } })
    expect(JSON.stringify(response)).not.toContain('/actual')
    expect(JSON.stringify(response)).not.toContain('private')
  })

  it('imports end and real non-end identities with their original reference and signed offset', () => {
    const source = snapshot([
      reading('/cwd', '/one', { version: 1, end: true, offset: 17 }),
      reading('/cwd', '/two', { version: 1, end: false, entryId: 'actual-sdk-user', offset: -25.5 })
    ])
    const projected = projectRendererDisplay(source)
    expect(projected.reading.records).toEqual([
      { cwd: '/cwd', sessionPath: '/one', position: { follow: true, entryId: null, offset: 0 } },
      { cwd: '/cwd', sessionPath: '/two', position: { follow: false, entryId: 'actual-sdk-user', offset: -25.5, reference: 'legacy-user-anchor-v1' } }
    ])
    expect(projected.display.reading).toBe(2)
    expect(projected.display.sourceSnapshot).toEqual(source)
    expect(projected.display.unsupported).not.toContain('legacy-reading-reference')
    expect(parseNativeDisplayDocument(JSON.stringify({ ...projected.display, unsupported: ['legacy-reading-reference'] })).reading).toBe(2)
    expect(() => projectRendererDisplay(snapshot([reading('/cwd', '/two', { version: 1, end: false, offset: -25.5 })]))).toThrow()
    expect(projectRendererDisplay(snapshot([reading('/cwd', '/two', { version: 1, end: false, entryId: 'id', offset: 10_000_001 })])).reading.records[0].position.offset).toBe(10_000_001)
    expect(() => projectRendererDisplay(snapshot([source.entries[0], source.entries[0]]))).toThrow()
    expect(() => projectRendererDisplay(snapshot([{ ...source.entries[0], key: 'pion:conversation-reading-v1:["/cwd", "/one"]' }]))).toThrow()
    expect(() => projectRendererDisplay(snapshot([{ ...source.entries[0], value: '{"version":1,"end":true,"end":false,"offset":0}' }]))).toThrow()
  })

  it('keeps strict position shapes and requires a non-following actual ID for the legacy reference', () => {
    const target = { cwd: '/cwd', sessionPath: '/one', selectionRevision: 1 }
    const valid = { entryId: 'id', offset: -2.5, follow: false, reference: 'legacy-user-anchor-v1' }
    expect(parseNativeReadingParams('reading.set', JSON.stringify({ target, position: valid })).position).toEqual(valid)
    expect(parseNativeReadingParams('reading.set', JSON.stringify({ target, position: { entryId: 'id', offset: 0, follow: false } })).position.entryId).toBe('id')
    for (const position of [{ ...valid, follow: true }, { ...valid, entryId: null }, { ...valid, reference: 'other' }]) {
      expect(() => parseNativeReadingParams('reading.set', JSON.stringify({ target, position }))).toThrow()
      expect(() => parseNativeReadingDocument(JSON.stringify({ version: 1, records: [{ cwd: '/cwd', sessionPath: '/one', position }] }))).toThrow()
    }
  })

  it('preserves complete response metadata beyond the former response budget', () => {
    const display = projectRendererDisplay(snapshot()).display
    display.unsupported = Array.from({ length: 4000 }, () => 'legacy-preference')
    expect(nativeDisplayResponse(display).preserved.unsupported).toEqual(display.unsupported)
  })

  it('rejects hidden chat in source and persisted documents', () => {
    expect(() => projectRendererDisplay(snapshot([entry('pion:dock-visibility-v1', 'visibility', { chat: false })]))).toThrow()
    const display = projectRendererDisplay(snapshot()).display
    expect(() => parseNativeDisplayDocument(JSON.stringify({ ...display, visibility: { chat: false } }))).toThrow()
  })

  it('requires raw empty params and lets readonly read display while rejecting every business request', () => {
    expect(parseNativeDisplayReadParams('{}')).toEqual({})
    for (const raw of ['null', '[]', '{"owner":1}', '{"x":1,"x":2}']) expect(() => parseNativeDisplayReadParams(raw)).toThrow()
    expect(() => parseNativeDisplayReadParams({})).toThrow()
    expect(parseAgentRequest('{"kind":"request","id":1,"method":"display.read","params":{}}').method).toBe('display.read')
    expect(isAgentReadOnlyMethod('display.read')).toBe(true)
    expect(isAgentReadOnlyMethod('business.request')).toBe(false)
    expect(isAgentReadOnlyMethod('agent.start')).toBe(false)
  })

  it('constructs without IO; absent is read-only and a later explicit request can discover an imported file', async () => {
    const f = fixture(), store = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io)
    expect(f.io.lstat).not.toHaveBeenCalled()
    expect(f.io.open).not.toHaveBeenCalled()
    f.exists(false)
    expect(await store.read('{}', () => {})).toMatchObject({ state: 'absent' })
    f.exists(true)
    expect(await store.read('{}', () => {})).toMatchObject({ state: 'ready' })
    await store.shutdown()
    await expect(store.read('{}', () => {})).rejects.toThrow('retired')
  })

  it('bad read and foreign versions preserve bytes and permit explicit retry after ordinary closure', async () => {
    const f = fixture(), store = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io)
    f.raw('{bad')
    await expect(store.read('{}', () => {})).rejects.toThrow()
    f.raw('{"version":9}')
    await expect(store.read('{}', () => {})).rejects.toThrow()
    f.raw(JSON.stringify(projectRendererDisplay(snapshot()).display))
    f.readError(new Error('ordinary closed failure'))
    await expect(store.read('{}', () => {})).rejects.toThrow('ordinary closed failure')
    f.readError(undefined)
    expect(await store.read('{}', () => {})).toMatchObject({ state: 'ready' })
    expect(f.io.readFile).toHaveBeenCalledTimes(4)
    await store.shutdown()
  })

  it('releases a settled legacy-tagged read error and permits explicit retry', async () => {
    const f = fixture(), store = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io)
    f.readError(Object.assign(new Error('unknown'), { closeUnknown: true }))
    await expect(store.read('{}', () => {})).rejects.toThrow('unknown')
    f.readError(undefined)
    await expect(store.read('{}', () => {})).resolves.toMatchObject({ state: 'ready' })
    await expect(store.shutdown()).resolves.toBeUndefined()
    expect(f.io.readFile).toHaveBeenCalledTimes(2)
  })

  it('shutdown waits real pending reads; retired admission never releases their lane early', async () => {
    const f = fixture(), store = new NativeDisplaySettingsStore('/profile/pion-native-display.json', f.io)
    let release!: () => void
    f.gate(new Promise<void>(resolve => { release = resolve }))
    const work = store.read('{}', () => {})
    let closed = false
    const close = store.shutdown().then(() => { closed = true })
    await Promise.resolve(); await Promise.resolve()
    expect(closed).toBe(false)
    await expect(store.read('{}', () => {})).rejects.toThrow('retired')
    release(); await work; await close
    expect(f.io.readFile).toHaveBeenCalledTimes(1)
  })
})
