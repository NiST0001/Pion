import { describe, expect, it, vi } from 'vitest'
import { createNativeP4GitDomain, type NativeP4GitPorts } from '../../../../src/host/native/business/git'
import { parseNativeP4GitArgs } from '../../../../src/shared/desktop-protocol/native-p4-git'
import { nativeDisplayPayload } from '../../../../src/host/native/conversation/display-payload'
import type { NativeBusinessContext } from '../../../../src/host/native/business/types'
import type { GitFileDiff, GitWorkspaceSnapshot } from '../../../../src/shared/types'
import type { GitCommitTreePage } from '../../../../src/shared/git-commit-tree'

const cwd = '/isolated/project'
function fixture() {
  const status: GitWorkspaceSnapshot = {
    root: cwd, snapshotId: 'snapshot-real', head: 'abc', branch: 'main', ahead: 0, behind: 0,
    operation: 'none', files: [{ path: 'a.ts', kind: 'modified', indexCode: '.', worktreeCode: 'M',
      staged: false, unstaged: true, conflicted: false, binary: false }],
    stagedCount: 0, unstagedCount: 1, conflictCount: 0, capturedAt: 1
  }
  const diff: GitFileDiff = { snapshotId: status.snapshotId, path: 'a.ts', scope: 'unstaged',
    binary: false, additions: 1, deletions: 0, selectable: true, rawPatch: 'PRIVATE FULL PATCH',
    hunks: [{ id: 'h1', header: '@@ -0,0 +1 @@', oldStart: 0, oldLines: 0, newStart: 1, newLines: 1,
      lines: [{ id: 'l1', kind: 'add', newLine: 1, text: 'hello' }] }] }
  const page: GitCommitTreePage = { root: cwd, revision: 'a'.repeat(64), head: 'abc', currentBranch: 'main',
    commits: [{ hash: 'abc', parents: [], subject: 'first', author: 'person', authoredAt: '2026-01-01' }], refs: [],
    nextCursor: { revision: 'a'.repeat(64), offset: 1 } }
  const ports = {
    assertOfflineReads: vi.fn(() => {}),
    git: { getStatus: vi.fn(async () => status), getDiff: vi.fn(async () => diff), getCommitTree: vi.fn(async () => page) },
    captureSource: vi.fn(async () => ({ root: cwd, stamp: 'dev:ino', revision: 'source-real' })),
    listWorktrees: vi.fn(async () => [{ cwd, name: 'main', gitBranch: 'main', isMain: true }])
  } satisfies NativeP4GitPorts
  const ctx: NativeBusinessContext = { target: { cwd, sessionPath: null, sessionId: null, selectionRevision: 1 },
    ownerId: 1, intentRevision: 1, assertCurrent: vi.fn() }
  return { ports, ctx, status, diff, page, domain: createNativeP4GitDomain(ports) }
}

describe('native P4 Git owner-bound review domain', () => {
  it('stages the actual selected file despite unrelated source and snapshot changes', async () => {
    const f = fixture()
    const mutate = vi.fn<NonNullable<NativeP4GitPorts['mutate']>>().mockResolvedValue({ outcome: 'completed' })
    const domain = createNativeP4GitDomain({ ...f.ports, mutationsAvailable: () => true, mutate })
    await domain.execute('status', {}, f.ctx)
    f.ports.captureSource.mockRejectedValue(new Error('unrelated source read should be skipped'))
    f.ports.git.getStatus.mockResolvedValue({ ...f.status, snapshotId: 'unrelated-changed',
      conflictCount: 1, operation: 'merge' })
    await expect(domain.execute('stage', { root: cwd, snapshotId: 'snapshot-real', stamp: 'dev:ino', revision: 'source-real',
      confirmed: true, sideEffectsConfirmed: true, paths: ['a.ts'], message: null }, f.ctx)).resolves.toMatchObject({ outcome: 'completed' })
    expect(mutate.mock.calls[0][1]).toMatchObject({ snapshotId: 'snapshot-real', paths: ['a.ts'] })
    expect(f.ports.git.getStatus).toHaveBeenCalledTimes(2)
  })
  it('renames the selected branch with dirty files and without another worktree preview', async () => {
    const f = fixture()
    const mutateWorktree = vi.fn(async () => ({ outcome: 'completed', branchState: 'renamed' }))
    const domain = createNativeP4GitDomain({ ...f.ports, worktreesAvailable: () => true, mutateWorktree })
    await domain.execute('status', {}, f.ctx)
    await expect(domain.execute('renameBranch', { root: cwd, cwd, branch: 'main', newBranch: 'renamed',
      snapshotId: 'snapshot-real', stamp: 'dev:ino', revision: 'source-real', confirmed: true, sideEffectsConfirmed: true }, f.ctx))
      .resolves.toMatchObject({ branchState: 'renamed' })
    expect(mutateWorktree).toHaveBeenCalledTimes(1)
  })
  it('constructs without reads and advertises strict confirmed mutation operations', () => {
    const { ports, domain } = fixture()
    expect(domain.domain).toBe('git')
    expect(domain.operations).toEqual(['status', 'diff', 'history', 'worktrees', 'changes', 'stage', 'unstage', 'commit', 'discard',
      'createWorktree', 'deleteWorktree', 'renameBranch', 'applySelection', 'readConflict', 'resolveConflict', 'continueOperation', 'abortOperation'])
    expect(ports.captureSource).not.toHaveBeenCalled()
    for (const op of ['commit', 'stage', 'discard', 'worktree.delete', 'fetch']) {
      expect(() => parseNativeP4GitArgs(op, {})).toThrow()
    }
  })
  it('checks each visible Git view without replaying a page or replacing the review', async () => {
    const { ports, ctx, status, page } = fixture()
    const historySnapshot = vi.fn(async () => page)
    const domain = createNativeP4GitDomain({ ...ports, historySnapshot })
    await expect(domain.execute('changes', { view: 'history' }, ctx)).resolves.toEqual({ root: cwd, revision: page.revision })
    expect(ports.git.getCommitTree).not.toHaveBeenCalled()
    expect(ports.git.getStatus).not.toHaveBeenCalled()
    await expect(domain.execute('changes', { view: 'review' }, ctx)).resolves.toMatchObject({ root: cwd, snapshotId: status.snapshotId })
    expect(ports.listWorktrees).not.toHaveBeenCalled()
    await expect(domain.execute('changes', { view: 'worktrees' }, ctx)).resolves.toMatchObject({ worktrees: [{ cwd }] })
    expect(ports.captureSource).not.toHaveBeenCalled()
    expect(() => parseNativeP4GitArgs('changes', { view: 'stage' })).toThrow()
  })
  it('requires published review, exact source/paths and explicit side-effect confirmation for mutations', async () => {
    const f = fixture()
    const mutate = vi.fn(async (_op: string, _args: unknown, guard: () => void) => { guard(); return { outcome: 'completed' } })
    const domain = createNativeP4GitDomain({ ...f.ports, mutationsAvailable: () => true, mutate })
    const args = { root: cwd, snapshotId: f.status.snapshotId, stamp: 'dev:ino', revision: 'source-real',
      confirmed: true, sideEffectsConfirmed: true, paths: ['a.ts'], message: null }
    await expect(domain.execute('stage', args, f.ctx)).rejects.toThrow('review stale')
    await domain.execute('status', {}, f.ctx)
    expect(() => parseNativeP4GitArgs('stage', { ...args, sideEffectsConfirmed: false })).toThrow()
    expect(() => parseNativeP4GitArgs('stage', { ...args, paths: ['../outside'] })).toThrow()
    await expect(domain.execute('stage', { ...args, paths: ['missing'] }, f.ctx)).rejects.toThrow('paths stale')
    expect(mutate).not.toHaveBeenCalled()
    await domain.execute('status', {}, f.ctx)
    await expect(domain.execute('stage', args, f.ctx)).resolves.toMatchObject({ outcome: 'completed' })
    expect(mutate).toHaveBeenCalledTimes(1)
    await expect(domain.execute('stage', args, f.ctx)).rejects.toThrow('review stale')
  })
  it('consumes review on failed writes without inferring rollback and requires current mutation gates', async () => {
    const f = fixture()
    let ready = true
    const mutate = vi.fn(async () => { throw new Error('command failed; changes unknown') })
    const domain = createNativeP4GitDomain({ ...f.ports, mutationsAvailable: () => ready, mutate })
    const args = { root: cwd, snapshotId: f.status.snapshotId, stamp: 'dev:ino', revision: 'source-real',
      confirmed: true, sideEffectsConfirmed: true, paths: ['a.ts'], message: null }
    await domain.execute('status', {}, f.ctx)
    ready = false
    await expect(domain.execute('stage', args, f.ctx)).rejects.toThrow('gates unavailable')
    expect(mutate).not.toHaveBeenCalled()
    ready = true
    await domain.execute('status', {}, f.ctx)
    await expect(domain.execute('stage', args, f.ctx)).rejects.toThrow('changes unknown')
    await expect(domain.execute('stage', args, f.ctx)).rejects.toThrow('review stale')
    expect(mutate).toHaveBeenCalledTimes(1)
  })
  it('rejects traversal and invalid cursors, and drops arbitrary cwd overrides', () => {
    for (const args of [
      { snapshotId: 's', path: '../secret', scope: 'unstaged' },
      { snapshotId: 's', path: '/secret', scope: 'unstaged' },
      { snapshotId: 's', path: 'C:\\secret', scope: 'unstaged' },
    ]) expect(() => parseNativeP4GitArgs('diff', { stamp: 'dev:ino', revision: 'source-real', ...args })).toThrow()
    expect(() => parseNativeP4GitArgs('history', { cursor: { revision: 'r', offset: 1, extra: true } })).toThrow()
    expect(() => parseNativeP4GitArgs('history', { cursor: { revision: 'r', offset: -1 } })).toThrow()
    expect(parseNativeP4GitArgs('status', { cwd })).toEqual({})
    const diff = { snapshotId: 's', path: 'a.ts', scope: 'unstaged', stamp: 'dev:ino', revision: 'source-real' }
    expect(parseNativeP4GitArgs('diff', { ...diff, cwd: '/other' })).toEqual(diff)
  })
  it('parses exact conflict intents without altering UTF-8 content', () => {
    const snap = { root: cwd, snapshotId: 's', stamp: 'stamp', revision: 'r' }
    const flags = { confirmed: true, sideEffectsConfirmed: true }
    const read = { ...snap, path: 'a.ts' }
    const edit = { ...read, ...flags, strategy: 'content', reviewReceipt: 'current-preview' }
    expect(() => parseNativeP4GitArgs('resolveConflict', { ...edit, content: '', reviewReceipt: null })).toThrow()
    for (const content of ['', '\0', '🙂\r\n你好\n', '🙂'.repeat(20000)]) {
      expect(parseNativeP4GitArgs('resolveConflict', { ...edit, content })).toEqual({ ...edit, content })
    }
    for (const content of [null, 123]) {
      expect(() => parseNativeP4GitArgs('resolveConflict', { ...edit, content })).toThrow()
    }
    expect(() => parseNativeP4GitArgs('resolveConflict', { ...edit, strategy: 'ours', content: '' })).toThrow()
    expect(() => parseNativeP4GitArgs('readConflict', { ...read, path: '../a.ts' })).toThrow()
    for (const op of ['continueOperation', 'abortOperation']) {
      expect(parseNativeP4GitArgs(op, { ...snap, ...flags })).toEqual({ ...snap, ...flags })
      expect(() => parseNativeP4GitArgs(op, { ...snap, ...flags, confirmed: false })).toThrow()
      expect(() => parseNativeP4GitArgs(op, { ...snap, ...flags, sideEffectsConfirmed: false })).toThrow()
    }
  })
  it('preserves complete conflict text including G1 escaping and requires real review receipts or complete nonbinary input', async () => {
    const f = fixture()
    f.status.files[0].conflicted = true; f.status.operation = 'merge'; f.status.conflictCount = 1
    const path = 'a.ts'
    const stages = { base: false, ours: true, theirs: true }
    const stageModes = { base: null, ours: '100644', theirs: '100755' } as const
    const readConflict = vi.fn<NonNullable<NativeP4GitPorts['readConflict']>>().mockResolvedValue({
      path, stages, stageModes, binary: false, truncated: false, ours: `${'🙂'.repeat(8191)}a🙂`, theirs: '\u0001'.repeat(32768), working: ''
    })
    const mutateConflict = vi.fn<NonNullable<NativeP4GitPorts['mutateConflict']>>()
    const domain = createNativeP4GitDomain({ ...f.ports, readConflict, mutateConflict, mutationsAvailable: () => true })
    const snap = { root: cwd, snapshotId: f.status.snapshotId, stamp: 'dev:ino', revision: 'source-real', path }
    const edit = { ...snap, confirmed: true, sideEffectsConfirmed: true, strategy: 'content', content: '', reviewReceipt: 'guessed' }
    await domain.execute('status', {}, f.ctx)
    await expect(domain.execute('readConflict', { ...snap, root: '/wrong' }, f.ctx)).rejects.toThrow('review stale')
    expect(readConflict).not.toHaveBeenCalled()
    const payload = await domain.execute('readConflict', snap, f.ctx)
    expect(payload).toMatchObject({ ...snap, base: null, ours: `${'🙂'.repeat(8191)}a🙂`, theirs: '\u0001'.repeat(32768), working: '', truncated: false })
    const message = { kind: 'response', id: 1, ok: true, value: { domain: 'git', operation: 'readConflict', payload } }
    expect(nativeDisplayPayload(message, 'business.git.readConflict')).toEqual(message)
    await expect(domain.execute('resolveConflict', edit, f.ctx)).rejects.toThrow()
    await domain.execute('status', {}, f.ctx)
    const specialModes = { ...stageModes, ours: '160000', theirs: '120000' } as const
    readConflict.mockResolvedValueOnce({ path, stages, stageModes: specialModes, binary: true, truncated: false })
    await expect(domain.execute('readConflict', snap, f.ctx)).resolves.toMatchObject({ binary: true, truncated: false,
      stageModes: specialModes, base: null, ours: null, theirs: null, working: null, reviewReceipt: null })
    await expect(domain.execute('resolveConflict', edit, f.ctx)).rejects.toThrow('complete text')
    expect(mutateConflict).not.toHaveBeenCalled()
    await domain.execute('status', {}, f.ctx)
    readConflict.mockResolvedValue({ path, stages, stageModes, binary: false, truncated: false, ours: '', theirs: '', working: '' })
    const first = await domain.execute('readConflict', snap, f.ctx) as { reviewReceipt: string }
    const second = await domain.execute('readConflict', snap, f.ctx) as { reviewReceipt: string }
    expect(first.reviewReceipt).toEqual(expect.any(String))
    expect(second.reviewReceipt).not.toBe(first.reviewReceipt)
    const secondReply = { ...message, value: { ...message.value, payload: second } }
    expect(nativeDisplayPayload(secondReply, 'business.git.readConflict')).toEqual(secondReply)
    await expect(domain.execute('resolveConflict', { ...edit, reviewReceipt: first.reviewReceipt }, f.ctx)).rejects.toThrow('complete text')
    await expect(domain.execute('resolveConflict', { ...edit, reviewReceipt: second.reviewReceipt }, f.ctx)).rejects.toThrow('review stale')
    await domain.execute('status', {}, f.ctx)
    const current = await domain.execute('readConflict', snap, f.ctx) as { reviewReceipt: string }
    mutateConflict.mockResolvedValueOnce({ outcome: 'completed-review-unavailable' })
    const apply = { ...edit, reviewReceipt: current.reviewReceipt }
    await expect(domain.execute('resolveConflict', apply, f.ctx)).resolves.toEqual({ outcome: 'completed-review-unavailable', changed: null, refreshRequired: true })
    await expect(domain.execute('resolveConflict', apply, f.ctx)).rejects.toThrow('review stale')
    expect(mutateConflict).toHaveBeenCalledTimes(1)
    await domain.execute('status', {}, f.ctx)
    const cleanupPreview = await domain.execute('readConflict', snap, f.ctx) as { reviewReceipt: string }
    mutateConflict.mockResolvedValueOnce({ outcome: 'temporary-cleanup-unconfirmed' })
    await expect(domain.execute('resolveConflict', { ...edit, reviewReceipt: cleanupPreview.reviewReceipt }, f.ctx))
      .resolves.toEqual({ outcome: 'temporary-cleanup-unconfirmed', changed: null, refreshRequired: true })
  })
  it('rechecks the original service snapshot before refreshing and retires the old operation receipt', async () => {
    const f = fixture()
    f.status.operation = 'rebase'; f.status.conflictCount = 1
    const after: GitWorkspaceSnapshot = { ...f.status, operation: 'none', snapshotId: 'after', conflictCount: 0, files: [] }
    const publishConflictSnapshot = vi.fn()
    const mutateConflict = vi.fn<NonNullable<NativeP4GitPorts['mutateConflict']>>().mockImplementation(async () => {
      f.ports.git.getStatus.mockResolvedValue(after)
      return { outcome: 'completed', snapshot: after }
    })
    const domain = createNativeP4GitDomain({ ...f.ports, mutateConflict, publishConflictSnapshot, mutationsAvailable: () => true })
    const args = { root: cwd, snapshotId: f.status.snapshotId, stamp: 'dev:ino', revision: 'source-real', confirmed: true, sideEffectsConfirmed: true }
    await domain.execute('status', {}, f.ctx)
    await expect(domain.execute('continueOperation', args, f.ctx)).rejects.toThrow('Unresolved')
    expect(mutateConflict).not.toHaveBeenCalled()
    await domain.execute('status', {}, f.ctx)
    await expect(domain.execute('abortOperation', args, f.ctx)).resolves.toEqual({ outcome: 'completed', changed: true, refreshRequired: true })
    expect(mutateConflict).toHaveBeenCalledWith(cwd, { operation: 'abortOperation', active: 'rebase', args }, expect.any(Function))
    expect(publishConflictSnapshot).toHaveBeenCalledExactlyOnceWith(after)
    await expect(domain.execute('abortOperation', { ...args, snapshotId: 'after' }, f.ctx)).rejects.toThrow('review stale')
    f.ports.git.getStatus.mockResolvedValue(f.status)
    await domain.execute('status', {}, f.ctx)
    mutateConflict.mockImplementationOnce(async () => {
      f.ports.git.getStatus.mockRejectedValueOnce(new Error('post-write status unreadable'))
      return { outcome: 'completed', snapshot: after }
    })
    await expect(domain.execute('abortOperation', args, f.ctx)).resolves.toEqual({ outcome: 'completed-review-unavailable', changed: null, refreshRequired: true })
    expect(publishConflictSnapshot).toHaveBeenCalledTimes(1)
  })
  it('stays closed without an explicit offline runner capability proof', async () => {
    const { ports, ctx } = fixture()
    const { assertOfflineReads: _proof, ...unproven } = ports
    const domain = createNativeP4GitDomain(unproven)
    await expect(domain.execute('status', {}, ctx)).rejects.toThrow('unavailable')
    expect(ports.captureSource).not.toHaveBeenCalled()
    expect(ports.git.getStatus).not.toHaveBeenCalled()
  })
  it('publishes exact source/snapshot metadata and disables all mutation controls', async () => {
    const { domain, ctx, ports } = fixture()
    const result = await domain.execute('status', {}, ctx)
    expect(result).toMatchObject({ root: cwd, stamp: 'dev:ino', revision: 'source-real',
      snapshotId: 'snapshot-real', mutationsEnabled: false, truncated: false, totalFiles: 1 })
    expect(ports.captureSource).toHaveBeenCalledTimes(2)
    expect(ports.git.getStatus).toHaveBeenCalledTimes(2)
  })
  it('publishes every status file with accurate total/truncated metadata', async () => {
    const { domain, ctx, status } = fixture()
    status.files = Array.from({ length: 600 }, (_, i) => ({ ...status.files[0], path: `f-${i}` }))
    const result = await domain.execute('status', {}, ctx) as { files: unknown[]; totalFiles: number; truncated: boolean }
    expect(result.files).toEqual(status.files)
    expect(result.totalFiles).toBe(600)
    expect(result.truncated).toBe(false)
  })
  it('requires current snapshot and a real changed path before diff service invocation', async () => {
    const { domain, ctx, ports } = fixture()
    await expect(domain.execute('diff', { snapshotId: 'old', stamp: 'dev:ino', revision: 'source-real', path: 'a.ts', scope: 'unstaged' }, ctx)).rejects.toThrow('stale')
    expect(ports.git.getDiff).not.toHaveBeenCalled()
    await expect(domain.execute('diff', { snapshotId: 'snapshot-real', stamp: 'dev:ino', revision: 'source-real', path: 'secret', scope: 'unstaged' }, ctx)).rejects.toThrow('stale')
    await expect(domain.execute('diff', { snapshotId: 'snapshot-real', stamp: 'replaced-repo', revision: 'source-real', path: 'a.ts', scope: 'unstaged' }, ctx)).rejects.toThrow('stale')
  })
  it('publishes every diff ID without exposing the raw patch or granting read-only selection', async () => {
    const { domain, ctx, diff } = fixture()
    diff.hunks[0].lines = Array.from({ length: 150 }, (_, i) => ({ id: `line-${i}`, kind: 'add' as const, text: 'x' }))
    const result = await domain.execute('diff', { snapshotId: 'snapshot-real', stamp: 'dev:ino', revision: 'source-real', path: 'a.ts', scope: 'unstaged' }, ctx)
    expect(result).toMatchObject({ selectable: false, truncated: false, totalLines: 151 })
    expect(JSON.stringify(result)).not.toContain('PRIVATE FULL PATCH')
    expect(result).toMatchObject({ reviewReceipt: null })
    expect((result as { lines: unknown[] }).lines).toHaveLength(151)
  })
  it('binds real hunk and line IDs to single-use complete byte review and owner', async () => {
    const f = fixture()
    const applySelection = vi.fn(async (_args: unknown, guard: () => void) => { guard(); return { outcome: 'completed' } })
    const domain = createNativeP4GitDomain({ ...f.ports, mutationsAvailable: () => true, applySelection })
    const diffArgs = { snapshotId: f.status.snapshotId, stamp: 'dev:ino', revision: 'source-real', path: 'a.ts', scope: 'unstaged' }
    const d = await domain.execute('diff', diffArgs, f.ctx) as Record<string, unknown>
    expect(d).toMatchObject({ selectable: true, lines: [{ id: 'h1', hunkId: 'h1' }, { id: 'l1', hunkId: 'h1' }] })
    const args = { root: cwd, snapshotId: f.status.snapshotId, stamp: 'dev:ino', revision: 'source-real',
      path: 'a.ts', action: 'stage', reviewReceipt: d.reviewReceipt, patchDigest: d.patchDigest, patchBytes: d.patchBytes,
      hunkId: null, lineIds: ['l1'], confirmed: true, sideEffectsConfirmed: true }
    for (const view of ['review', 'history', 'worktrees']) await domain.execute('changes', { view }, f.ctx)
    await expect(domain.execute('applySelection', args, f.ctx)).resolves.toMatchObject({ outcome: 'completed' })
    await expect(domain.execute('applySelection', args, f.ctx)).rejects.toThrow('review stale')
    expect(applySelection).toHaveBeenCalledTimes(1)
    const h = await domain.execute('diff', diffArgs, f.ctx) as Record<string, unknown>
    await expect(domain.execute('applySelection', { ...args, reviewReceipt: h.reviewReceipt, lineIds: ['forged'] }, f.ctx)).rejects.toThrow('review stale')
    expect(() => parseNativeP4GitArgs('applySelection', { ...args, hunkId: 'h1' })).toThrow()
    const forged = await domain.execute('diff', diffArgs, f.ctx) as Record<string, unknown>
    await expect(domain.execute('applySelection', { ...args, reviewReceipt: forged.reviewReceipt,
      patchDigest: '0'.repeat(64), rawPatch: 'injected' }, f.ctx)).rejects.toThrow('review stale')
    expect(applySelection).toHaveBeenCalledTimes(1)
    const current = await domain.execute('diff', diffArgs, f.ctx) as Record<string, unknown>
    await expect(domain.execute('applySelection', { ...args, reviewReceipt: current.reviewReceipt, action: 'unstage' }, f.ctx)).rejects.toThrow('review stale')
  })
  it('keeps binary and rename unselectable but accepts complete large patches', async () => {
    for (const mode of ['binary', 'rename', 'oversized']) {
      const f = fixture()
      if (mode === 'binary') f.diff.binary = true
      if (mode === 'rename') f.diff.oldPath = 'old.ts'
      if (mode === 'oversized') f.diff.rawPatch = 'x'.repeat(65537)
      const domain = createNativeP4GitDomain({ ...f.ports, mutationsAvailable: () => true, applySelection: vi.fn() })
      const result = await domain.execute('diff', { snapshotId: f.status.snapshotId, stamp: 'dev:ino', revision: 'source-real', path: 'a.ts', scope: 'unstaged' }, f.ctx)
      expect(result).toMatchObject(mode === 'oversized'
        ? { selectable: true, reviewReceipt: expect.any(String), patchBytes: 65537 }
        : { selectable: false, reviewReceipt: null })
    }
  })
  it('rejects dirty/index/branch changes after the read', async () => {
    const { domain, ctx, ports, status } = fixture()
    ports.git.getStatus.mockResolvedValueOnce(status).mockResolvedValueOnce({ ...status, snapshotId: 'new-dirty', branch: 'other' })
    await expect(domain.execute('status', {}, ctx)).rejects.toThrow('source changed')
  })
  it('rejects root stamp or source revision changes including ignored/registration changes', async () => {
    const { domain, ctx, ports } = fixture()
    ports.captureSource.mockResolvedValueOnce({ root: cwd, stamp: 'dev:ino', revision: 'source-real' })
      .mockResolvedValueOnce({ root: cwd, stamp: 'new-inode', revision: 'ignored-registration-changed' })
    await expect(domain.execute('worktrees', {}, ctx)).rejects.toThrow('source changed')
  })
  it('pages history from the original graph without reading the changed workspace or review snapshot', async () => {
    const { domain, ctx, ports, page } = fixture()
    ports.captureSource.mockRejectedValue(new Error('Ignored build output changed during capture'))
    ports.git.getStatus.mockRejectedValue(new Error('Dirty status changed'))
    const cursor = { revision: page.revision, offset: 200 }
    const history = { root: cwd, stamp: 'commit-tree', revision: page.revision, snapshotId: page.revision, page }
    await expect(domain.execute('history', { cursor: null }, ctx)).resolves.toEqual(history)
    await expect(domain.execute('history', { cursor }, ctx)).resolves.toEqual(history)
    expect(ports.git.getCommitTree.mock.calls).toEqual([[cwd, undefined], [cwd, cursor]])
    expect(ports.captureSource).not.toHaveBeenCalled()
    expect(ports.git.getStatus).not.toHaveBeenCalled()
    page.revision = 'b'.repeat(64)
    await expect(domain.execute('history', { cursor }, ctx)).rejects.toThrow('source changed')
  })
  it('rejects history for a different root or a retired selection', async () => {
    const { domain, ctx, ports, page } = fixture()
    ports.git.getCommitTree.mockResolvedValueOnce({ ...page, root: '/other' })
    await expect(domain.execute('history', { cursor: null }, ctx)).rejects.toThrow('source changed')
    ports.git.getCommitTree.mockImplementationOnce(async () => {
      ctx.assertCurrent = () => { throw new Error('stale-owner') }
      return page
    })
    await expect(domain.execute('history', { cursor: null }, ctx)).rejects.toThrow('stale-owner')
  })
  it('rejects worktree fallback/registration mismatch and subdirectory roots', async () => {
    const { domain, ctx, ports } = fixture()
    ports.listWorktrees.mockResolvedValue([{ cwd: '/other', name: 'main', gitBranch: 'main', isMain: true }])
    await expect(domain.execute('worktrees', {}, ctx)).rejects.toThrow('registration')
    ports.captureSource.mockResolvedValue({ root: '/other', stamp: 'dev:ino', revision: 'r' })
    await expect(domain.execute('status', {}, ctx)).rejects.toThrow('source')
  })
  it('holds actual pending after retirement and rejects late selected-owner publication', async () => {
    const { domain, ctx, ports } = fixture()
    let release!: (source: { root: string; stamp: string; revision: string }) => void
    ports.captureSource.mockImplementationOnce(() => new Promise(resolve => { release = resolve }))
    const read = domain.execute('status', {}, ctx) as Promise<unknown>
    expect(() => domain.execute('status', {}, ctx)).toThrow('pending')
    await expect(domain.execute('history', { cursor: null }, ctx)).resolves.toMatchObject({ stamp: 'commit-tree' })
    await expect(domain.execute('changes', { view: 'history' }, ctx)).resolves.toMatchObject({ root: cwd })
    expect(ports.captureSource).toHaveBeenCalledOnce()
    domain.retire?.()
    let drained = false
    const drain = domain.shutdown?.().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    release({ root: cwd, stamp: 'dev:ino', revision: 'r' })
    await expect(read).rejects.toThrow('retired')
    await drain
    expect(drained).toBe(true)
    expect(ports.git.getStatus).not.toHaveBeenCalled()
  })
  it('rechecks captured owner following each await', async () => {
    const { domain, ctx, ports } = fixture()
    ports.captureSource.mockImplementationOnce(async () => {
      ctx.assertCurrent = () => { throw new Error('stale-owner') }
      return { root: cwd, stamp: 'dev:ino', revision: 'r' }
    })
    await expect(domain.execute('status', {}, ctx)).rejects.toThrow('stale-owner')
    expect(ports.git.getStatus).not.toHaveBeenCalled()
  })
})
