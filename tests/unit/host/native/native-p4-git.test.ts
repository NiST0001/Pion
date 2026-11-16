import { describe, expect, it, vi } from 'vitest'
import { createNativeP4GitDomain, type NativeP4GitPorts } from '../../../../src/host/native/business/git'
import { parseNativeP4GitArgs } from '../../../../src/shared/desktop-protocol/native-p4-git'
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
  const page: GitCommitTreePage = { root: cwd, revision: 'refs-real', head: 'abc', currentBranch: 'main',
    commits: [{ hash: 'abc', parents: [], subject: 'first', author: 'person', authoredAt: '2026-01-01' }], refs: [],
    nextCursor: { revision: 'refs-real', offset: 1 } }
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
  it('constructs without reads and advertises strict confirmed mutation operations', () => {
    const { ports, domain } = fixture()
    expect(domain.domain).toBe('git')
    expect(domain.operations).toEqual(['status', 'diff', 'history', 'worktrees', 'stage', 'unstage', 'commit', 'discard', 'createWorktree', 'deleteWorktree', 'applySelection'])
    expect(ports.captureSource).not.toHaveBeenCalled()
    for (const op of ['commit', 'stage', 'discard', 'worktree.delete', 'fetch']) {
      expect(() => domain.parse(op, {})).toThrow()
    }
  })
  it('requires published review, exact source/paths and explicit side-effect confirmation for mutations', async () => {
    const f = fixture()
    const mutate = vi.fn(async (_op: string, _args: unknown, guard: () => void) => { guard(); return { outcome: 'completed' } })
    const domain = createNativeP4GitDomain({ ...f.ports, mutationsAvailable: () => true, mutate })
    const args = { root: cwd, snapshotId: f.status.snapshotId, stamp: 'dev:ino', revision: 'source-real',
      confirmed: true, sideEffectsConfirmed: true, paths: ['a.ts'], message: null }
    await expect(domain.execute('stage', args, f.ctx)).rejects.toThrow('review stale')
    await domain.execute('status', {}, f.ctx)
    expect(() => domain.parse('stage', { ...args, sideEffectsConfirmed: false })).toThrow()
    expect(() => domain.parse('stage', { ...args, paths: ['../outside'] })).toThrow()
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
  it('rejects unknown fields, traversal, arbitrary cwd and forged history cursor fields', () => {
    for (const args of [
      { snapshotId: 's', path: '../secret', scope: 'unstaged' },
      { snapshotId: 's', path: '/secret', scope: 'unstaged' },
      { snapshotId: 's', path: 'C:\\secret', scope: 'unstaged' },
      { snapshotId: 's', path: 'a.ts', scope: 'unstaged', cwd: '/other' }
    ]) expect(() => parseNativeP4GitArgs('diff', { stamp: 'dev:ino', revision: 'source-real', ...args })).toThrow()
    expect(() => parseNativeP4GitArgs('history', { cursor: { revision: 'r', offset: 1, extra: true } })).toThrow()
    expect(() => parseNativeP4GitArgs('history', { cursor: { revision: 'r', offset: -1 } })).toThrow()
    expect(() => parseNativeP4GitArgs('status', { cwd })).toThrow()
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
  it('bounds status files with explicit total/truncated metadata', async () => {
    const { domain, ctx, status } = fixture()
    status.files = Array.from({ length: 600 }, (_, i) => ({ ...status.files[0], path: `f-${i}` }))
    const result = await domain.execute('status', {}, ctx) as { files: unknown[]; totalFiles: number; truncated: boolean }
    expect(result.files.length).toBeLessThanOrEqual(512)
    expect(result.totalFiles).toBe(600)
    expect(result.truncated).toBe(true)
  })
  it('requires current snapshot and a real changed path before diff service invocation', async () => {
    const { domain, ctx, ports } = fixture()
    await expect(domain.execute('diff', { snapshotId: 'old', stamp: 'dev:ino', revision: 'source-real', path: 'a.ts', scope: 'unstaged' }, ctx)).rejects.toThrow('stale')
    expect(ports.git.getDiff).not.toHaveBeenCalled()
    await expect(domain.execute('diff', { snapshotId: 'snapshot-real', stamp: 'dev:ino', revision: 'source-real', path: 'secret', scope: 'unstaged' }, ctx)).rejects.toThrow('stale')
    await expect(domain.execute('diff', { snapshotId: 'snapshot-real', stamp: 'replaced-repo', revision: 'source-real', path: 'a.ts', scope: 'unstaged' }, ctx)).rejects.toThrow('stale')
  })
  it('never publishes raw patch; oversized diff IDs carry no selectable receipt', async () => {
    const { domain, ctx, diff } = fixture()
    diff.hunks[0].lines = Array.from({ length: 150 }, (_, i) => ({ id: `line-${i}`, kind: 'add' as const, text: 'x' }))
    const result = await domain.execute('diff', { snapshotId: 'snapshot-real', stamp: 'dev:ino', revision: 'source-real', path: 'a.ts', scope: 'unstaged' }, ctx)
    expect(result).toMatchObject({ selectable: false, truncated: true, totalLines: 151 })
    expect(JSON.stringify(result)).not.toContain('PRIVATE FULL PATCH')
    expect(result).toMatchObject({ reviewReceipt: null })
    expect((result as { lines: unknown[] }).lines).toHaveLength(120)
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
    await expect(domain.execute('applySelection', args, f.ctx)).resolves.toMatchObject({ outcome: 'completed' })
    await expect(domain.execute('applySelection', args, f.ctx)).rejects.toThrow('review stale')
    expect(applySelection).toHaveBeenCalledTimes(1)
    const h = await domain.execute('diff', diffArgs, f.ctx) as Record<string, unknown>
    await expect(domain.execute('applySelection', { ...args, reviewReceipt: h.reviewReceipt, lineIds: ['forged'] }, f.ctx)).rejects.toThrow('review stale')
    expect(() => domain.parse('applySelection', { ...args, hunkId: 'h1' })).toThrow()
    expect(() => domain.parse('applySelection', { ...args, rawPatch: 'injected' })).toThrow()
    const current = await domain.execute('diff', diffArgs, f.ctx) as Record<string, unknown>
    await expect(domain.execute('applySelection', { ...args, reviewReceipt: current.reviewReceipt, action: 'unstage' }, f.ctx)).rejects.toThrow('review stale')
  })
  it('keeps binary, rename and oversized raw patch review explicitly unselectable', async () => {
    for (const mode of ['binary', 'rename', 'oversized']) {
      const f = fixture()
      if (mode === 'binary') f.diff.binary = true
      if (mode === 'rename') f.diff.oldPath = 'old.ts'
      if (mode === 'oversized') f.diff.rawPatch = 'x'.repeat(65537)
      const domain = createNativeP4GitDomain({ ...f.ports, mutationsAvailable: () => true, applySelection: vi.fn() })
      await expect(domain.execute('diff', { snapshotId: f.status.snapshotId, stamp: 'dev:ino', revision: 'source-real', path: 'a.ts', scope: 'unstaged' }, f.ctx))
        .resolves.toMatchObject({ selectable: false, reviewReceipt: null })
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
  it('forwards genuine history cursor and preserves service next revision/offset', async () => {
    const { domain, ctx, ports, page } = fixture()
    const cursor = { revision: 'refs-real', offset: 200 }
    const result = await domain.execute('history', { cursor }, ctx)
    expect(ports.git.getCommitTree).toHaveBeenCalledWith(cwd, cursor)
    expect(result).toMatchObject({ page })
    page.revision = 'refs-changed'
    await expect(domain.execute('history', { cursor }, ctx)).rejects.toThrow('source changed')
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
