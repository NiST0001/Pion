import { describe, expect, it, vi } from 'vitest'
import { resolve } from 'node:path'
import { createNativeP4SessionsDomain, type NativeP4SessionSourcePort } from '../../../../src/host/native/business/sessions'
import { parseNativeP4SessionsArgs } from '../../../../src/shared/desktop-protocol/native-p4-sessions'
import { applySessionOrganizationChange, type SessionOrganization } from '../../../../src/shared/session-organization'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

const cwd = resolve('/project/linked-worktree')
const other = resolve('/project/other-worktree')
const path = resolve('/isolated/sessions/real-file.jsonl')
const second = resolve('/isolated/sessions/another-file.jsonl')
const context = (): NativeBusinessContext => ({ ownerId: 1, intentRevision: 1,
  target: { cwd, sessionPath: path, sessionId: 'real-header-id', selectionRevision: 1 }, assertCurrent() {} })
function fixture(initial?: SessionOrganization, source?: NativeP4SessionSourcePort) {
  let state: SessionOrganization = initial ?? { version: 1, revision: 0, folders: [], sessions: [] }
  const organization = {
    get: vi.fn(async () => structuredClone(state)),
    update: vi.fn(async (change: unknown, assertCurrent: () => void = () => {}) => {
      assertCurrent(); state = applySessionOrganizationChange(state, change); assertCurrent(); return structuredClone(state)
    })
  }
  const listSessions = vi.fn(async () => [{ cwd, path, title: 'Real title', secret: 'private' }, { cwd, path: second }])
  return { domain: createNativeP4SessionsDomain({ organization, listSessions, source }), organization, listSessions, state: () => state }
}
const patch = (expectedRevision: number, change: unknown) => ({ expectedRevision, change })

describe('native P4 metadata sessions domain', () => {
  it('requires exact confirmed delete/migrate intent and rejects arbitrary extra destination metadata', () => {
    const base = { selectionEpoch: 3, selectionIntent: 1, confirmed: true }
    expect(parseNativeP4SessionsArgs('delete', base)).toEqual(base)
    expect(parseNativeP4SessionsArgs('migrate', { ...base, destinationCwd: '/registered/project' })).toMatchObject({ destinationCwd: '/registered/project' })
    expect(() => parseNativeP4SessionsArgs('migrate', { ...base, destinationCwd: 'relative' })).toThrow()
    expect(() => parseNativeP4SessionsArgs('delete', { ...base, destinationCwd: '/elsewhere' })).toThrow()
    expect(() => parseNativeP4SessionsArgs('migrate', { ...base, destinationCwd: '/registered', sessionId: 'invented' })).toThrow()
  })

  it('publishes real paths and original revision, with explicit unsupported lifecycle actions', async () => {
    const f = fixture({ version: 1, revision: 7, folders: [{ id: 'foreign', cwd: other, name: 'Private' }], sessions: [] })
    expect(await f.domain.execute('snapshot', {}, context())).toEqual({ cwd,
      organization: { version: 1, revision: 7, folders: [], sessions: [] },
      sessions: [{ cwd, path, title: 'Real title' }, { cwd, path: second }], unsupported: ['copy', 'fork', 'revert', 'rename', 'delete', 'migrate'] })
    expect(f.organization.update).not.toHaveBeenCalled()
    expect(f.listSessions).toHaveBeenCalledWith(cwd)
  })
  it('passes local patches to original Store and preserves unrelated cwd and fields', async () => {
    const f = fixture({ version: 1, revision: 2,
      folders: [{ id: 'foreign', cwd: other, name: 'Other' }], sessions: [{ cwd, path, archived: true, title: 'Saved' }] })
    await f.domain.execute('patch', patch(2, { type: 'createFolder', cwd, id: 'one', name: 'Folder' }), context())
    await f.domain.execute('patch', patch(3, { type: 'setSession', cwd, path, folderId: 'one' }), context())
    expect(f.state().revision).toBe(4)
    expect(f.state().folders[0]).toEqual({ id: 'foreign', cwd: other, name: 'Other' })
    expect(f.state().sessions[0]).toEqual({ cwd, path, folderId: 'one', archived: true, title: 'Saved' })
  })
  it('rejects cross-worktree, invented session paths, bad graphs and stale revisions before save', async () => {
    const f = fixture({ version: 1, revision: 2, folders: [
      { id: 'root', cwd, name: 'Root' }, { id: 'child', cwd, name: 'Child', parentId: 'root' },
      { id: 'foreign', cwd: other, name: 'Other' }], sessions: [] })
    for (const value of [
      patch(1, { type: 'renameFolder', id: 'root', name: 'Stale' }),
      patch(2, { type: 'renameFolder', id: 'foreign', name: 'Other' }),
      patch(2, { type: 'setSession', cwd, path: resolve('/invented.jsonl'), archived: true }),
      patch(2, { type: 'setSession', cwd: other, path, archived: true }),
      patch(2, { type: 'moveFolder', id: 'root', parentId: 'child' }),
      patch(2, { type: 'setSession', cwd, path, folderId: 'foreign' })
    ]) await expect(f.domain.execute('patch', value, context())).rejects.toThrow()
    expect(f.organization.update).not.toHaveBeenCalled()
  })
  it('requires complete real sibling refs; reorder keeps original expectedRevision', async () => {
    const f = fixture({ version: 1, revision: 4, folders: [{ cwd, id: 'folder', name: 'Folder' }], sessions: [] })
    const incomplete = { type: 'reorderItems', cwd, expectedRevision: 4, items: [{ kind: 'folder', id: 'folder' }, { kind: 'session', path }] }
    await expect(f.domain.execute('patch', patch(4, incomplete), context())).rejects.toThrow('Complete')
    const change = { ...incomplete, items: [...incomplete.items, { kind: 'session', path: second }] }
    await f.domain.execute('patch', patch(4, change), context())
    expect(f.organization.update.mock.calls[0][0]).toEqual(change)
    expect(f.state().revision).toBe(5)
  })
  it('preserves read failure without initializing or writing fallback metadata', async () => {
    const f = fixture()
    f.organization.get.mockRejectedValueOnce(new Error('corrupt JSON'))
    await expect(f.domain.execute('snapshot', {}, context())).rejects.toThrow('corrupt')
    expect(f.listSessions).not.toHaveBeenCalled()
    expect(f.organization.update).not.toHaveBeenCalled()
  })
  it('rejects missing selected discovery row and mismatched header cwd', async () => {
    const f = fixture()
    f.listSessions.mockResolvedValueOnce([{ cwd, path: second }])
    await expect(f.domain.execute('snapshot', {}, context())).rejects.toThrow('absent')
    f.listSessions.mockResolvedValueOnce([{ cwd: other, path }])
    await expect(f.domain.execute('snapshot', {}, context())).rejects.toThrow('exact-cwd')
  })
  it('retains actual pending across retirement and waits for real completion on shutdown', async () => {
    let finish!: (value: SessionOrganization) => void
    const f = fixture()
    f.organization.get.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const request = f.domain.execute('snapshot', {}, context())
    const rejection = expect(request).rejects.toThrow('retired')
    await expect(f.domain.execute('snapshot', {}, context())).rejects.toThrow('pending')
    f.domain.retire!()
    let closed = false
    const shutdown = f.domain.shutdown!().then(() => { closed = true })
    await Promise.resolve()
    expect(closed).toBe(false)
    finish({ version: 1, revision: 0, folders: [], sessions: [] })
    await rejection
    await shutdown
    expect(f.listSessions).not.toHaveBeenCalled()
  })
  it('rechecks owner after discovery, keeping all write operations uninvoked', async () => {
    const f = fixture()
    let active = true
    f.listSessions.mockImplementationOnce(async () => { active = false; return [{ cwd, path }] })
    const ctx = { ...context(), assertCurrent() { if (!active) throw new Error('old owner') } }
    await expect(f.domain.execute('patch', patch(0, { type: 'setSession', cwd, path, archived: true }), ctx)).rejects.toThrow('old owner')
    expect(f.organization.update).not.toHaveBeenCalled()
  })
})

describe('native P4 source session leases', () => {
  const intent = { selectionEpoch: 4, selectionIntent: 1, confirmed: true as const }
  function sourceFixture() {
    const invoke = vi.fn(async () => ({ phase: 'accepted' as const,
      effect: { effectId: 'private-effect', adoptedTarget: { cwd, sessionPath: second, sessionId: 'fresh-sdk-id', selectionRevision: 2 } } }))
    const capture = vi.fn((_op: unknown, _args: unknown, _context: unknown, guard: () => void) => { guard(); return { invoke } })
    const record = vi.fn()
    const source: NativeP4SessionSourcePort = { mutations: ['copy', 'fork', 'revert', 'rename'], capture, record,
      forkPoints: vi.fn(async () => ({ points: [{ entryId: 'real-entry', preview: 'same text' }, { entryId: 'other-real-entry', preview: 'same text' }], leafId: 'real-leaf' })) }
    return { ...fixture(undefined, source), source, invoke, capture, record }
  }
  it('injects exact captured target and returns only SDK fresh adoption effect; metadata remains untouched', async () => {
    const f = sourceFixture(); const ctx = context()
    const result = await f.domain.execute('copy', intent, ctx)
    expect(f.capture.mock.calls[0].slice(0, 3)).toEqual(['copy', intent, ctx])
    expect(result).toMatchObject({ phase: 'accepted', displayCurrent: true, effect: { effectId: 'private-effect', adoptedTarget: { sessionPath: second, sessionId: 'fresh-sdk-id' } } })
    expect(f.record).toHaveBeenCalledWith(result)
    expect(f.organization.update).not.toHaveBeenCalled()
  })
  it('preserves actual distinct entry IDs despite equal previews and passes expected leaf unchanged', async () => {
    const f = sourceFixture()
    expect(await f.domain.execute('forkPoints', {}, context())).toEqual({ points: [{ entryId: 'real-entry', preview: 'same text' }, { entryId: 'other-real-entry', preview: 'same text' }], leafId: 'real-leaf' })
    await f.domain.execute('revert', { ...intent, entryId: 'other-real-entry', expectedLeafId: 'real-leaf' }, context())
    expect(f.capture.mock.calls[0][1]).toEqual({ ...intent, entryId: 'other-real-entry', expectedLeafId: 'real-leaf' })
    expect(() => parseNativeP4SessionsArgs('fork', { ...intent, position: 1 })).toThrow()
  })
  it('blocks stale generation before source capture and rejects retired owner after metadata awaits', async () => {
    const f = sourceFixture()
    await expect(f.domain.execute('copy', { ...intent, selectionIntent: 2 }, context())).rejects.toThrow('generation')
    let current = true
    f.listSessions.mockImplementationOnce(async () => { current = false; return [{ cwd, path }] })
    await expect(f.domain.execute('copy', intent, { ...context(), assertCurrent() { if (!current) throw new Error('ABA owner'); } })).rejects.toThrow('ABA')
    expect(f.capture).not.toHaveBeenCalled(); expect(f.invoke).not.toHaveBeenCalled()
  })
  it('retains an accepted fact after retirement and holds shutdown until the actual invoke resolves', async () => {
    const f = sourceFixture()
    let finish!: (value: Awaited<ReturnType<typeof f.invoke>>) => void
    f.invoke.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const request = f.domain.execute('copy', intent, context())
    // Advance only injected in-memory promises; no SDK/file/backend execution.
    for (let i = 0; i < 8 && !f.invoke.mock.calls.length; i++) await Promise.resolve()
    expect(f.invoke).toHaveBeenCalledTimes(1)
    f.domain.retire!(); let closed = false
    const shutdown = f.domain.shutdown!().then(() => { closed = true })
    await Promise.resolve(); expect(closed).toBe(false)
    finish({ phase: 'accepted', effect: { effectId: 'private-effect', adoptedTarget: { cwd, sessionPath: second, sessionId: 'fresh-sdk-id', selectionRevision: 2 } } })
    expect(await request).toMatchObject({ phase: 'accepted', displayCurrent: false })
    await shutdown; expect(f.record).toHaveBeenCalledTimes(1)
  })
  it('keeps rejected actual invocation unknown and refuses replay even after a refresh', async () => {
    const f = sourceFixture(); f.invoke.mockRejectedValueOnce(new Error('RPC result unknown'))
    expect(await f.domain.execute('copy', intent, context())).toMatchObject({ phase: 'unknown' })
    await f.domain.execute('snapshot', {}, context())
    await expect(f.domain.execute('copy', intent, context())).rejects.toThrow('unknown')
    expect(f.invoke).toHaveBeenCalledTimes(1)
  })
})

describe('native P4 sessions strict args', () => {
  it('accepts actual optional source leaf for copy/fork while retaining exact schema', () => {
    const intent = { selectionEpoch: 1, selectionIntent: 2, confirmed: true as const }
    expect(parseNativeP4SessionsArgs('copy', { ...intent, expectedLeafId: 'actual-leaf' })).toEqual({ ...intent, expectedLeafId: 'actual-leaf' })
    expect(parseNativeP4SessionsArgs('fork', { ...intent, entryId: 'actual-entry', expectedLeafId: null })).toEqual({ ...intent, entryId: 'actual-entry', expectedLeafId: null })
    expect(() => parseNativeP4SessionsArgs('fork', { ...intent, entryId: 'actual-entry', expectedLeafId: 3 })).toThrow()
    expect(() => parseNativeP4SessionsArgs('copy', { ...intent, expectedLeafId: 'leaf', sourceBasename: 'guessed' })).toThrow()
  })
  it('rejects unknown ops, fields, accessors, legacy reorder and conflicting revisions', () => {
    for (const [operation, args] of [
      ['copy', {}], ['snapshot', { cwd }], ['snapshot', []],
      ['patch', patch(-1, { type: 'deleteFolder', id: 'a' })],
      ['patch', patch(0, { type: 'reorderFolders', cwd, ids: [] })],
      ['patch', patch(1, { type: 'reorderItems', cwd, expectedRevision: 0, items: [] })],
      ['patch', Object.defineProperty({ change: { type: 'deleteFolder', id: 'a' } }, 'expectedRevision', { enumerable: true, get() { throw new Error('must not evaluate') } })]
    ] as const) expect(() => parseNativeP4SessionsArgs(operation, args)).toThrow()
  })
})
