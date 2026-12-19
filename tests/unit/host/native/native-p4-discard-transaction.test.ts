import { mkdtemp, writeFile, mkdir, rm, symlink, readFile, realpath } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { GitService } from '../../../../src/main/git-service'
import type { CommandChunk, CommandSpec } from '../../../../src/main/command-runner'
import { createNativeP4GitSource } from '../../../../src/host/native/business/git-source'

const dirs: string[] = []
afterEach(async () => {
  vi.unstubAllGlobals(); vi.unstubAllEnvs()
  await Promise.all(dirs.splice(0).map(d => rm(d, { recursive: true, force: true })))
})
async function fixture(path = 'file') {
  const cwd = await realpath(await mkdtemp(join(tmpdir(), 'pion-native-discard-')))
  dirs.push(cwd)
  await mkdir(join(cwd, '.git')); await writeFile(join(cwd, '.git', 'index'), 'index')
  const git = {
    getStatus: vi.fn(), getDiff: vi.fn(), getCommitTree: vi.fn(), stagePaths: vi.fn(), unstagePaths: vi.fn(), commit: vi.fn(),
    discardPaths: vi.fn(async (root: string, _snapshot: string, paths: string[], tx?: Parameters<GitService['discardPaths']>[3]) => {
      if (!tx) throw new Error('Expected native transaction')
      await tx.guard(); await tx.unlinkUntracked(root, paths[0])
      // A later status failure preserves the exact completed unlink receipt.
      throw new Error('follow-up review unavailable')
    })
  }
  const runner = { run: vi.fn(async (_id: string, spec: CommandSpec, emit: (chunk: CommandChunk) => void) => {
    const command = spec.args.find(a => ['config', 'rev-parse', 'worktree', 'status', 'ls-files', 'for-each-ref'].includes(a))
    let text = ''
    if (command === 'rev-parse') text = spec.args.includes('--git-path') ? `${cwd}/.git/index\n`
      : spec.args.includes('--absolute-git-dir') ? `${cwd}/.git\n` : `${cwd}\n`
    else if (command === 'worktree') text = `worktree ${cwd}\0HEAD ${'a'.repeat(40)}\0branch refs/heads/main\0\0`
    else if (command === 'ls-files' && !spec.args.includes('--stage') && !spec.args.includes('--ignored')) text = `${path}\0`
    emit({ stream: 'stdout', text })
    return { exitCode: 0, durationMs: 0, cancelled: false, timedOut: false,
      closeReceipt: { version: 1 as const, boundary: 'child-and-stdio-closed' as const } }
  }) }
  const source = createNativeP4GitSource({ git, runner, gitFsHelper: process.env.PION_GIT_FS_HELPER,
    assertCurrent() {}, assertTrusted() {}, assertMutationReady() {} })
  return { cwd, git, source, path, async args() { return { ...await source.captureSource(cwd), snapshotId: 's', paths: [path],
    message: null, confirmed: true as const, sideEffectsConfirmed: true as const } } }
}
describe('native untracked discard actual FS transaction, mock Git runner', () => {
  it.runIf(process.platform === 'linux' || process.env.PION_GIT_FS_HELPER)('awaits unlink and preserves completed effect after follow-up rejection', async () => {
    if (process.platform === 'linux' && process.env.PION_GIT_FS_HELPER) vi.stubGlobal('process', Object.create(process, { platform: { value: 'win32' } }))
    const f = await fixture(); await writeFile(join(f.cwd, f.path), 'contents')
    const args = await f.args()
    await expect(f.source.mutate!('discard', args, () => {})).resolves.toMatchObject({ operation: 'discard',
      outcome: 'completed-review-unavailable', paths: ['file'], effect: 'unlinked', refreshRequired: true })
    await expect(readFile(join(f.cwd, f.path))).rejects.toMatchObject({ code: 'ENOENT' })
    await f.source.shutdown()
  })
  it('keeps untracked files when handle-relative unlink is unavailable', async () => {
    vi.stubEnv('PION_GIT_FS_HELPER', undefined)
    const f = await fixture()
    await writeFile(join(f.cwd, f.path), 'contents')
    const args = await f.args()
    if (process.platform === 'linux') vi.stubGlobal('process', Object.create(process, { platform: { value: 'win32' } }))
    await expect(f.source.mutate!('discard', args, () => {})).rejects.toThrow('handle-relative filesystem helper unavailable')
    expect(await readFile(join(f.cwd, f.path), 'utf8')).toBe('contents')
    await f.source.shutdown()
  })
  it('refuses symlink ancestors without reading or deleting the outside target', async () => {
    const f = await fixture('linked/file')
    const outside = await realpath(await mkdtemp(join(tmpdir(), 'pion-native-discard-outside-'))); dirs.push(outside)
    await writeFile(join(outside, 'file'), 'outside'); await symlink(outside, join(f.cwd, 'linked'), 'junction')
    await expect(f.source.mutate!('discard', await f.args(), () => {})).rejects.toThrow('symlink ancestor')
    expect(await readFile(join(outside, 'file'), 'utf8')).toBe('outside')
    expect(f.git.discardPaths).not.toHaveBeenCalled(); await f.source.shutdown()
  })
  it('refuses directory selections before invoking the legacy service', async () => {
    const f = await fixture(); await mkdir(join(f.cwd, f.path))
    const args = await f.args()
    await expect(f.source.mutate!('discard', args, () => {})).rejects.toThrow('ordinary file')
    expect(f.git.discardPaths).not.toHaveBeenCalled(); await f.source.shutdown()
  })
})
