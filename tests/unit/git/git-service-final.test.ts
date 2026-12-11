import { beforeEach, describe, expect, it, vi } from 'vitest'
import { access, lstat, readlink } from 'node:fs/promises'
import { GitService } from '../../../src/main/git-service'
import { runGitBuffer, runGitText } from '../../../src/main/git/process'
import type { GitWorkspaceSnapshot } from '../../../src/shared/operations'

vi.mock('../../../src/main/git/process', () => ({ runGitBuffer: vi.fn(), runGitText: vi.fn() }))
vi.mock('node:fs/promises', () => ({ access: vi.fn(), lstat: vi.fn(), readlink: vi.fn(), rm: vi.fn() }))

const root = '/mock-repo'
const status = ['# branch.oid abc', '# branch.head main',
  '1 MM N... 100644 100644 100644 abc abc target',
  '1 .M N... 100644 100644 100644 abc abc unrelated', ''].join('\0')
let head: string
let index: string
let content: string
let unrelatedFailed: boolean
let revision: number

beforeEach(() => {
  vi.resetAllMocks()
  head = 'abc'
  index = '100644 staged-object 0\ttarget\0'
  content = 'shown-content'
  unrelatedFailed = false
  revision = 1
  vi.mocked(access).mockRejectedValue(Object.assign(new Error('missing'), { code: 'ENOENT' }))
  vi.mocked(lstat).mockImplementation(async path => {
    if (String(path).endsWith('/unrelated') && unrelatedFailed) throw new Error('unrelated unreadable')
    return { mode: 0o120777, size: 1, dev: 1, ino: 1, mtimeMs: revision, ctimeMs: revision,
      isSymbolicLink: () => true } as Awaited<ReturnType<typeof lstat>>
  })
  vi.mocked(readlink).mockImplementation(async path => String(path).endsWith('/target') ? content : 'other')
  vi.mocked(runGitText).mockImplementation(async (_cwd, args) => {
    if (args.includes('--show-toplevel')) return root
    if (args.includes('--git-path')) return `/mock-git/${args.at(-1)}`
    if (args[0] === 'commit') { head = 'new-commit'; return 'commit succeeded' }
    if (args[0] === 'rev-parse') return head
    throw new Error(`unexpected text command: ${args.join(' ')}`)
  })
  vi.mocked(runGitBuffer).mockImplementation(async (_cwd, args) => {
    if (args[0] === 'status') return Buffer.from(status)
    if (args[0] === 'ls-files') return Buffer.from(index)
    return Buffer.alloc(0)
  })
})

async function shown(service: GitService) {
  return service.getStatus(root)
}
function failRefresh(service: GitService) {
  return vi.spyOn(service as unknown as { getStatusInternal(cwd: string): Promise<GitWorkspaceSnapshot> },
    'getStatusInternal').mockRejectedValue(new Error('display unavailable'))
}

describe('discard and commit displayed objects (all Git and filesystem operations mocked)', () => {
  it('discards only selected content despite unreadable unrelated unstaged files and failed display', async () => {
    const service = new GitService()
    const snapshot = await shown(service)
    unrelatedFailed = true
    revision++ // Metadata changes alone leave the displayed bytes valid.
    vi.mocked(lstat).mockClear()
    vi.mocked(runGitBuffer).mockClear()
    const refresh = failRefresh(service)
    const guard = vi.fn().mockResolvedValue(undefined)
    await expect(service.discardPaths(root, snapshot.snapshotId, ['target'], {
      guard, unlinkUntracked: vi.fn()
    })).resolves.toMatchObject({ root })
    expect(guard).toHaveBeenCalledOnce()
    expect(refresh).toHaveBeenCalledOnce()
    expect(vi.mocked(lstat).mock.calls.map(([path]) => path)).toEqual([`${root}/target`])
    expect(vi.mocked(runGitBuffer).mock.calls.map(([, args]) => args)).toEqual([
      ['status', '--porcelain=v2', '-z', '--branch', '--untracked-files=all', '--', 'target'],
      ['restore', '--worktree', '--', 'target']
    ])
  })

  it('discards from the displayed file diff without a repository status snapshot', async () => {
    const service = new GitService()
    const diff = await service.getDiff(root, 'target', 'unstaged')
    unrelatedFailed = true
    vi.mocked(lstat).mockClear()
    failRefresh(service)
    await expect(service.discardPaths(root, diff.snapshotId, ['target'])).resolves.toMatchObject({ root })
    expect(vi.mocked(lstat).mock.calls.map(([path]) => path)).toEqual([`${root}/target`])
    expect(vi.mocked(runGitBuffer).mock.calls.some(([, args]) => args[0] === 'restore')).toBe(true)
  })

  it('rejects changed selected bytes before any discard', async () => {
    const service = new GitService()
    const snapshot = await shown(service)
    content = 'changed-content'
    revision++
    vi.mocked(runGitBuffer).mockClear()
    await expect(service.discardPaths(root, snapshot.snapshotId, ['target'])).rejects.toThrow('所选文件内容已变化')
    expect(vi.mocked(runGitBuffer).mock.calls.some(([, args]) => args[0] === 'restore')).toBe(false)
  })

  it.each(['HEAD', 'index'])('rejects changed %s objects before commit', async changed => {
    const service = new GitService()
    const snapshot = await shown(service)
    if (changed === 'HEAD') head = 'different-head'
    else index = '100644 other-object 0\ttarget\0'
    await expect(service.commit(root, snapshot.snapshotId, 'message')).rejects.toThrow('HEAD 或暂存区已变化')
    expect(vi.mocked(runGitText).mock.calls.some(([, args]) => args[0] === 'commit')).toBe(false)
  })

  it('commits captured HEAD/index without reading any unstaged content, preserving success after display failure', async () => {
    const service = new GitService()
    const snapshot = await shown(service)
    unrelatedFailed = true
    content = 'uncommitted-new-content'
    revision++
    vi.mocked(lstat).mockClear()
    vi.mocked(runGitBuffer).mockClear()
    const refresh = failRefresh(service)
    const guard = vi.fn().mockResolvedValue(undefined)
    await expect(service.commit(root, snapshot.snapshotId, ' message ', guard)).resolves.toMatchObject({
      commit: 'new-commit', summary: 'commit succeeded', snapshot: { root }
    })
    expect(guard).toHaveBeenCalledOnce()
    expect(refresh).toHaveBeenCalledOnce()
    expect(lstat).not.toHaveBeenCalled()
    expect(vi.mocked(runGitBuffer).mock.calls.map(([, args]) => args)).toEqual([['ls-files', '--stage', '-z']])
    expect(vi.mocked(runGitText).mock.calls.find(([, args]) => args[0] === 'commit')?.[1]).toEqual(['commit', '--file=-'])
  })

  it('keeps commit success when its post-write hash read also fails', async () => {
    const service = new GitService()
    const snapshot = await shown(service)
    const original = vi.mocked(runGitText).getMockImplementation()!
    vi.mocked(runGitText).mockImplementation(async (cwd, args, options) => {
      if (args[0] === 'rev-parse' && args[1] === 'HEAD') throw new Error('hash read unavailable')
      return original(cwd, args, options)
    })
    failRefresh(service)
    await expect(service.commit(root, snapshot.snapshotId, 'message')).resolves.toMatchObject({
      commit: '', summary: 'commit succeeded'
    })
  })
})
