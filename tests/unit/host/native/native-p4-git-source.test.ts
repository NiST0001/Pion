import { createHash } from 'node:crypto'
import { readdirSync, renameSync, writeFileSync } from 'node:fs'
import { chmod, lstat, mkdtemp, mkdir, readFile, writeFile, rename, rm, realpath, symlink } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, sep, win32 } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { CommandChunk, CommandResult, CommandSpec } from '../../../../src/main/command-runner'
import { runGitBuffer } from '../../../../src/main/git/process'
import { runGit } from '../../../../src/main/git'
import { parseUnifiedDiff } from '../../../../src/main/git/parsers'
import type { GitService } from '../../../../src/main/git-service'
import { getGitCommitTree, GitMetadataCloseUnknown } from '../../../../src/main/git/commit-tree'
import type { FileHandle } from 'node:fs/promises'
import { createNativeP4GitSource } from '../../../../src/host/native/business/git-source'
import { createNativeWorktreeHelperScope } from '../../../../src/host/native/business/worktree-helper'
import { createNativeP4WorktreeSource } from '../../../../src/host/native/business/worktree-source'
import type { NativeWorktreeLifecyclePort } from '../../../../src/host/native/business/worktrees'
import { GIT_COMMIT_TREE_PAGE_SIZE } from '../../../../src/shared/git-commit-tree'

async function expectLocallySettled(source: ReturnType<typeof createNativeP4GitSource>, call: Promise<unknown>): Promise<void> {
  await call.catch(() => undefined)
  expect(() => source.assertOfflineReads!()).not.toThrow()
}

const dirs: string[] = []
afterEach(async () => {
  vi.unstubAllGlobals(); vi.unstubAllEnvs()
  await Promise.all(dirs.splice(0).map(path => rm(path, { recursive: true, force: true })))
})
const gitPath = (path: string) => path.split(sep).join('/')
const withFs = it.runIf(process.platform === 'linux' || process.env.PION_GIT_FS_HELPER)
// The Linux helper fixture exercises the same openat transaction and actual stdio
// protocol as Darwin. Without the fixture Linux keeps its normal procfs path.
function useHelper() {
  if (process.platform === 'linux' && process.env.PION_GIT_FS_HELPER) {
    vi.stubGlobal('process', Object.create(process, { platform: { value: 'win32' } }))
  }
}
async function fixture(writes = false) {
  const cwd = await realpath(await mkdtemp(join(tmpdir(), 'pion-p4-git-source-')))
  dirs.push(cwd)
  await mkdir(join(cwd, '.git'))
  await writeFile(join(cwd, '.git/index'), 'index')
  await writeFile(join(cwd, 'tracked'), 'tracked contents')
  await writeFile(join(cwd, 'ignored'), 'ignored contents')
  let statusExtra = ''
  let registration = `worktree ${gitPath(cwd)}\0HEAD ${'a'.repeat(40)}\0branch refs/heads/main\0\0`
  let receipt = true
  const runner = { run: vi.fn(async (_id: string, spec: CommandSpec, emit: (chunk: CommandChunk) => void, raw?: (chunk: Buffer) => void): Promise<CommandResult> => {
    const start = spec.args.findIndex(arg => ['rev-parse', 'status', 'ls-files', 'for-each-ref', 'worktree', 'diff', 'config', 'symbolic-ref', 'show-ref', 'cat-file', 'log', 'add', 'restore', 'rm', 'commit', 'apply', 'show', 'checkout-index', 'merge'].includes(arg))
    const args = spec.args.slice(start)
    let text = ''
    if (args[0] === 'rev-parse') text = gitPath(args.includes('--git-path') ? join(cwd, '.git', args.at(-1)!)
      : args.includes('--absolute-git-dir') ? join(cwd, '.git') : args.includes('--verify') ? 'a'.repeat(40) : cwd) + (sep === '\\' ? '\r\n' : '\n')
    else if (args[0] === 'show') raw?.(Buffer.from([0x00, 0xff, 0x61]))
    else if (args[0] === 'symbolic-ref') text = 'refs/heads/main\n'
    else if (args[0] === 'show-ref') text = ''
    else if (args[0] === 'cat-file') text = 'commit\n'
    // %aI uses an explicit numeric UTC offset; -z ends the five-field record.
    else if (args[0] === 'log') text = ['a'.repeat(40), '', 'fixture commit', 'Fixture', '2026-01-01T00:00:00+00:00'].join('\0') + '\0'
    else if (args[0] === 'config') text = 'filter.mock.clean\0filter.mock.process\0'
    else if (args[0] === 'worktree') text = registration
    else if (args[0] === 'for-each-ref') text = args.some(arg => arg.includes('%(objecttype)'))
      ? ['refs/heads/main', 'a'.repeat(40), 'commit', '', ''].join('\0') + '\0\n'
      : `refs/heads/main\0${'a'.repeat(40)}\0\n`
    else if (args[0] === 'status') text = '# branch.oid ' + 'a'.repeat(40) + '\0# branch.head main\0! ignored\0' + statusExtra
    else if (args.includes('--stage')) text = `100644 ${'a'.repeat(40)} 0\ttracked\0`
    else if (args.includes('--ignored')) text = 'ignored\0'
    else if (args[0] === 'ls-files') text = 'tracked\0'
    else if (args[0] === 'diff') text = 'diff result'
    if (text) emit({ stream: 'stdout', text })
    return { exitCode: 0, durationMs: 1, cancelled: false, timedOut: false,
      ...(receipt ? { closeReceipt: { version: 1 as const, boundary: 'child-and-stdio-closed' as const } } : {}) }
  }) }
  const git = { getCommitTree: vi.fn(getGitCommitTree), getStatus: vi.fn(async (root: string) => {
    await runGitBuffer(root, ['status', '--porcelain=v2', '-z'])
    return { root } as Awaited<ReturnType<import('../../../../src/main/git-service').GitService['getStatus']>>
  }), getDiff: vi.fn(async (root: string, path: string) => {
    await runGitBuffer(root, ['diff', '--', path])
    return {} as Awaited<ReturnType<import('../../../../src/main/git-service').GitService['getDiff']>>
  }), stagePaths: vi.fn(async (root: string, _snapshot: string, paths: string[], guard?: () => Promise<void>) => {
    await guard?.()
    await runGitBuffer(root, ['add', '-A', '--', ...paths])
    return { root } as Awaited<ReturnType<import('../../../../src/main/git-service').GitService['stagePaths']>>
  }), unstagePaths: vi.fn(async (root: string, _snapshot: string, paths: string[], guard?: () => Promise<void>) => {
    await guard?.()
    await runGitBuffer(root, ['restore', '--staged', '--', ...paths])
    return { root } as Awaited<ReturnType<import('../../../../src/main/git-service').GitService['unstagePaths']>>
  }), commit: vi.fn(async (root: string, _snapshot: string, message: string, guard?: () => Promise<void>) => {
    await guard?.()
    await runGitBuffer(root, ['commit', '--file=-'], { input: `${message.trim()}\n`, timeoutMs: 600_000, env: { GIT_EDITOR: 'true' } })
    return {} as Awaited<ReturnType<import('../../../../src/main/git-service').GitService['commit']>>
  }) }
  const applySelection = vi.fn(async (request: import('../../../../src/shared/types').GitSelectionRequest) => {
    const args = ['apply', ...(request.action !== 'discard' ? ['--cached'] : []), '--recount', '--unidiff-zero', '--whitespace=nowarn', '-']
    await runGitBuffer(request.cwd, ['apply', '--check', ...args.slice(1)], { input: 'SELECTED PRIVATE PATCH' })
    await runGitBuffer(request.cwd, args, { input: 'SELECTED PRIVATE PATCH' })
    return { root: request.cwd } as Awaited<ReturnType<import('../../../../src/main/git-service').GitService['applySelection']>>
  })
  const selectionGit = { ...git, applySelection }
  const assertCurrent = vi.fn(() => {})
  const assertTrusted = vi.fn(() => {})
  const assertMutationReady = vi.fn(() => {})
  const options = { runner, assertCurrent, gitFsHelper: process.env.PION_GIT_FS_HELPER, ...(writes ? { assertTrusted, assertMutationReady } : {}) }
  const source = createNativeP4GitSource({ ...options, git: selectionGit })
  const withConflict = (resolveConflict: GitService['resolveConflict']) => createNativeP4GitSource({ ...options, git: { ...git, resolveConflict } })
  return { cwd, source, git, withConflict, applySelection, runner, assertCurrent, assertTrusted, assertMutationReady,
    setConflict: (path: string) => { statusExtra = `u UU N... 100644 100644 100644 100644 base ours theirs ${path}\0` },
    registerTarget: (target: string, branch: string) => { registration += `worktree ${gitPath(target)}\0HEAD ${'a'.repeat(40)}\0branch refs/heads/${branch}\0\0` },
    invalidRegistry: () => { registration = 'bad\0\0' }, loseReceipt: () => { receipt = false }, ignoredDirectory: () => { statusExtra = '! cache/\0' } }
}

describe('native P4 owner-guarded offline Git source (mock runner only)', () => {
  it('scopes the original conflict read and resolution to the selected path and keeps raw object bytes', async () => {
    const f = await fixture(true)
    const readConflict = vi.fn(async (root: string, path: string) => {
      await runGitBuffer(root, ['ls-files', '--unmerged', '-z', '--', `:(literal)${path}`])
      const bytes = await runGitBuffer(root, ['show', `:2:${path}`])
      expect(bytes).toEqual(Buffer.from([0x00, 0xff, 0x61]))
      return { path, binary: true, truncated: false, stages: { base: false, ours: true, theirs: true },
        stageModes: { base: null, ours: '100644', theirs: '100755' } } as const
    })
    const resolveConflict = vi.fn(async (root: string, _id: string, path: string, _strategy: string) => {
      await readConflict(root, path)
      await runGitBuffer(root, ['checkout-index', '--force', '--stage=2', '--', path])
      await runGitBuffer(root, ['add', '-A', '--', path])
      return { root, snapshotId: 'new' } as Awaited<ReturnType<import('../../../../src/main/git-service').GitService['resolveConflict']>>
    })
    const source = createNativeP4GitSource({ git: { ...f.git, readConflict, resolveConflict }, runner: f.runner,
      assertCurrent: f.assertCurrent, assertTrusted: f.assertTrusted, assertMutationReady: f.assertMutationReady })
    const args = { ...await source.captureSource(f.cwd), snapshotId: 'old', path: 'tracked' }
    await expect(source.readConflict!(f.cwd, args, () => {})).resolves.toMatchObject({ path: 'tracked', binary: true, stages: { ours: true } })
    expect(f.assertMutationReady).not.toHaveBeenCalled()
    const calls = () => f.runner.run.mock.calls.map(([, spec]) => spec)
    expect(calls().find(spec => spec.args.includes('--unmerged'))?.env?.GIT_LITERAL_PATHSPECS).toBe('0')
    expect(calls().find(spec => spec.args.includes('show'))?.env?.GIT_LITERAL_PATHSPECS).toBe('1')
    const ours = { ...args, confirmed: true, sideEffectsConfirmed: true, strategy: 'ours', content: null } as const
    await expect(source.mutateConflict!(f.cwd, { operation: 'resolveConflict', args: ours }, () => {}))
      .resolves.toMatchObject({ outcome: 'completed', snapshot: { root: f.cwd, snapshotId: 'new' } })
    expect(calls().find(spec => spec.args.includes('checkout-index'))?.args.slice(-5)).toEqual(['checkout-index', '--force', '--stage=2', '--', 'tracked'])
    expect(calls().filter(spec => spec.args.includes('add'))).toHaveLength(1)
    const original = resolveConflict.getMockImplementation()!
    resolveConflict.mockImplementationOnce(async (...params) => { await original(...params); throw new Error('changedSnapshot failed') })
    await expect(source.mutateConflict!(f.cwd, { operation: 'resolveConflict', args: ours }, () => {}))
      .resolves.toEqual({ outcome: 'completed-review-unavailable' })
    await writeFile(join(f.cwd, '.git/MERGE_AUTOSTASH'), 'different autostash')
    await expect(source.mutateConflict!(f.cwd, { operation: 'resolveConflict', args: ours }, () => {})).rejects.toThrow('source stale')
    expect(resolveConflict).toHaveBeenCalledTimes(2)
    await source.shutdown()
    await f.source.shutdown()
  })
  withFs('anchors the original service filesystem seam and then stages the chosen path', async () => {
    const windows = process.platform === 'win32'
    useHelper()
    const f = await fixture(true)
    const resolveConflict: import('../../../../src/main/git-service').GitService['resolveConflict'] = async (root, _id, path, strategy, content, filesystem) => {
      if (strategy === 'content') await filesystem!.writeContent(root, path, content!)
      else await filesystem!.removeMissingSide(root, path)
      await runGitBuffer(root, ['add', '-A', '--', path])
      return { root, snapshotId: 'new' } as Awaited<ReturnType<typeof resolveConflict>>
    }
    const source = f.withConflict(resolveConflict)
    const flags = { confirmed: true, sideEffectsConfirmed: true, snapshotId: 'old', path: 'src/文 件' } as const
    const target = join(f.cwd, flags.path)
    await mkdir(join(f.cwd, 'src'))
    await rename(join(f.cwd, 'tracked'), target)
    f.setConflict(flags.path)
    if (!windows) await chmod(target, 0o755)
    const mode = (await lstat(target)).mode & 0o777
    for (const content of ['', '解决\0\r\n']) {
      const args = { ...await source.captureSource(f.cwd), ...flags, strategy: 'content', content, reviewReceipt: 'issued' } as const
      await expect(source.mutateConflict!(f.cwd, { operation: 'resolveConflict', args }, () => {}))
        .resolves.toMatchObject({ outcome: 'completed' })
      await expect(readFile(target, 'utf8')).resolves.toBe(content)
      expect((await lstat(target)).mode & 0o777).toBe(mode)
    }
    const ours = { ...await source.captureSource(f.cwd), ...flags, strategy: 'ours', content: null } as const
    await expect(source.mutateConflict!(f.cwd, { operation: 'resolveConflict', args: ours }, () => {}))
      .resolves.toMatchObject({ outcome: 'completed' })
    await expect(readFile(target)).rejects.toMatchObject({ code: 'ENOENT' })
    await source.shutdown()
    await f.source.shutdown()
  })
  withFs('refuses add after a resolved file is edited or a deleted side is recreated', async () => {
    useHelper()
    const f = await fixture(true)
    const resolveConflict: GitService['resolveConflict'] = async (root, _id, path, strategy, content, filesystem) => {
      if (strategy === 'content') await filesystem!.writeContent(root, path, content!)
      else await filesystem!.removeMissingSide(root, path)
      // Same-size edit of the actual written inode, or a new entry after unlink.
      await writeFile(join(root, path), 'raced!\n')
      await runGitBuffer(root, ['add', '-A', '--', path])
      throw new Error('unexpected add')
    }
    const source = f.withConflict(resolveConflict)
    for (const choice of [{ strategy: 'content', content: 'chosen\n', reviewReceipt: 'issued' }, { strategy: 'ours', content: null }] as const) {
      const args = { ...await source.captureSource(f.cwd), snapshotId: 'old', path: 'tracked',
        confirmed: true, sideEffectsConfirmed: true, ...choice } as const
      await expect(source.mutateConflict!(f.cwd, { operation: 'resolveConflict', args }, () => {})).rejects.toThrow('working file changed')
      await expect(readFile(join(f.cwd, 'tracked'), 'utf8')).resolves.toBe('raced!\n')
    }
    expect(f.runner.run.mock.calls.some(([, spec]) => spec.args.includes('add'))).toBe(false)
    await source.shutdown()
    await f.source.shutdown()
  })
  withFs('reports a replaced temp entry without deleting it', async () => {
    useHelper()
    const f = await fixture(true)
    const resolveConflict: GitService['resolveConflict'] = async (root, _id, path, _strategy, content, filesystem) => {
      await filesystem!.writeContent(root, path, content!)
      throw new Error('unexpected publication')
    }
    let moved: string | undefined
    f.assertTrusted.mockImplementation(() => {
      if (moved) return
      const name = readdirSync(f.cwd).find(name => name.startsWith('.pion-merge-'))
      if (!name) return
      moved = join(f.cwd, name)
      renameSync(moved, join(f.cwd, 'original-temp'))
      writeFileSync(moved, 'replacement entry')
    })
    const source = f.withConflict(resolveConflict)
    const args = { ...await source.captureSource(f.cwd), snapshotId: 'old', path: 'tracked',
      confirmed: true, sideEffectsConfirmed: true, strategy: 'content', content: 'chosen\n', reviewReceipt: 'issued' } as const
    await expect(source.mutateConflict!(f.cwd, { operation: 'resolveConflict', args }, () => {}))
      .resolves.toEqual({ outcome: 'temporary-cleanup-unconfirmed' })
    await expect(readFile(moved!, 'utf8')).resolves.toBe('replacement entry')
    await expect(readFile(join(f.cwd, 'original-temp'), 'utf8')).resolves.toBe('chosen\n')
    await expect(readFile(join(f.cwd, 'tracked'), 'utf8')).resolves.toBe('tracked contents')
    await source.shutdown()
    await f.source.shutdown()
  })
  it('reads captured preview bytes and rejects a temporarily replaced ordinary parent', async () => {
    const f = await fixture()
    const path = 'parent/tracked'
    const parent = join(f.cwd, 'parent'), saved = join(f.cwd, 'saved'), alternate = join(f.cwd, 'alternate')
    await mkdir(parent); await mkdir(alternate)
    await rename(join(f.cwd, 'tracked'), join(f.cwd, path))
    await writeFile(join(alternate, 'tracked'), 'not the source!')
    f.setConflict(path)
    let swap = false
    const readConflict: GitService['readConflict'] = async (root, path, readWorking) => {
      if (swap) { await rename(parent, saved); await rename(alternate, parent) }
      try {
        const result = await readWorking!(root, path)
        return { path, binary: false, truncated: false, stages: { base: false, ours: true, theirs: false },
          stageModes: { base: null, ours: '100644', theirs: null }, working: result.bytes?.toString('utf8') }
      } finally { if (swap) { await rename(parent, alternate); await rename(saved, parent) } }
    }
    const source = createNativeP4GitSource({ git: { ...f.git, readConflict }, runner: f.runner, assertCurrent: f.assertCurrent })
    const args = { ...await source.captureSource(f.cwd), snapshotId: 'old', path }
    await expect(source.readConflict!(f.cwd, args, () => {})).resolves.toMatchObject({ working: 'tracked contents' })
    swap = true
    await expect(source.readConflict!(f.cwd, args, () => {})).rejects.toThrow('working source stale')
    await expect(readFile(join(f.cwd, path), 'utf8')).resolves.toBe('tracked contents')
    await source.shutdown()
    await f.source.shutdown()
  })
  it('reads ordinary conflicts without procfs, refusing linked parents and unavailable helpers', async () => {
    vi.stubEnv('PION_GIT_FS_HELPER', undefined)
    const f = await fixture()
    if (process.platform === 'linux') vi.stubGlobal('process', Object.create(process, { platform: { value: 'win32' } }))
    const folder = join(f.cwd, 'folder')
    await mkdir(folder)
    await writeFile(join(folder, 'file'), 'first')
    f.setConflict('folder/file')
    const first = await f.source.captureSource(f.cwd)
    await writeFile(join(folder, 'file'), 'second')
    expect((await f.source.captureSource(f.cwd)).revision).not.toBe(first.revision)
    await symlink(folder, join(f.cwd, 'linked'), 'junction')
    f.setConflict('linked/file')
    await expect(f.source.captureSource(f.cwd)).rejects.toThrow('symlink ancestor')
    f.setConflict('folder/file')
    await mkdir(join(f.cwd, '.git/rebase-merge'))
    await expect(f.source.captureSource(f.cwd)).rejects.toThrow('handle-relative filesystem helper unavailable')
    expect(f.assertTrusted).not.toHaveBeenCalled()
    await f.source.shutdown()
  })
  withFs('captures nested operation directories, link entries and conflict directories by identity', async () => {
    useHelper()
    const f = await fixture()
    const admin = join(f.cwd, '.git', 'rebase-merge')
    await mkdir(join(admin, '子目录'), { recursive: true })
    const todo = join(admin, '子目录', 'todo')
    await writeFile(todo, 'abc')
    const work = join(f.cwd, 'work')
    await mkdir(work)
    await symlink(f.cwd, join(work, 'loop'), 'junction')
    f.setConflict('work')
    const first = await f.source.captureSource(f.cwd)
    expect(await f.source.captureSource(f.cwd)).toEqual(first)
    await writeFile(todo, 'xyz')
    const changed = await f.source.captureSource(f.cwd)
    expect(changed.revision).not.toBe(first.revision)
    await mkdir(join(work, 'empty'))
    expect((await f.source.captureSource(f.cwd)).revision).not.toBe(changed.revision)
    await f.source.shutdown()
  })
  withFs('rechecks policy with the temporary file held, then removes only its own staging entry', async () => {
    useHelper()
    const f = await fixture(true)
    const file = 'sub/文 件'
    await mkdir(join(f.cwd, 'sub'))
    await writeFile(join(f.cwd, file), 'original')
    f.setConflict(file)
    const resolveConflict: GitService['resolveConflict'] = async (root, _id, path, _strategy, content, filesystem) => {
      await filesystem!.writeContent(root, path, content!)
      throw new Error('unexpected publication')
    }
    const source = f.withConflict(resolveConflict)
    const args = { ...await source.captureSource(f.cwd), snapshotId: 'old', path: file, confirmed: true,
      sideEffectsConfirmed: true, strategy: 'content', content: '解决\0\n', reviewReceipt: 'issued' } as const
    f.assertTrusted.mockImplementation(() => {
      if (readdirSync(join(f.cwd, 'sub')).some(name => name.startsWith('.pion-merge-'))) throw new Error('policy tightened')
    })
    await expect(source.mutateConflict!(f.cwd, { operation: 'resolveConflict', args }, () => {})).rejects.toThrow('policy tightened')
    expect(readdirSync(join(f.cwd, 'sub'))).toEqual(['文 件'])
    expect(await readFile(join(f.cwd, file), 'utf8')).toBe('original')
    await source.shutdown(); await f.source.shutdown()
  })
  it('reuses original selected-patch service through guarded fixed check/apply argv and actual close', async () => {
    const f = await fixture(true)
    const patch = 'COMPLETE PRIVATE PATCH'
    f.git.getDiff.mockResolvedValue({ snapshotId: 's', path: 'tracked', scope: 'unstaged', binary: false, selectable: true,
      rawPatch: patch, hunks: [], additions: 1, deletions: 0 })
    const args = { ...await f.source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const, sideEffectsConfirmed: true as const,
      path: 'tracked', action: 'stage' as const, reviewReceipt: 'private-review', patchDigest: createHash('sha256').update(patch).digest('hex'),
      patchBytes: Buffer.byteLength(patch), hunkId: null, lineIds: ['real-line'] }
    const guard = vi.fn(() => {})
    await expect(f.source.applySelection!(args, guard)).resolves.toMatchObject({ outcome: 'completed', operation: 'applySelection' })
    expect(f.applySelection).toHaveBeenCalledWith({ cwd: f.cwd, snapshotId: 's', path: 'tracked', action: 'stage', lineIds: ['real-line'] }, expect.any(Function))
    const writes = f.runner.run.mock.calls.map(([, spec]) => spec).filter(spec => spec.args.includes('apply'))
    expect(writes).toHaveLength(2)
    expect(writes[0].args.slice(-7)).toEqual(['apply', '--check', '--cached', '--recount', '--unidiff-zero', '--whitespace=nowarn', '-'])
    expect(writes[1].input).toBe('SELECTED PRIVATE PATCH')
    expect(writes[1].env?.GIT_LITERAL_PATHSPECS).toBe('1')
    await expect(f.source.applySelection!({ ...args, patchDigest: '0'.repeat(64) }, guard)).rejects.toThrow('bytes changed')
    expect(f.applySelection).toHaveBeenCalledTimes(1)
    const originalSelection = f.applySelection.getMockImplementation()!
    f.applySelection.mockImplementationOnce(async request => { await originalSelection(request); throw new Error('readback failed') })
    await expect(f.source.applySelection!(args, guard)).resolves.toMatchObject({ outcome: 'completed-review-unavailable', refreshRequired: true })
    expect(f.runner.run.mock.calls.filter(([, spec]) => spec.args.includes('apply'))).toHaveLength(4)
    await f.source.shutdown()
  })
  it('maps reviewed line identity across an unrelated workspace change only when the target patch matches', async () => {
    const f = await fixture(true)
    const patch = 'diff --git a/tracked b/tracked\n--- a/tracked\n+++ b/tracked\n@@ -1 +1 @@\n-before\n+after\n'
    const reviewed = parseUnifiedDiff(patch, 'reviewed', 'tracked', 'unstaged')
    const current = parseUnifiedDiff(patch, 'other-file-changed', 'tracked', 'unstaged')
    f.git.getDiff.mockResolvedValue(current)
    const args = { ...await f.source.captureSource(f.cwd), snapshotId: 'reviewed', path: 'tracked', action: 'stage' as const,
      reviewReceipt: 'review', patchDigest: createHash('sha256').update(patch).digest('hex'), patchBytes: Buffer.byteLength(patch),
      hunkId: null, lineIds: [reviewed.hunks[0].lines[1].id], confirmed: true as const, sideEffectsConfirmed: true as const }
    await expect(f.source.applySelection!(args, () => {})).resolves.toMatchObject({ outcome: 'completed' })
    expect(f.applySelection).toHaveBeenCalledWith(expect.objectContaining({ snapshotId: current.snapshotId,
      lineIds: [current.hunks[0].lines[1].id] }), expect.any(Function))
    await f.source.shutdown()
  })
  it('rechecks the real selection guard after --check and before the actual selected patch', async () => {
    const f = await fixture(true)
    const patch = 'COMPLETE PRIVATE PATCH'
    f.git.getDiff.mockResolvedValue({ snapshotId: 's', path: 'tracked', scope: 'unstaged', binary: false, selectable: true,
      rawPatch: patch, hunks: [], additions: 1, deletions: 0 })
    const args = { ...await f.source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const, sideEffectsConfirmed: true as const,
      path: 'tracked', action: 'discard' as const, reviewReceipt: 'review', patchDigest: createHash('sha256').update(patch).digest('hex'),
      patchBytes: Buffer.byteLength(patch), hunkId: 'hunk', lineIds: [] }
    const original = f.runner.run.getMockImplementation()!
    f.runner.run.mockImplementation(async (...params) => {
      const result = await original(...params)
      if (params[1].args.includes('--check')) f.assertMutationReady.mockImplementation(() => { throw new Error('policy tightened') })
      return result
    })
    await expect(f.source.applySelection!(args, () => {})).rejects.toThrow('policy tightened')
    const applies = f.runner.run.mock.calls.filter(([, spec]) => spec.args.includes('apply'))
    expect(applies).toHaveLength(1)
    expect(applies[0][1].args).toContain('--check')
    expect(applies[0][1].args).not.toContain('--cached')
    await f.source.shutdown()
  })
  it('settles a returned selection-check failure without holding the source or shutdown', async () => {
    const f = await fixture(true)
    const patch = 'COMPLETE PRIVATE PATCH'
    f.git.getDiff.mockResolvedValue({ snapshotId: 's', path: 'tracked', scope: 'unstaged', binary: false, selectable: true,
      rawPatch: patch, hunks: [], additions: 1, deletions: 0 })
    const args = { ...await f.source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const, sideEffectsConfirmed: true as const,
      path: 'tracked', action: 'unstage' as const, reviewReceipt: 'review', patchDigest: createHash('sha256').update(patch).digest('hex'),
      patchBytes: Buffer.byteLength(patch), hunkId: 'hunk', lineIds: [] }
    f.git.getDiff.mockResolvedValue({ snapshotId: 's', path: 'tracked', scope: 'staged', binary: false, selectable: true,
      rawPatch: patch, hunks: [], additions: 1, deletions: 0 })
    const original = f.runner.run.getMockImplementation()!
    f.runner.run.mockImplementation(async (...params) => {
      const result = await original(...params)
      if (params[1].args.includes('apply')) delete result.closeReceipt
      return result
    })
    const call = f.source.applySelection!(args, () => {})
    await expectLocallySettled(f.source, call)
    await f.source.shutdown()
    expect(f.runner.run.mock.calls.filter(([, spec]) => spec.args.includes('apply'))).toHaveLength(1)
  })
  it('writes only via strict operation-scoped runner and bounded stdin, leaving read runner closed', async () => {
    const f = await fixture(true)
    const args = { ...await f.source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const,
      sideEffectsConfirmed: true as const, paths: ['tracked'], message: null }
    const guard = vi.fn(() => {})
    await expect(f.source.mutate!('stage', args, guard)).resolves.toMatchObject({ outcome: 'completed' })
    await expect(f.source.mutate!('unstage', args, guard)).resolves.toMatchObject({ outcome: 'completed' })
    await expect(f.source.mutate!('commit', { ...args, paths: [], message: 'bounded message' }, guard)).resolves.toMatchObject({ outcome: 'completed' })
    const commands = f.runner.run.mock.calls.map(([, spec]) => spec).filter(spec => ['add', 'restore', 'commit'].some(c => spec.args.includes(c)))
    expect(commands).toHaveLength(3)
    expect(commands[0].args).toEqual(['--no-lazy-fetch', '--no-pager', 'add', '-A', '--', 'tracked'])
    expect(commands[2]).toMatchObject({ input: 'bounded message\n', timeoutMs: 600_000, env: { GIT_EDITOR: 'true', GIT_LITERAL_PATHSPECS: '1' } })
    expect(guard).toHaveBeenCalled()
    f.git.getStatus.mockImplementationOnce(async root => {
      await runGitBuffer(root, ['add', '-A', '--', 'tracked'])
      throw new Error('unreachable')
    })
    await expect(f.source.git.getStatus(f.cwd)).rejects.toThrow('Unsupported offline Git command')
    await f.source.shutdown()
  })
  it('closes writes without central trust/readiness and rejects redirected mutation argv', async () => {
    const f = await fixture()
    expect(f.source.mutationsAvailable!(f.cwd)).toBe(false)
    const args = { ...await f.source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const,
      sideEffectsConfirmed: true as const, paths: ['tracked'], message: null }
    await expect(f.source.mutate!('stage', args, () => {})).rejects.toThrow('gates unavailable')
    expect(f.git.stagePaths).not.toHaveBeenCalled()
    const w = await fixture(true)
    const current = { ...args, ...await w.source.captureSource(w.cwd) }
    w.git.stagePaths.mockImplementationOnce(async root => {
      await runGitBuffer(root, ['add', '-A', '--', 'other'])
      throw new Error('unreachable')
    })
    await expect(w.source.mutate!('stage', current, () => {})).rejects.toThrow('Unsupported Git mutation')
    expect(w.runner.run.mock.calls.some(([, spec]) => spec.args.includes('add'))).toBe(false)
    await f.source.shutdown(); await w.source.shutdown()
  })
  it.each(['terminal', 'verification'] as const)('returns a pre-helper %s refusal for deletion and keeps Git usable', async gate => {
    const f = await fixture(true)
    const target = join(f.cwd, '.pion-worktrees/topic')
    f.registerTarget(target, 'topic')
    const busy = new Error(`${gate} still active`)
    const run = vi.fn<NativeWorktreeLifecyclePort['run']>()
    const lifecycle = createNativeP4WorktreeSource({
      bridge: { assertNativeGitMutationReady() {}, createBranch: vi.fn(), deleteBranch: vi.fn() },
      assertCurrent() {}, helperScope: { assertReady() {}, run },
      terminal: gate === 'terminal' ? { kind: 'enabled', assertIdle: () => { throw busy } } : { kind: 'disabled' },
      assertExternalIdle: cwd => { if (gate === 'verification' && cwd === target) throw busy }
    })
    const source = createNativeP4GitSource({ git: f.git, runner: f.runner, assertCurrent() {}, assertTrusted() {}, assertMutationReady() {}, worktreeLifecycle: lifecycle })
    const args = { ...await source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const, sideEffectsConfirmed: true as const, branch: 'topic', cwd: target }
    await expect(source.mutateWorktree!('deleteWorktree', args, 1, () => {})).rejects.toBe(busy)
    expect(run).not.toHaveBeenCalled()
    await expect(source.git.getStatus(f.cwd)).resolves.toMatchObject({ root: f.cwd })
    await source.shutdown(); await f.source.shutdown()
  })
  it('returns a positively closed worktree preflight child failure without parking the source', async () => {
    const f = await fixture(true)
    const scope = createNativeWorktreeHelperScope({ runner: f.runner, assertCurrent() {}, assertMutationReady() {},
      withMutation: async (_cwd, work) => work() })
    const original = f.runner.run.getMockImplementation()!
    f.runner.run.mockImplementation(async (...params) => {
      const result = await original(...params)
      return params[1].args.includes('check-ref-format') ? { ...result, exitCode: 1 } : result
    })
    const source = createNativeP4GitSource({ git: f.git, runner: f.runner, assertCurrent() {}, assertTrusted() {}, assertMutationReady() {},
      worktreeLifecycle: { terminal: { kind: 'disabled' }, assertReady() {}, run: request => scope.run(request, {
        createBranch: vi.fn(async () => {
          await runGit(f.cwd, ['check-ref-format', '--branch', 'topic'])
          throw new Error('unreachable')
        }), deleteBranch: vi.fn()
      }, async () => {}) } })
    const args = { ...await source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const, sideEffectsConfirmed: true as const, branch: 'topic', cwd: null }
    await expect(source.mutateWorktree!('createWorktree', args, 1, () => {})).rejects.toThrow('command failed')
    expect(() => source.assertOfflineReads!()).not.toThrow()
    expect(scope.actualPending).toBe(false)
    expect(f.runner.run.mock.calls.some(([, spec]) => spec.args.includes('add'))).toBe(false)
    await source.shutdown(); await scope.shutdown(); await f.source.shutdown()
  })
  it('settles the helper and mutation lease after an admission command returned without a close receipt', async () => {
    const f = await fixture(true)
    let leaseHeld = false
    let admission = false
    const scope = createNativeWorktreeHelperScope({ runner: f.runner, assertCurrent() {}, assertMutationReady() {},
      withMutation: async (_cwd, work) => { leaseHeld = true; try { return await work() } finally { leaseHeld = false } } })
    const original = f.runner.run.getMockImplementation()!
    f.runner.run.mockImplementation(async (...params) => {
      const result = await original(...params)
      if (admission && params[0].startsWith('native-p4-git-') && params[1].args.includes('rev-parse')) delete result.closeReceipt
      return result
    })
    const source = createNativeP4GitSource({ git: f.git, runner: f.runner, assertCurrent() {}, assertTrusted() {}, assertMutationReady() {},
      worktreeLifecycle: { terminal: { kind: 'disabled' }, assertReady() {}, run: request => scope.run(request, {
        createBranch: vi.fn(async (_cwd, _name, hooks) => {
          admission = true
          await hooks!.beforeFirstWrite()
          throw new Error('unreachable')
        }), deleteBranch: vi.fn()
      }, async () => {}) } })
    const args = { ...await source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const, sideEffectsConfirmed: true as const, branch: 'topic', cwd: null }
    await expectLocallySettled(source, source.mutateWorktree!('createWorktree', args, 1, () => {}))
    expect(leaseHeld).toBe(false)
    expect(scope.actualPending).toBe(false)
    await source.shutdown(); await scope.shutdown()
    expect(f.runner.run.mock.calls.some(([, spec]) => spec.args.includes('add'))).toBe(false)
    await f.source.shutdown()
  })
  it('preserves a positively removed worktree when a later original lifecycle action fails', async () => {
    const f = await fixture(true)
    const target = join(f.cwd, '.pion-worktrees/topic')
    f.registerTarget(target, 'topic')
    const scope = createNativeWorktreeHelperScope({ runner: f.runner, assertCurrent() {}, assertMutationReady() {},
      withMutation: async (_cwd, work) => work() })
    const source = createNativeP4GitSource({ git: f.git, runner: f.runner, assertCurrent() {}, assertTrusted() {}, assertMutationReady() {},
      worktreeLifecycle: { terminal: { kind: 'disabled' }, assertReady() {}, run: request => scope.run(request, {
        createBranch: vi.fn(), deleteBranch: vi.fn(async () => {
          await runGit(f.cwd, ['worktree', 'remove', '--', target])
          throw new Error('post-remove lifecycle failed')
        })
      }, async () => {}) } })
    const args = { ...await source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const, sideEffectsConfirmed: true as const, branch: 'topic', cwd: target }
    await expect(source.mutateWorktree!('deleteWorktree', args, 1, () => {})).resolves.toMatchObject({ outcome: 'partial', worktree: 'removed', branchState: 'unknown' })
    expect(() => source.assertOfflineReads!()).not.toThrow()
    expect(scope.actualPending).toBe(false)
    await source.shutdown(); await scope.shutdown(); await f.source.shutdown()
  })
  it.each(['forged-receipt', 'lease-before-entry'] as const)('propagates unbranded worktree failures without publishing effects: %s', async kind => {
    const f = await fixture(true)
    const failure = Object.assign(new Error('unproven failure'), { closeReceipt: 'fs-and-child-stdio-closed', writeAttempted: false, worktreeRemoved: false })
    const scope = createNativeWorktreeHelperScope({ runner: f.runner, assertCurrent() {}, assertMutationReady() {},
      withMutation: async () => { throw failure } })
    const lifecycle: NativeWorktreeLifecyclePort = { terminal: { kind: 'disabled' }, assertReady() {},
      run: request => kind === 'forged-receipt' ? Promise.reject(failure) : scope.run(request, { createBranch: vi.fn(), deleteBranch: vi.fn() }, async () => {}) }
    const source = createNativeP4GitSource({ git: f.git, runner: f.runner, assertCurrent() {}, assertTrusted() {}, assertMutationReady() {}, worktreeLifecycle: lifecycle })
    const args = { ...await source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const, sideEffectsConfirmed: true as const, branch: 'topic', cwd: null }
    await expect(source.mutateWorktree!('createWorktree', args, 1, () => {})).rejects.toBe(failure)
    expect(() => source.assertOfflineReads!()).not.toThrow()
    expect(scope.actualPending).toBe(false)
    await source.shutdown(); await scope.shutdown(); await f.source.shutdown()
  })
  it('settles returned writes without a close receipt as a local failure', async () => {
    const f = await fixture(true)
    const args = { ...await f.source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const,
      sideEffectsConfirmed: true as const, paths: ['tracked'], message: null }
    const original = f.runner.run.getMockImplementation()!
    f.runner.run.mockImplementation(async (id, spec, emit) => {
      const result = await original(id, spec, emit)
      if (spec.args.includes('add')) return { ...result, closeReceipt: undefined }
      return result
    })
    await expectLocallySettled(f.source, f.source.mutate!('stage', args, () => {}))
    expect(f.source.mutationsAvailable!(f.cwd)).toBe(true)
    await f.source.shutdown()
  })
  it('rechecks original captured owner and readiness after asynchronous source checks', async () => {
    const f = await fixture(true)
    const args = { ...await f.source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const,
      sideEffectsConfirmed: true as const, paths: ['tracked'], message: null }
    let checks = 0
    const guard = vi.fn(() => { if (++checks >= 3) throw new Error('selection incarnation changed') })
    await expect(f.source.mutate!('stage', args, guard)).rejects.toThrow('selection incarnation changed')
    expect(f.runner.run.mock.calls.some(([, spec]) => spec.args.includes('add'))).toBe(false)
    await f.source.shutdown()
  })
  it('keeps proven mutation success when its follow-up service read fails', async () => {
    const f = await fixture(true)
    const args = { ...await f.source.captureSource(f.cwd), snapshotId: 's', confirmed: true as const,
      sideEffectsConfirmed: true as const, paths: ['tracked'], message: null }
    f.git.stagePaths.mockImplementationOnce(async root => {
      await runGitBuffer(root, ['add', '-A', '--', 'tracked'])
      throw new Error('follow-up source changed')
    })
    await expect(f.source.mutate!('stage', args, () => {})).resolves.toMatchObject({ outcome: 'completed-review-unavailable', refreshRequired: true })
    await f.source.shutdown()
  })
  it('is lazy and leaves unrelated ignored file bytes and directory contents out of the source', async () => {
    const f = await fixture()
    expect(f.runner.run).not.toHaveBeenCalled()
    const first = await f.source.captureSource(f.cwd)
    expect(await f.source.captureSource(f.cwd)).toEqual(first)
    await writeFile(join(f.cwd, 'ignored'), 'changed ignored contents')
    const changed = await f.source.captureSource(f.cwd)
    expect(changed.stamp).toBe(first.stamp)
    expect(changed.revision).toBe(first.revision)
    await mkdir(join(f.cwd, 'cache'))
    f.ignoredDirectory()
    const directory = await f.source.captureSource(f.cwd)
    await mkdir(join(f.cwd, 'cache/empty'))
    expect((await f.source.captureSource(f.cwd)).revision).toBe(directory.revision)
    await f.source.shutdown()
  })
  it('routes injected GitService reads through scoped no-fetch/no-lock runner without global env writes', async () => {
    const f = await fixture()
    const env = process.env.GIT_OPTIONAL_LOCKS
    await f.source.git.getStatus(f.cwd)
    await f.source.git.getDiff(f.cwd, 'tracked', 'unstaged')
    expect(process.env.GIT_OPTIONAL_LOCKS).toBe(env)
    for (const [, spec] of f.runner.run.mock.calls) {
      expect(spec.env).toMatchObject({ GIT_NO_LAZY_FETCH: '1', GIT_OPTIONAL_LOCKS: '0' })
      expect(spec.args).toContain('core.fsmonitor=false')
      expect(spec.args).toContain('--no-lazy-fetch')
      if (spec.args.includes('diff') || spec.args.includes('status')) {
        expect(spec.args).toContain('--ignore-submodules=all')
        expect(spec.args).toContain('filter.mock.clean=')
        expect(spec.args).toContain('filter.mock.process=')
        expect(spec.args).toContain('filter.mock.required=false')
      }
      if (spec.args.includes('diff')) {
        expect(spec.args.indexOf('--no-ext-diff')).toBeLessThan(spec.args.indexOf('--'))
        expect(spec.args.indexOf('--no-textconv')).toBeLessThan(spec.args.indexOf('--'))
      }
    }
    const snapshot = await f.source.historySnapshot!(f.cwd)
    expect(f.runner.run.mock.calls.some(([, spec]) => spec.args.includes('log'))).toBe(false)
    const history = await f.source.git.getCommitTree(f.cwd)
    expect(snapshot.revision).toBe(history.revision)
    expect(history.root).toBe(f.cwd)
    expect(history.commits).toEqual([{ hash: 'a'.repeat(40), parents: [], subject: 'fixture commit',
      author: 'Fixture', authoredAt: '2026-01-01T00:00:00+00:00' }])
    const input = f.runner.run.mock.calls.find(([, spec]) => spec.args.includes('log'))![1]
    expect(input.input).toBe('a'.repeat(40) + '\n')
    expect(input.args.slice(input.args.indexOf('log'))).toEqual([
      'log', '--no-color', '--no-decorate', '--no-notes', '--no-show-signature', '--no-patch', '--topo-order', '-z',
      '--format=%H%x00%P%x00%s%x00%an%x00%aI', `--max-count=${GIT_COMMIT_TREE_PAGE_SIZE + 1}`, '--skip=0', '--stdin'
    ])
    await f.source.shutdown()
  })
  it('rejects unapproved history argv and stdin before executing a runner', async () => {
    const f = await fixture()
    f.git.getCommitTree.mockImplementationOnce(async root => {
      await runGit(root, ['--no-lazy-fetch', 'log', '--all'], { input: '--all\n' })
      throw new Error('must not reach unscoped execution')
    })
    await expect(f.source.git.getCommitTree(f.cwd)).rejects.toThrow('Unsupported offline Git command')
    expect(f.runner.run).not.toHaveBeenCalled()
    await f.source.shutdown()
  })
  it('rejects helper root redirection before reading the other worktree', async () => {
    const f = await fixture()
    f.git.getCommitTree.mockImplementationOnce(async root => {
      await runGit(join(root, 'other'), ['--no-lazy-fetch', 'rev-parse', '--show-toplevel'])
      throw new Error('must not read the other root')
    })
    await expect(f.source.git.getCommitTree(f.cwd)).rejects.toThrow('changed the requested root')
    expect(f.runner.run).not.toHaveBeenCalled()
    await f.source.shutdown()
  })
  it('propagates metadata close failure without quarantining the source', async () => {
    const f = await fixture()
    const close = vi.fn()
    const handle = { close } as unknown as FileHandle
    f.git.getCommitTree.mockRejectedValueOnce(new Error('source recheck', { cause: new GitMetadataCloseUnknown(handle, new Error('close unknown')) }))
    await expectLocallySettled(f.source, f.source.git.getCommitTree(f.cwd))
    expect(() => f.source.assertOfflineReads!()).not.toThrow()
    await f.source.shutdown()
    expect(close).not.toHaveBeenCalled()
  })
  it('requires strict successful registration with no guessed fallback', async () => {
    const f = await fixture()
    expect(await f.source.listWorktrees(f.cwd)).toEqual([{ cwd: f.cwd, name: 'main', gitBranch: 'main', isMain: true }])
    f.invalidRegistry()
    await expect(f.source.listWorktrees(f.cwd)).rejects.toThrow('Malformed')
    await f.source.shutdown()
  })
  it('maps Git for Windows drive and UNC paths, keeping the selected HEAD and slash-separated ref', async () => {
    const f = await fixture(true)
    const root = 'C:\\Repo One', linked = '\\\\server\\share\\工作树'
    const registration = `worktree C:/Repo One\0HEAD ${'a'.repeat(40)}\0branch refs/heads/main\0\0`
      + `worktree //server/share/工作树\0HEAD ${'b'.repeat(40)}\0branch refs/heads/topic/new\0\0`
    f.runner.run.mockImplementation(async (_id, spec, emit) => {
      expect(spec.args.slice(-4)).toEqual(['worktree', 'list', '--porcelain', '-z'])
      emit({ stream: 'stdout', text: registration })
      return { exitCode: 0, durationMs: 1, cancelled: false, timedOut: false,
        closeReceipt: { version: 1, boundary: 'child-and-stdio-closed' } }
    })
    vi.resetModules()
    vi.doMock('node:path', () => ({ ...win32, default: win32 }))
    try {
      const { createNativeP4GitSource } = await import('../../../../src/host/native/business/git-source')
      const run = vi.fn<NativeWorktreeLifecyclePort['run']>().mockRejectedValue(new Error('stop before write'))
      const source = createNativeP4GitSource({ git: f.git, runner: f.runner, assertCurrent() {}, assertTrusted() {}, assertMutationReady() {},
        worktreeLifecycle: { terminal: { kind: 'disabled' }, assertReady() {}, run } })
      await expect(source.listWorktrees(linked)).resolves.toEqual([
        { cwd: root, name: 'main', gitBranch: 'main', isMain: true },
        { cwd: linked, name: 'topic/new', gitBranch: 'topic/new', isMain: false }
      ])
      await expect(source.listWorktrees('C:\\Repo One\\sub')).rejects.toThrow('registration missing')
      const args = { root: linked, snapshotId: 's', stamp: 't', revision: 'r', confirmed: true, sideEffectsConfirmed: true, cwd: null, branch: 'next' } as const
      await expect(source.mutateWorktree!('createWorktree', args, 1, () => {})).rejects.toThrow('stop before write')
      expect(run).toHaveBeenCalledWith(expect.objectContaining({ mainRoot: root, expectedHead: 'b'.repeat(40) }))
      await source.shutdown()
    } finally {
      vi.doUnmock('node:path')
      vi.resetModules()
      await f.source.shutdown()
    }
  })
  it('settles missing close receipts without a synthetic shutdown slot', async () => {
    const f = await fixture()
    f.loseReceipt()
    await expectLocallySettled(f.source, f.source.listWorktrees(f.cwd))
    expect(() => f.source.assertOfflineReads!()).not.toThrow()
    await f.source.shutdown()
  })
  it('rejects publication after owner retirement while waiting for actual runner completion', async () => {
    const f = await fixture()
    let finish!: () => void
    const original = f.runner.run.getMockImplementation()!
    f.runner.run.mockImplementationOnce(async (...args) => {
      await new Promise<void>(resolve => { finish = resolve })
      return original(...args)
    })
    const call = f.source.listWorktrees(f.cwd)
    await Promise.resolve()
    f.source.retire()
    let drained = false
    const closing = f.source.shutdown().then(() => { drained = true })
    await Promise.resolve()
    expect(drained).toBe(false)
    finish()
    await expect(call).rejects.toThrow('retired')
    await closing
    expect(drained).toBe(true)
  })
})
