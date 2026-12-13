import { join, resolve } from 'node:path'
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'

describe('branch deletion isolated mock fixtures', () => {
  const git = vi.fn()
  let deleteWorktreeBranch: typeof import('../../../src/main/git/branch-delete').deleteWorktreeBranch
  let prepareWorktreeBranchDeletion: typeof import('../../../src/main/git/branch-delete').prepareWorktreeBranchDeletion
  let parseDeletionWorktrees: typeof import('../../../src/main/git/branch-delete').parseDeletionWorktrees
  const root = resolve('/pion-tests/project')
  const target = resolve('/pion-tests/branches/space and text')
  const sha = 'a'.repeat(40)
  const record = (path: string, branch: string) => `worktree ${path}\0HEAD ${sha}\0branch refs/heads/${branch}\0\0`

  beforeAll(async () => {
    vi.resetModules()
    vi.doMock('../../../src/main/git', async importOriginal => ({
      ...await importOriginal<typeof import('../../../src/main/git')>(), runGit: git
    }))
    ;({ deleteWorktreeBranch, prepareWorktreeBranchDeletion, parseDeletionWorktrees } = await import('../../../src/main/git/branch-delete'))
  })
  afterAll(() => { vi.doUnmock('../../../src/main/git'); vi.resetModules() })
  beforeEach(() => { git.mockReset(); git.mockResolvedValue('') })

  it('prepares without Git reads or writes, then delegates to non-force Git commands', async () => {
    const idle = vi.fn()
    const commit = await prepareWorktreeBranchDeletion(root, target, 'feature', idle)
    expect(git).not.toHaveBeenCalled()
    await expect(commit()).resolves.toEqual({ worktreeRemoved: true, branchDeleted: true })
    expect(git.mock.calls.map(([cwd, args]) => [cwd, args])).toEqual([
      [root, ['worktree', 'remove', '--', target]], [root, ['branch', '-d', '--', 'feature']]
    ])
    expect(idle).toHaveBeenLastCalledWith('removed')
    await expect(commit()).rejects.toThrow('已经尝试')
    expect(git).toHaveBeenCalledTimes(2)
    expect(git.mock.calls.every(([, , options]) => options.timeout === undefined)).toBe(true)
  })
  it.each(['dirty worktree', 'locked worktree', 'main worktree'])('preserves Git own %s refusal without running branch -d', async message => {
    git.mockRejectedValueOnce(new Error(message))
    await expect(deleteWorktreeBranch(root, target, 'feature', () => {})).rejects.toThrow(message)
    expect(git).toHaveBeenCalledTimes(1)
    // A finished failure releases this invocation; the next explicit request runs.
    await expect(deleteWorktreeBranch(root, target, 'feature', () => {})).resolves.toMatchObject({ branchDeleted: true })
  })
  it('keeps removal as a fact when non-force branch deletion rejects', async () => {
    git.mockResolvedValueOnce('').mockRejectedValueOnce(new Error('not fully merged'))
    await expect(deleteWorktreeBranch(root, target, 'feature', () => {})).resolves.toMatchObject({
      worktreeRemoved: true, branchDeleted: false, warning: expect.any(String)
    })
    expect(git.mock.calls.every(([, args]) => !args.includes('--force') && !args.includes('-D'))).toBe(true)
  })
  it('holds the original command until it settles', async () => {
    let finish!: () => void
    git.mockImplementationOnce(() => new Promise<void>(resolve => { finish = resolve }))
    let settled = false
    const call = deleteWorktreeBranch(root, target, 'feature', () => {}).then(result => { settled = true; return result })
    await vi.waitFor(() => expect(git).toHaveBeenCalledTimes(1))
    expect(settled).toBe(false)
    finish()
    await expect(call).resolves.toMatchObject({ branchDeleted: true })
  })
  it('rechecks the actual caller lane before each write and keeps partial facts if the second admission rejects', async () => {
    let checks = 0
    const idle = () => { if (++checks === 3) throw new Error('actual lane conflict') }
    await expect(deleteWorktreeBranch(root, target, 'feature', idle)).resolves.toMatchObject({ worktreeRemoved: true, branchDeleted: false })
    expect(git).toHaveBeenCalledTimes(1)
  })
  const historicalId = '12345678-1234-1234-1234-123456789abc'
  it.each([
    [join(root, '.pion-workflow-worktrees', historicalId, 'implementer'), 'feature'],
    [join(target, 'workflow-worktrees', historicalId, 'implementer'), 'feature'],
    [target, 'pion/12345678/candidate']
  ])('retains historical workflow worktree %s at branch %s', async (cwd, name) => {
    await expect(deleteWorktreeBranch(root, cwd, name, () => {})).rejects.toThrow('历史工作流')
    expect(git).not.toHaveBeenCalled()
  })
  describe('NUL worktree parser compatibility', () => {
    it('preserves literal LF and spaces in paths', () => {
      const newline = resolve('/pion-tests/branches/space and\nnewline')
      expect(parseDeletionWorktrees(record(root, 'main') + record(newline, 'feature')).map(item => item.path)).toEqual([root, newline])
    })
    it.each(['', 'worktree /x\nHEAD abc\n', `worktree /x\0HEAD ${sha}\0`, `worktree /x\0HEAD bad\0\0`,
      `worktree /x\0HEAD ${sha}\0HEAD ${sha}\0\0`, `worktree /x\0HEAD ${sha}\0unknown\0\0`])('rejects malformed record %j', output => {
      expect(() => parseDeletionWorktrees(output)).toThrow()
    })
  })
})
