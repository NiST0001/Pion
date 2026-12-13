import { describe, expect, it, vi } from 'vitest'
import { GitService } from '../../../../src/main/git-service'
import { withReadonlyGitRunner } from '../../../../src/main/git/process'
import type { GitWorkspaceSnapshot } from '../../../../src/shared/types'

// Pure service admission test: no Git executable, filesystem, SDK or auth.
describe('GitService optional native pre-mutation guard', () => {
  for (const operation of ['stage', 'unstage', 'commit'] as const) {
    it(`rechecks captured native owner immediately before ${operation} dispatch`, async () => {
      const service = new GitService()
      const snapshot: GitWorkspaceSnapshot = { root: '/isolated/project', snapshotId: 'snapshot', head: 'abc', branch: 'main',
        ahead: 0, behind: 0, operation: 'none', capturedAt: 1, stagedCount: 1, unstagedCount: 1, conflictCount: 0,
        files: [{ path: 'a.ts', kind: 'modified', indexCode: 'M', worktreeCode: 'M', staged: true, unstaged: true, conflicted: false, binary: false }] }
      const internals = service as unknown as {
        targetSnapshot(cwd: string, id: string, paths: string[]): Promise<GitWorkspaceSnapshot>
        statusCache: Map<string, GitWorkspaceSnapshot>
        snapshotObjects: WeakMap<GitWorkspaceSnapshot, { index: Buffer }>
      }
      vi.spyOn(internals, 'targetSnapshot').mockResolvedValue(snapshot)
      internals.statusCache.set(snapshot.root, snapshot)
      internals.snapshotObjects.set(snapshot, { index: Buffer.from('index') })
      const runner = vi.fn(async (_cwd: string, args: string[]) => {
        if (args[0] === 'ls-files') return Buffer.from('index')
        if (args[0] === 'rev-parse') return Buffer.from(args[1] === '--show-toplevel' ? snapshot.root : 'abc')
        throw new Error('unexpected mutation')
      })
      const guard = vi.fn(async () => { throw new Error('captured owner retired') })
      const call = () => operation === 'stage' ? service.stagePaths(snapshot.root, snapshot.snapshotId, ['a.ts'], guard)
        : operation === 'unstage' ? service.unstagePaths(snapshot.root, snapshot.snapshotId, ['a.ts'], guard)
          : service.commit(snapshot.root, snapshot.snapshotId, 'message', guard)
      await expect(withReadonlyGitRunner(runner, call)).rejects.toThrow('captured owner retired')
      expect(guard).toHaveBeenCalledTimes(1)
      expect(runner.mock.calls.map(([, args]) => args[0])).toEqual(operation === 'commit'
        ? ['rev-parse', 'rev-parse', 'ls-files'] : [])
      await service.shutdown()
    })
  }
})
