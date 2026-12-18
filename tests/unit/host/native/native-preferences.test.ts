import { afterEach, describe, expect, it, vi } from 'vitest'
import * as fs from 'node:fs/promises'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { NativeDisplaySettingsStore } from '../../../../src/host/native/system/display-settings'
import { nativeDisplayResponse, parseNativeDisplayDocument, projectRendererDisplay } from '../../../../src/shared/native-display-settings'
import { RELEASE_NOTES } from '../../../../src/shared/release-notes'
import { createNativePreferencesDomain } from '../../../../src/host/native/business/preferences'
import { createNativeBusinessService } from '../../../../src/host/native/business/registry'

const temporary: string[] = []
afterEach(async () => { await Promise.all(temporary.splice(0).map(path => rm(path, { recursive: true, force: true }))) })
const target = { cwd: '/project', sessionPath: '/session.jsonl', sessionId: 'id', selectionRevision: 1 }
function fixture(readOnly = false, releaseNotes: readonly { version: string; date?: string; changes: readonly string[] }[] =
  Array.from({ length: 21 }, (_, index) => ({ version: String(index), changes: [`complete ${index}`] })), migrationProfile?: string) {
  const snapshot = { active: true, backendId: 'existing', autoRetry: false }
  const lease = { backendId: 'existing', assertCurrent: vi.fn(), read: vi.fn(async () => snapshot), set: vi.fn(async () => {}) }
  const display = { read: vi.fn(async () => ({ themeId: 'plain-dark' })), patchPreferences: vi.fn(async () => ({ preferences: { showCost: false } })) }
  const setTheme = vi.fn(async () => {}), captureExisting = vi.fn(() => lease)
  const domain = createNativePreferencesDomain({ display: display as never, setTheme, captureExisting, readOnly,
    migration: migrationProfile ? 'ready' : undefined,
    about: { version: 'app', sdkVersion: 'sdk', nodeVersion: 'node', profileDir: migrationProfile ?? '/profile', agentDir: '/agent',
      releaseNotes },
    diagnostics: () => [{ title: 'Host', detail: 'safe summary' }] })
  const service = createNativeBusinessService({ domains: [domain], ownerId: 1, assertCurrent() {}, assertTarget() {} })
  let revision = 0
  const request = (operation: string, args: unknown = {}, selected: typeof target | null = null) => service.request(JSON.stringify({
    domain: 'preferences', operation, args, target: selected, intentRevision: ++revision }))
  return { request, service, lease, display, setTheme, captureExisting }
}

describe('native preferences', () => {
  it('schedules migration only after explicit confirmation in the default interactive profile', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'oneiron-preferences-')); temporary.push(directory)
    for (const f of [fixture(), fixture(true, [], directory)]) {
      await expect(f.request('migration.set', { confirmed: true })).rejects.toThrow()
      await f.service.shutdown()
    }
    const f = fixture(false, [], directory)
    expect((await f.request('read')).payload).toMatchObject({ migration: 'ready' })
    await expect(f.request('migration.set', {})).rejects.toThrow()
    expect(await fs.readdir(directory)).toEqual([])
    expect((await f.request('migration.set', { confirmed: true })).payload).toEqual({ migration: 'pending' })
    expect(JSON.parse(await readFile(join(directory, '.migrate-pion.json'), 'utf8'))).toEqual({ confirmed: true })
    expect((await f.request('read')).payload).toMatchObject({ migration: 'pending' })
    await f.service.shutdown()
  })
  it('patches only preferences while retaining imported and unknown records, and retries settled read failures', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'pion-preferences-')); temporary.push(directory)
    const file = join(directory, 'display.json')
    const document = projectRendererDisplay({ version: 1, origin: 'imported', entries: [
      { version: 1, kind: 'favorites', key: 'pion:session-favorites-v1', value: '["/old-session"]' }
    ] }).display
    document.future = { retained: true }
    document.nativePreferencesV1 = { futurePreference: { retained: true } }
    await writeFile(file, JSON.stringify(document))
    const store = new NativeDisplaySettingsStore(file)
    expect(await store.patchPreferences({ showCost: false, historyNavGap: 7 }, () => {})).toMatchObject({ preferences: { showCost: false, historyNavGap: 7 } })
    expect(JSON.parse(await readFile(file, 'utf8'))).toMatchObject({ ...document, nativePreferencesV1: { futurePreference: { retained: true }, showCost: false, historyNavGap: 7 } })
    await writeFile(file, '{bad')
    await expect(store.patchPreferences({ showDuration: true }, () => {})).rejects.toThrow()
    expect(await readFile(file, 'utf8')).toBe('{bad')
    await writeFile(file, JSON.stringify(document))
    await store.patchPreferences({ showDuration: true }, () => {})
    expect(await store.read({}, () => {})).toMatchObject({ preferences: { showDuration: true } })
    await expect(store.patchPreferences({ historyNavGap: 17 }, () => {})).rejects.toThrow()
    await store.shutdown()
  })
  it('restores new session placement and only accepts top or bottom in display edits', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'pion-preferences-')); temporary.push(directory)
    const file = join(directory, 'display.json')
    const store = new NativeDisplaySettingsStore(file)
    const saved = await store.patchPreferences({ newSessionPosition: 'bottom' }, () => {})
    expect(saved.preferences).toEqual({ newSessionPosition: 'bottom' })
    await store.shutdown()
    const reopened = new NativeDisplaySettingsStore(file)
    expect((await reopened.read({}, () => {})).preferences).toEqual(saved.preferences)
    await expect(reopened.patchPreferences({ newSessionPosition: 'middle' }, () => {})).rejects.toThrow()
    await expect(reopened.patchPreferences({ newSessionPosition: 'top', future: 1 }, () => {})).rejects.toThrow()
    expect((await reopened.patchPreferences({ newSessionPosition: 'top' }, () => {})).preferences)
      .toEqual({ newSessionPosition: 'top' })
    await reopened.shutdown()
  })
  it('keeps absent defaults sparse, serializes patches, and confirms writes through a fresh read', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'pion-preferences-')); temporary.push(directory)
    const file = join(directory, 'display.json')
    const store = new NativeDisplaySettingsStore(file)
    expect(await store.read({}, () => {})).toEqual(nativeDisplayResponse())
    const first = store.patchPreferences({ showCost: false }, () => {})
    const second = store.patchPreferences({ showDuration: true }, () => {})
    await Promise.all([first, second])
    const parsed = parseNativeDisplayDocument(await readFile(file, 'utf8'))
    expect(parsed.preferences).toEqual({})
    expect(parsed.nativePreferencesV1).toEqual({ showCost: false, showDuration: true })
    expect(await store.read({}, () => {})).toMatchObject({ preferences: { showCost: false, showDuration: true } })
    await store.shutdown()
  })
  it('keeps a source changed after the read intact at the atomic publication boundary', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'pion-preferences-')); temporary.push(directory)
    const file = join(directory, 'display.json')
    const document = projectRendererDisplay({ version: 1, origin: 'imported', entries: [] }).display
    await writeFile(file, JSON.stringify(document))
    const read = vi.fn(async () => {
      const result = await readFile(file, 'utf8')
      if (read.mock.calls.length === 1) await writeFile(file, JSON.stringify({ ...document, external: true }))
      return result
    })
    const store = new NativeDisplaySettingsStore(file, { ...fs, readFile: read } as unknown as typeof fs)
    await expect(store.patchPreferences({ showCost: false }, () => {})).rejects.toThrow('retired before commit')
    expect(JSON.parse(await readFile(file, 'utf8'))).toEqual({ ...document, external: true })
    await store.patchPreferences({ showDuration: false }, () => {})
    expect(await store.read({}, () => {})).toMatchObject({ preferences: { showDuration: false } })
    await store.shutdown()
  })
  it('uses existing leases and exact backend ownership, rejecting multi-field writes', async () => {
    const f = fixture()
    expect((await f.request('session.read', {}, target)).payload).toMatchObject({ backendId: 'existing', autoRetry: false })
    await expect(f.request('session.set', { expectedBackendId: 'old', patch: { autoRetry: true } }, target)).rejects.toThrow('changed')
    await expect(f.request('session.set', { expectedBackendId: 'existing', patch: { autoRetry: true, autoCompaction: false } }, target)).rejects.toThrow('one')
    await f.request('session.set', { expectedBackendId: 'existing', patch: { autoRetry: true } }, target)
    expect(f.lease.set).toHaveBeenCalledExactlyOnceWith({ autoRetry: true })
    await f.service.shutdown()
  })
  it('reads global settings without capturing runtime and pages complete release history', async () => {
    const f = fixture()
    await f.request('read')
    expect(f.captureExisting).not.toHaveBeenCalled()
    const notes: unknown[] = []
    let offset: number | null = 0
    while (offset !== null) {
      const payload = (await f.request(offset === 0 ? 'about' : 'about.page', offset === 0 ? {} : { offset })).payload as { releaseNotes: unknown[]; nextOffset: number | null }
      notes.push(...payload.releaseNotes); offset = payload.nextOffset
    }
    expect(notes).toHaveLength(21)
    await f.service.shutdown()
  })
  it('pages all shipped notes and large complete notes within the page budget', async () => {
    for (const source of [RELEASE_NOTES, Array.from({ length: 10 }, (_, i) => ({ version: String(i), changes: ['界'.repeat(60_000)] }))]) {
      const f = fixture(false, source)
      const notes: { version: string; date: string; changes: string[] }[] = []
      let offset: number | null = 0
      while (offset !== null) {
        const response = await f.request(offset === 0 ? 'about' : 'about.page', offset === 0 ? {} : { offset })
        const payload = response.payload as { releaseNotes: typeof notes; nextOffset: number | null }
        expect(payload.releaseNotes.length).toBeGreaterThan(0)
        expect(Buffer.byteLength(JSON.stringify(response))).toBeLessThanOrEqual(1024 * 1024)
        notes.push(...payload.releaseNotes); offset = payload.nextOffset
      }
      expect(notes).toEqual(source.map(note => ({ ...note, date: 'date' in note ? note.date : '', changes: [...note.changes] })))
      expect(f.captureExisting).not.toHaveBeenCalled()
      expect(f.setTheme).not.toHaveBeenCalled()
      await f.service.shutdown()
    }
  })
  it('does not repeat a write when its readback fails, and an explicit read can recover', async () => {
    const f = fixture()
    f.display.read.mockRejectedValueOnce(new Error('read failed'))
    await expect(f.request('theme.set', { themeId: 'plain-dark' })).resolves.toMatchObject({ payload: { operationCompleted: true } })
    expect(f.setTheme).toHaveBeenCalledTimes(1)
    await f.request('read')
    expect(f.setTheme).toHaveBeenCalledTimes(1)
    await f.service.shutdown()
  })
  it('holds the actual mutation Promise through owner retirement', async () => {
    const f = fixture()
    let resolve!: () => void
    const started = new Promise<void>(ready => f.setTheme.mockImplementation(() => {
      ready()
      return new Promise<void>(done => { resolve = done })
    }))
    const request = f.request('theme.set', { themeId: 'plain-dark' })
    const completed = expect(request).resolves.toMatchObject({ payload: { operationCompleted: true } })
    await started
    let closed = false
    const shutdown = f.service.shutdown().then(() => { closed = true })
    await Promise.resolve()
    expect(closed).toBe(false)
    expect(f.service.operationPending).toBe(true)
    resolve()
    await completed; await shutdown
    expect(f.setTheme).toHaveBeenCalledTimes(1)
    expect(f.display.read).not.toHaveBeenCalled()
  })
  it('keeps actual mutation pending and read-only mutations outside services', async () => {
    const f = fixture()
    let resolve!: () => void
    f.setTheme.mockImplementation(() => new Promise<void>(done => { resolve = done }))
    const request = f.request('theme.set', { themeId: 'plain-dark' })
    await Promise.resolve(); await Promise.resolve()
    expect(() => f.request('theme.set', { themeId: 'plain-light' })).toThrow('pending')
    await expect(f.request('read')).resolves.toMatchObject({ payload: { display: { themeId: 'plain-dark' } } })
    resolve(); await request
    await f.service.shutdown()
    const readonly = fixture(true)
    await expect(readonly.request('display.set', { patch: { showCost: true } })).rejects.toThrow('Read-only')
    expect(readonly.display.patchPreferences).not.toHaveBeenCalled()
    await readonly.service.shutdown()
  })
})
