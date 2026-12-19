import { describe, expect, it, vi } from 'vitest'
import { resolve } from 'node:path'
import { validateNativeDraftKey } from '../../../../src/shared/desktop-protocol/native-drafts'
import { createNativeP4SessionsDomain, type NativeP4SessionsPorts, type NativeP4SessionSourcePort } from '../../../../src/host/native/business/sessions'
import { createNativeBusinessService } from '../../../../src/host/native/business/registry'
import { createNativeSessionRewind } from '../../../../src/host/native/business/session-rewind'
import { createNativeConversationService } from '../../../../src/host/native/conversation/conversation'
import { isNativeP4RevertTicket, parseNativeP4SessionsArgs, type NativeP4RevertReceipt } from '../../../../src/shared/desktop-protocol/native-p4-sessions'
import { applySessionOrganizationChange, type SessionOrganization } from '../../../../src/shared/session-organization'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'

it.each([String.raw`C:\项目`, String.raw`\\host\share\项目`, '/workspace'])('keeps native paths across draft and migration: %s', cwd => {
  const key = { cwd, sessionPath: cwd + (cwd.startsWith('/') ? '/' : '\\') + 'session.jsonl', sessionId: 'real-header-id', localDraftId: null }
  expect(validateNativeDraftKey(key)).toEqual(key)
  const args = { selectionEpoch: 1, selectionIntent: 1, confirmed: true, destinationCwd: cwd }
  expect(parseNativeP4SessionsArgs('migrate', args)).toEqual(args)
  expect(() => validateNativeDraftKey({ ...key, cwd: 'relative' })).toThrow()
})

const cwd = resolve('/project/linked-worktree')
const other = resolve('/project/other-worktree')
const path = resolve('/isolated/sessions/real-file.jsonl')
const second = resolve('/isolated/sessions/another-file.jsonl')
const context = (): NativeBusinessContext => ({ ownerId: 1, intentRevision: 1,
  target: { cwd, sessionPath: path, sessionId: 'real-header-id', selectionRevision: 1 }, assertCurrent() {} })
function fixture(initial?: SessionOrganization, source?: NativeP4SessionSourcePort, rewind?: NativeP4SessionsPorts['rewind']) {
  let state: SessionOrganization = initial ?? { version: 1, revision: 0, folders: [], sessions: [] }
  const organization = {
    get: vi.fn(async () => structuredClone(state)),
    update: vi.fn(async (change: unknown, assertCurrent: () => void = () => {}) => {
      assertCurrent(); state = applySessionOrganizationChange(state, change); assertCurrent(); return structuredClone(state)
    })
  }
  const listSessions = vi.fn(async () => [{ cwd, path, title: 'Real title', secret: 'private' }, { cwd, path: second }])
  return { domain: createNativeP4SessionsDomain({ organization, listSessions, source, rewind }), organization, listSessions, state: () => state }
}
const patch = (expectedRevision: number, change: unknown) => ({ expectedRevision, change })

describe('native P4 metadata sessions domain', () => {
  it('persists sidebar folds and mixed sibling order without selecting the worktree', async () => {
    const f = fixture({ version: 1, revision: 1, folders: [{ id: 'f', name: 'Folder', cwd }], sessions: [] })
    const domain = createNativeP4SessionsDomain({ ...f, captureWorktree: async (worktree, guard) => {
      expect(worktree).toBe(cwd)
      return guard
    } })
    const ctx = { ...context(), target: null }
    const save = (expectedRevision: number, change: unknown) =>
      domain.execute('sidebar.patch', { cwd, expectedRevision, change }, ctx)
    await save(1, { type: 'setFolderCollapsed', id: 'f', collapsed: true })
    expect(f.listSessions).not.toHaveBeenCalled()
    const items = [{ kind: 'session', path: second }, { kind: 'folder', id: 'f' }, { kind: 'session', path }]
    await save(2, { type: 'reorderItems', expectedRevision: 2, cwd, items })
    expect(f.state().folders[0]).toMatchObject({ order: 1, collapsed: true })
    expect(f.state().sessions.find(item => item.path === second)?.order).toBe(0)
    await expect(save(3, { type: 'reorderItems', expectedRevision: 3, cwd, items: items.slice(1) })).rejects.toThrow()
    expect(f.state().revision).toBe(3)
  })

  it('edits nested sidebar folders without selecting a session or reading chat history', async () => {
    const f = fixture()
    const domain = createNativeP4SessionsDomain({ ...f, captureWorktree: async (_, guard) => guard })
    const save = (change: unknown) => domain.execute('sidebar.patch', {
      cwd, expectedRevision: f.state().revision, change
    }, { ...context(), target: null })
    await save({ type: 'createFolder', cwd, id: 'a', name: 'A' })
    await save({ type: 'createFolder', cwd, parentId: 'a', id: 'b', name: 'B' })
    await save({ type: 'renameFolder', id: 'b', name: 'Edited' })
    await expect(save({ type: 'moveFolder', id: 'a', parentId: 'b' })).rejects.toThrow()
    await save({ type: 'moveFolder', id: 'b' })
    expect(f.state().folders.find(row => row.id === 'b')?.parentId).toBeUndefined()
    await save({ type: 'moveFolder', id: 'b', parentId: 'a' })
    await save({ type: 'deleteFolder', id: 'a' })
    expect(f.state().folders).toEqual([{ cwd, id: 'b', name: 'Edited' }])
    expect(f.listSessions).not.toHaveBeenCalled()
  })

  it('archives the clicked sidebar row without selecting it and restores its original placement', async () => {
    const title = '完整标题'.repeat(100)
    const placement = { cwd, path, folderId: 'f', order: 7 }
    const f = fixture({ version: 1, revision: 2, folders: [{ id: 'f', name: 'Folder', cwd }], sessions: [placement] })
    const domain = createNativeP4SessionsDomain({ ...f, captureWorktree: async (worktree, guard) => {
      expect(worktree).toBe(cwd)
      return guard
    }, listSessions: async () => [{ cwd, path, sessionId: 'clicked', title }, { cwd, path: second, sessionId: 'other' }] })
    const archive = (sessionId: string) => domain.execute('sidebar.patch', {
      cwd, expectedRevision: 2, change: { type: 'archiveSession', path, sessionId }
    }, { ...context(), target: null })
    await expect(archive('other')).rejects.toThrow()
    expect(f.organization.update).not.toHaveBeenCalled()
    await expect(archive('clicked')).resolves.toMatchObject({
      organization: { revision: 3, sessions: [{ ...placement, archived: true, title }] }
    })
    await domain.execute('patch', patch(3, { type: 'setSession', cwd, path, archived: false }),
      { ...context(), target: { ...context().target!, sessionId: 'clicked' } })
    expect(f.state().sessions).toEqual([{ ...placement, archived: false, title }])
  })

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
  it('preserves a completed organization write when its display owner retires after publication', async () => {
    const f = fixture()
    const ctx = context()
    let live = true
    ctx.assertCurrent = () => { if (!live) throw new Error('display retired') }
    f.organization.update.mockImplementationOnce(async change => {
      const next = applySessionOrganizationChange(f.state(), change)
      live = false
      return next
    })
    await expect(f.domain.execute('patch', patch(0, { type: 'createFolder', cwd, id: 'new', name: 'Folder' }), ctx))
      .resolves.toMatchObject({ organization: { revision: 1 } })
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
  it('moves archived metadata even for a missing source, while retaining the sidebar position', async () => {
    const original = { cwd, path: second, folderId: 'f', archived: true, order: 7 }
    const f = fixture({ version: 1, revision: 2, folders: [{ id: 'f', cwd, name: 'Side' }], sessions: [original] })
    f.listSessions.mockResolvedValue([{ cwd, path }])
    const save = (revision: number, change: unknown) => f.domain.execute('patch',
      parseNativeP4SessionsArgs('patch', patch(revision, change)), context())
    await save(2, { type: 'createFolder', id: 'a', name: 'A', cwd, archiveOnly: true })
    await save(3, { type: 'setSession', cwd, path: second, archiveFolderId: 'a' })
    expect(f.state().sessions[0]).toEqual({ ...original, archiveFolderId: 'a' })
    await expect(save(4, { type: 'setSession', cwd, path, archiveFolderId: 'a' })).rejects.toThrow()
    await save(4, { type: 'setSession', cwd, path: second, archived: false })
    expect(f.state().sessions[0]).toEqual({ ...original, archived: false })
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
  it('restores an archive independently of a vanished chat row but keeps the worktree scope', async () => {
    const f = fixture({ version: 1, revision: 1, folders: [], sessions: [{ cwd, path: second, archived: true }] })
    f.listSessions.mockResolvedValue([{ cwd, path: second }])
    await expect(f.domain.execute('snapshot', {}, context())).resolves.toMatchObject({ sessions: [{ path: second }] })
    await f.domain.execute('patch', patch(1, { type: 'setSession', cwd, path: second, archived: false }), context())
    expect(f.state().sessions[0].archived).toBe(false)
    f.listSessions.mockResolvedValueOnce([{ cwd: other, path }])
    await expect(f.domain.execute('snapshot', {}, context())).rejects.toThrow('exact-cwd')
  })
  it('retains actual pending across retirement and waits for real completion on shutdown', async () => {
    let finish!: (value: SessionOrganization) => void
    const f = fixture({ version: 1, revision: 0, folders: [{ id: 'folder', cwd, name: 'F' }], sessions: [] })
    f.organization.get.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const request = f.domain.execute('snapshot', {}, context())
    const rejection = expect(request).rejects.toThrow('retired')
    await f.domain.execute('sidebar.patch', { cwd, expectedRevision: 0,
      change: { type: 'setFolderCollapsed', id: 'folder', collapsed: true } }, { ...context(), target: null })
    expect(f.state().folders[0].collapsed).toBe(true)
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
  function sourceFixture(rewind?: NativeP4SessionsPorts['rewind']) {
    const invoke = vi.fn(async () => ({ phase: 'accepted' as const,
      effect: { effectId: 'private-effect', adoptedTarget: { cwd, sessionPath: second, sessionId: 'fresh-sdk-id', selectionRevision: 2 } } }))
    const capture = vi.fn((_op: unknown, _args: unknown, _context: unknown, guard: () => void) => { guard(); return { invoke } })
    const record = vi.fn()
    const source: NativeP4SessionSourcePort = { mutations: ['copy', 'fork', 'revert', 'rename', 'delete'], capture, record,
      forkPoints: vi.fn(async () => ({ points: [{ entryId: 'real-entry', preview: 'same text' }, { entryId: 'other-real-entry', preview: 'same text' }], leafId: 'real-leaf' })) }
    return { ...fixture(undefined, source, rewind), source, invoke, capture, record }
  }
  it('injects exact captured target and returns only SDK fresh adoption effect; metadata remains untouched', async () => {
    const f = sourceFixture(); const ctx = context()
    const result = await f.domain.execute('copy', intent, ctx)
    expect(f.capture.mock.calls[0].slice(0, 3)).toEqual(['copy', intent, ctx])
    expect(result).toMatchObject({ phase: 'accepted', displayCurrent: true, effect: { effectId: 'private-effect', adoptedTarget: { sessionPath: second, sessionId: 'fresh-sdk-id' } } })
    expect(f.record).toHaveBeenCalledWith(result)
    expect(f.organization.update).not.toHaveBeenCalled()
  })
  it('rewinds the selected entry with its exact leaf through authorized prepare and one confirmed commit', async () => {
    type RewindPorts = Parameters<typeof createNativeSessionRewind>[0]
    type RewindLease = ReturnType<RewindPorts['bridge']['captureNativeRewindIntent']>
    const ctx = context()
    const target = ctx.target!
    const key = { cwd, sessionPath: path, sessionId: target.sessionId, localDraftId: null }
    const conversation = createNativeConversationService({ assertCurrent: ctx.assertCurrent,
      invoke: vi.fn(async () => { throw new Error('unexpected runtime RPC') }),
      prepare: vi.fn(async () => { throw new Error('unexpected startup') }), validateTarget: vi.fn(async () => {}) })
    await conversation.request('conversation.select', JSON.stringify({ target, viewEpoch: intent.selectionEpoch }))
    const selection = Object.freeze({ connection: {}, selection: {}, target, ownerId: ctx.ownerId,
      selectionEpoch: intent.selectionEpoch, assertCurrent: conversation.assertSelected(target) })
    const content = { text: 'same text', images: [], digest: 'source-digest', parentId: 'parent-entry' }
    const prepareRevert = vi.fn<RewindLease['prepareRevert']>(async (_entry, _leaf, guard) => { guard(); return content })
    const commitRevert = vi.fn<RewindLease['commitRevert']>(async (entryId, previousLeafId, proof, guard) => {
      guard(); proof.beforeAppend()
      return { sessionPath: path, sessionId: 'real-header-id', entryId, previousLeafId, leafId: 'rewound-leaf', text: content.text, images: [] }
    })
    const captureNativeRewindIntent = vi.fn<RewindPorts['bridge']['captureNativeRewindIntent']>((_target, _owner, guard) => {
      guard(); return { prepareRevert, commitRevert, assertIdle: vi.fn() }
    })
    const captureDraft = vi.fn<RewindPorts['captureDraft']>(() => conversation.assertSelected(target))
    const checkRewindEmpty = vi.fn<RewindPorts['store']['checkRewindEmpty']>(async (_key, _revision, guard) => { guard() })
    const beforeAppend = vi.fn()
    const commitRewind = vi.fn<RewindPorts['store']['commitRewind']>(async (key, ticket, revision, _snapshot, guard, assertOwner, append) => {
      guard(); assertOwner()
      const leafId = await append(beforeAppend)
      if (!leafId) throw new Error('missing append receipt')
      return { phase: 'accepted', ticket, leafId, draft: { key, revision: revision + 1, present: true } }
    })
    const rewind = createNativeSessionRewind({ bridge: { captureNativeRewindIntent }, conversation,
      store: { checkRewindEmpty, commitRewind, rewindStatus: async () => ({ phase: 'none' }),
        recoverRewind: async () => { throw new Error('unexpected recovery') } },
      assertOwner: ctx.assertCurrent, selection: () => selection, captureDraft,
      assertMedia: ctx.assertCurrent })
    const f = sourceFixture(rewind)
    const business = createNativeBusinessService({ domains: [f.domain], ownerId: ctx.ownerId,
      assertCurrent: ctx.assertCurrent, assertTarget: conversation.assertSelected })
    let intentRevision = 0
    const request = async (operation: string, args: unknown, selected = target) =>
      (await business.request(JSON.stringify({ domain: 'sessions', operation, args, target: selected, intentRevision: ++intentRevision }))).payload

    expect(await request('forkPoints', {})).toEqual({ points: [{ entryId: 'real-entry', preview: 'same text' }, { entryId: 'other-real-entry', preview: 'same text' }], leafId: 'real-leaf' })
    const args = { entryId: 'other-real-entry', expectedLeafId: 'real-leaf', selectionEpoch: intent.selectionEpoch,
      selectionIntent: intent.selectionIntent, expectedDraftRevision: 7 }
    await expect(request('revert', { ...args, confirmed: true })).rejects.toThrow('Unsupported native business operation')
    await expect(request('revert.prepare', { ...args, selectionEpoch: args.selectionEpoch + 1 })).rejects.toThrow('rewind source')
    expect(captureNativeRewindIntent).not.toHaveBeenCalled()
    expect(captureDraft).not.toHaveBeenCalled()

    const prepared = await request('revert.prepare', args) as NativeP4RevertReceipt
    if (prepared.phase !== 'prepared') throw new Error('missing prepared receipt')
    const { ticket } = prepared
    expect(isNativeP4RevertTicket(ticket)).toBe(true)
    expect(captureNativeRewindIntent).toHaveBeenCalledExactlyOnceWith(target, ctx.ownerId, expect.any(Function))
    expect(captureDraft).toHaveBeenCalledExactlyOnceWith(target, key, args.expectedDraftRevision)
    expect(prepareRevert).toHaveBeenCalledExactlyOnceWith(args.entryId, args.expectedLeafId, expect.any(Function))
    expect(checkRewindEmpty).toHaveBeenCalledExactlyOnceWith(key, args.expectedDraftRevision, expect.any(Function))

    await expect(request('revert.commit', { ticket })).rejects.toThrow('Invalid sessions arguments')
    await expect(request('revert.commit', { ticket, confirmed: false })).rejects.toThrow('Invalid rewind ticket intent')
    await expect(request('revert.commit', { ticket, confirmed: true }, { ...target, sessionPath: second })).rejects.toThrow('stale-selection')
    expect(commitRewind).not.toHaveBeenCalled()
    expect(commitRevert).not.toHaveBeenCalled()

    expect(await request('revert.commit', { ticket, confirmed: true })).toEqual({ phase: 'accepted', ticket,
      leafId: 'rewound-leaf', draft: { key, revision: 8, present: true } })
    await expect(request('revert.commit', { ticket, confirmed: true })).rejects.toThrow('rewind source')
    expect(commitRewind).toHaveBeenCalledExactlyOnceWith(key, ticket, args.expectedDraftRevision,
      { text: content.text, attachments: [], references: [] }, expect.any(Function), ctx.assertCurrent, expect.any(Function))
    expect(commitRevert).toHaveBeenCalledExactlyOnceWith(args.entryId, args.expectedLeafId,
      { cwd, prepared: content, beforeAppend: expect.any(Function) }, expect.any(Function))
    expect(beforeAppend).toHaveBeenCalledOnce()
    expect(conversation.selectedTarget()).toEqual(target)
    expect(f.capture).not.toHaveBeenCalled()
    expect(f.invoke).not.toHaveBeenCalled()
    expect(f.organization.update).not.toHaveBeenCalled()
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
  it('returns the missing-session refusal before capture and admits a fresh explicit retry', async () => {
    const f = sourceFixture(); const ctx = context()
    const business = createNativeBusinessService({ domains: [f.domain], ownerId: ctx.ownerId,
      assertCurrent: ctx.assertCurrent, assertTarget: ctx.assertCurrent })
    const copy = (intentRevision: number) => business.request(JSON.stringify({ domain: 'sessions', operation: 'copy',
      target: ctx.target, args: intent, intentRevision }))
    f.listSessions.mockResolvedValueOnce([{ cwd, path: second }])
    expect((await copy(1)).payload).toEqual({ operation: 'copy', phase: 'pre-mutation-rejected',
      selectionEpoch: intent.selectionEpoch, selectionIntent: intent.selectionIntent, displayCurrent: true,
      warning: 'Selected session is absent from exact-cwd discovery' })
    expect(f.capture).not.toHaveBeenCalled()
    expect(f.record).not.toHaveBeenCalled()
    expect(business.operationPending).toBe(false)
    expect((await copy(2)).payload).toMatchObject({ phase: 'accepted' })
    expect(f.invoke).toHaveBeenCalledTimes(1)
  })
  it('projects the rewind refusal without altering resource failures or invoking delete', async () => {
    const warning = 'Resolve the retained rewind recovery before moving or deleting its session'
    const closeError = new Error('Draft FD close unknown')
    const assertNoRecovery = vi.fn<NonNullable<NativeP4SessionsPorts['rewind']>['assertNoRecovery']>()
      .mockRejectedValueOnce(new Error(warning)).mockRejectedValueOnce(closeError)
    const f = sourceFixture({ assertNoRecovery, retire: vi.fn(), execute: vi.fn() })
    expect(await f.domain.execute('delete', intent, context())).toEqual({ operation: 'delete', phase: 'pre-mutation-rejected',
      selectionEpoch: intent.selectionEpoch, selectionIntent: intent.selectionIntent, displayCurrent: true, warning })
    await expect(f.domain.execute('delete', intent, context())).rejects.toBe(closeError)
    expect(f.capture).not.toHaveBeenCalled()
    expect(f.invoke).not.toHaveBeenCalled()
    expect(f.record).not.toHaveBeenCalled()
    expect(await f.domain.execute('copy', intent, context())).toMatchObject({ phase: 'accepted' })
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
  it('reports a rejected invocation locally and permits the next explicit action', async () => {
    const f = sourceFixture(); f.invoke.mockRejectedValueOnce(new Error('RPC result unknown'))
    expect(await f.domain.execute('copy', intent, context())).toMatchObject({ phase: 'unknown' })
    await f.domain.execute('snapshot', {}, context())
    await expect(f.domain.execute('copy', intent, context())).resolves.toMatchObject({ phase: 'accepted' })
    expect(f.invoke).toHaveBeenCalledTimes(2)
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
