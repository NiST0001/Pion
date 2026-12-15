import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, it, vi } from 'vitest'
import { ProjectStore } from '../../../../src/main/projects'
import type { ProjectWorktreeRegistry } from '../../../../src/main/git'
import { createNativeP4Destinations } from '../../../../src/host/native/business/destinations'
import { readCatalogWorktrees } from '../../../../src/host/native/conversation/workspace'
import { withReadonlyGitRunner } from '../../../../src/main/git/process'

const registry = 'worktree /project\0branch refs/heads/main\0\0worktree /external/topic\0branch refs/heads/topic\0\0'

describe('catalog Git facts', () => {
  it('uses the registry once, without root or environment preflight', async () => {
    const runner = vi.fn(async (_cwd: string, _args: string[]) => Buffer.from(registry))
    const result = await withReadonlyGitRunner(runner, () => readCatalogWorktrees('/external/topic', () => {}))
    expect(result).toMatchObject({ projectCwd: '/project', cwd: '/external/topic' })
    expect(runner).toHaveBeenCalledTimes(1)
    expect(runner.mock.calls[0]?.slice(0, 2)).toEqual(['/external/topic', ['worktree', 'list', '--porcelain', '-z']])
  })

  it('omits obsolete worktree paths after an external move, including a missing locked checkout', async () => {
    const output = registry.slice(0, -1) + 'prunable gitdir file points to non-existent location\0\0'
      + 'worktree /old/.pion-worktrees/missing\0branch refs/heads/missing\0locked unavailable\0\0'
      + 'worktree /other\0branch refs/heads/current\0\0'
    const result = await readCatalogWorktrees('/project', () => {}, { output })
    expect(result?.worktrees.map(row => row.cwd)).toEqual(['/project', '/other'])
  })

  it('keeps subdirectories standalone and ordinary failures local', async () => {
    const runner = vi.fn(async () => Buffer.from(registry))
    expect(await withReadonlyGitRunner(runner, () => readCatalogWorktrees('/project/src', () => {}))).toBeNull()
    const failure = new Error('Git read failed')
    await expect(withReadonlyGitRunner(async () => { throw failure }, () => readCatalogWorktrees('/project', () => {}))).rejects.toBe(failure)
    await expect(withReadonlyGitRunner(async () => { throw new Error('fatal: not a git repository (or any of the parent directories): .git') }, () => readCatalogWorktrees('/ordinary', () => {}))).resolves.toBeNull()
  })

  it('reuses grouping facts in one catalog snapshot and reads again on refresh', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'pion-grouping-facts-'))
    const store = new ProjectStore(directory)
    try {
      await writeFile(join(directory, 'projects.json'), JSON.stringify({ projects: [
        { cwd: '/project', name: 'Project', addedAt: 1, lastUsedAt: 2 }
      ] }))
      let output = registry
      const runner = vi.fn(async () => Buffer.from(output))
      const snapshot = () => withReadonlyGitRunner(runner, async () => {
        const facts = new Map<string, ProjectWorktreeRegistry>()
        const projects = await store.listGrouped((cwd, value) => facts.set(cwd, value))
        return Promise.all(projects.map(({ cwd }) => readCatalogWorktrees(cwd, () => {}, facts.get(cwd))))
      })
      expect((await snapshot())[0]?.worktrees).toHaveLength(2)
      expect(runner).toHaveBeenCalledTimes(1)
      output = 'worktree /project\0branch refs/heads/updated\0\0'
      expect((await snapshot())[0]?.worktrees).toEqual([
        expect.objectContaining({ cwd: '/project', gitBranch: 'updated' })
      ])
      expect(runner).toHaveBeenCalledTimes(2)
    } finally {
      await store.shutdown()
      await rm(directory, { recursive: true, force: true })
    }
  })

  it('shares destination membership, skips unrelated Git probes and retires captures on mutation', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'pion-destinations-'))
    const projects = new ProjectStore(directory)
    try {
      await projects.touch('/first')
      await projects.touch('/second')
      const capture = vi.spyOn(projects, 'captureNativeProjects')
      const listWorktrees = vi.fn(async (cwd: string) => {
        if (cwd === '/second') throw new Error('offline')
        return [{ name: 'topic', cwd: '/external/topic', isMain: false }]
      })
      const destinations = createNativeP4Destinations({ projects, listWorktrees })
      const guard = () => {}
      const direct = await destinations.capture('/second', guard)
      expect(listWorktrees).not.toHaveBeenCalled()
      const branch = await destinations.capture('/external/topic', guard)
      expect(listWorktrees).toHaveBeenCalledExactlyOnceWith('/first')
      capture.mockClear()
      expect(await destinations.list(guard)).toEqual([
        { cwd: '/first', title: 'first' }, { cwd: '/external/topic', title: 'first · topic' },
        { cwd: '/second', title: 'second' }
      ])
      expect(capture).toHaveBeenCalledTimes(1)
      await expect(destinations.capture('/unknown', guard)).rejects.toThrow(/absent/)
      const removal = projects.remove('/second')
      expect(direct).toThrow(/membership retired/)
      expect(branch).toThrow(/membership retired/)
      await removal
      listWorktrees.mockImplementationOnce(async () => { await projects.remove('/first'); throw new Error('offline') })
      await expect(destinations.list(guard)).rejects.toThrow(/membership retired/)
    } finally {
      await projects.shutdown()
      await rm(directory, { recursive: true, force: true })
    }
  })

  it('keeps held old callbacks scoped to the old snapshot map', async () => {
    const directory = await mkdtemp(join(tmpdir(), 'pion-grouping-generations-'))
    const store = new ProjectStore(directory)
    try {
      await writeFile(join(directory, 'projects.json'), JSON.stringify({ projects: [
        { cwd: '/project', name: 'Project', addedAt: 1, lastUsedAt: 2 }
      ] }))
      const old = new Map<string, ProjectWorktreeRegistry>()
      const current = new Map<string, ProjectWorktreeRegistry>()
      const delayed: (() => void)[] = []
      await withReadonlyGitRunner(async () => Buffer.from(registry), () =>
        store.listGrouped((cwd, value) => { delayed.push(() => old.set(cwd, value)) }))
      const refreshed = 'worktree /project\0branch refs/heads/refreshed\0\0'
      await withReadonlyGitRunner(async () => Buffer.from(refreshed), () =>
        store.listGrouped((cwd, value) => current.set(cwd, value)))
      delayed.forEach(callback => callback())
      expect(old.get('/project')).toEqual({ output: registry })
      expect(current.get('/project')).toEqual({ output: refreshed })
    } finally {
      await store.shutdown()
      await rm(directory, { recursive: true, force: true })
    }
  })

  it('reuses explicit standalone and failed facts without a second Git lookup', async () => {
    const runner = vi.fn(async () => { throw new Error('unexpected second Git lookup') })
    const failure = new Error('registry unavailable')
    await withReadonlyGitRunner(runner, async () => {
      expect(await readCatalogWorktrees('/ordinary', () => {}, null)).toBeNull()
      await expect(readCatalogWorktrees('/project', () => {}, { error: failure })).rejects.toBe(failure)
      await expect(readCatalogWorktrees('/project', () => {}, { output: '' })).rejects.toThrow('Invalid Git worktree registry')
      const noRepository = Object.assign(new Error('Command failed: git worktree list'), {
        stderr: 'fatal: not a git repository (or any of the parent directories): .git\n'
      })
      expect(await readCatalogWorktrees('/ordinary', () => {}, { error: noRepository })).toBeNull()
    })
    expect(runner).not.toHaveBeenCalled()
  })

  it('waits for a held Git request and rejects publication after owner retirement', async () => {
    let finish!: (value: Buffer) => void
    const held = new Promise<Buffer>(resolve => { finish = resolve })
    let active = true
    const result = withReadonlyGitRunner(() => held, () => readCatalogWorktrees('/external/topic', () => {
      if (!active) throw new Error('retired')
    }))
    active = false
    finish(Buffer.from(registry))
    await expect(result).rejects.toThrow('retired')
  })
})
