import { beforeEach, describe, expect, it, vi } from 'vitest'
import { GitService } from '../../../src/main/git-service'
import { runGitBuffer, runGitText } from '../../../src/main/git/process'
import type { GitWorkspaceSnapshot } from '../../../src/shared/operations'

vi.mock('../../../src/main/git/process', () => ({ runGitBuffer: vi.fn(), runGitText: vi.fn() }))
vi.mock('node:fs/promises', () => ({
  lstat: vi.fn(async () => ({ mode: 0o120777, isSymbolicLink: () => true })),
  readlink: vi.fn(async () => 'mock-target')
}))

const root = '/isolated-repository'
const patch = 'diff --git a/file.txt b/file.txt\n--- a/file.txt\n+++ b/file.txt\n@@ -1 +1 @@\n-old\n+new\n'
const status = ['# branch.oid abc', '# branch.head main', '1 MM N... 100644 100644 100644 abc abc file.txt', ''].join('\0')
function display(service: GitService) {
  return vi.spyOn(service as unknown as { getStatusInternal(cwd: string): Promise<GitWorkspaceSnapshot> }, 'getStatusInternal')
}

beforeEach(() => {
  vi.resetAllMocks()
  vi.mocked(runGitText).mockResolvedValue(root)
  vi.mocked(runGitBuffer).mockImplementation(async (_cwd, args) => {
    if (args[0] === 'status') return Buffer.from(status)
    if (args[0] === 'diff') return Buffer.from(args.includes('-R')
      ? patch.replace('-old\n+new', '-new\n+old') : patch)
    return Buffer.alloc(0)
  })
})

describe('Git target mutations (mock Git only)', () => {
  it.each(['stagePaths', 'unstagePaths'] as const)('%s uses explicit paths despite stale repository revision and failed refresh', async method => {
    const service = new GitService()
    const refresh = display(service).mockRejectedValue(new Error('unrelated file unreadable'))
    const guard = vi.fn().mockResolvedValue(undefined)
    await expect(service[method](root, 'old-repository-revision', ['file.txt'], guard)).resolves.toMatchObject({ root })
    expect(guard).toHaveBeenCalledOnce()
    expect(refresh).toHaveBeenCalledOnce()
    expect(vi.mocked(runGitBuffer).mock.calls[0][1]).toEqual([
      'status', '--porcelain=v2', '-z', '--branch', '--untracked-files=all', '--', 'file.txt'
    ])
    expect(vi.mocked(runGitBuffer).mock.calls[1][1]).toEqual(method === 'stagePaths'
      ? ['add', '-A', '--', 'file.txt'] : ['restore', '--staged', '--', 'file.txt'])
  })

  it.each(['stage', 'unstage', 'discard'] as const)('%s selection uses the displayed target patch, independent of repository revision', async action => {
    const service = new GitService()
    const refresh = display(service)
    const diff = await service.getDiff(root, 'file.txt', action === 'unstage' ? 'staged' : 'unstaged')
    refresh.mockRejectedValue(new Error('post-write display failed'))
    await expect(service.applySelection({ cwd: root, snapshotId: diff.snapshotId, path: 'file.txt',
      action, hunkId: diff.hunks[0].id })).resolves.toMatchObject({ root })
    expect(refresh).toHaveBeenCalledTimes(1)
    expect(vi.mocked(runGitBuffer).mock.calls.filter(([, args]) => args[0] === 'apply')).toHaveLength(2)
    expect(vi.mocked(runGitBuffer).mock.calls.some(([, args]) => args[0] === 'ls-files')).toBe(false)
  })

  it('rejects changed target patch without applying positional IDs to different content', async () => {
    const service = new GitService()
    display(service).mockRejectedValue(new Error('unrelated file unreadable'))
    const diff = await service.getDiff(root, 'file.txt', 'unstaged')
    vi.mocked(runGitBuffer).mockImplementation(async (_cwd, args) => Buffer.from(args[0] === 'status'
      ? status : patch.replace('+new', '+different')))
    await expect(service.applySelection({ cwd: root, snapshotId: diff.snapshotId, path: 'file.txt',
      action: 'stage', hunkId: diff.hunks[0].id })).rejects.toThrow('所选文件差异已变化')
    expect(vi.mocked(runGitBuffer).mock.calls.some(([, args]) => args[0] === 'apply')).toBe(false)
  })

  it('gives a changed target patch new IDs even without a whole-repository refresh', async () => {
    const service = new GitService()
    const first = await service.getDiff(root, 'file.txt', 'unstaged')
    vi.mocked(runGitBuffer).mockImplementation(async (_cwd, args) => Buffer.from(args[0] === 'status'
      ? status : patch.replace('+new', '+different')))
    const second = await service.getDiff(root, 'file.txt', 'unstaged')
    expect(second.snapshotId).not.toBe(first.snapshotId)
    await expect(service.applySelection({ cwd: root, snapshotId: first.snapshotId, path: 'file.txt',
      action: 'stage', hunkId: first.hunks[0].id })).rejects.toThrow('所选文件差异已变化')
    expect(vi.mocked(runGitBuffer).mock.calls.some(([, args]) => args[0] === 'apply')).toBe(false)
  })

  it('keeps the actual Git operation pending through shutdown', async () => {
    const service = new GitService()
    display(service).mockRejectedValue(new Error('refresh failed'))
    let finish!: (value: Buffer) => void
    vi.mocked(runGitBuffer).mockImplementation(async (_cwd, args) => args[0] === 'status'
      ? Buffer.from(status) : new Promise<Buffer>(resolve => { finish = resolve }))
    const write = service.stagePaths(root, 'old', ['file.txt'])
    await vi.waitFor(() => expect(finish).toBeTypeOf('function'))
    let closed = false
    const shutdown = service.shutdown().then(() => { closed = true })
    await Promise.resolve()
    expect(closed).toBe(false)
    finish(Buffer.alloc(0))
    await write
    await shutdown
    expect(closed).toBe(true)
  })
})
