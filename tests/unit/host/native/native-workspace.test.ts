import { beforeEach, describe, expect, it, vi } from 'vitest'
import { resolve } from 'node:path'
import { createNativeWorkspaceService } from '../../../../src/host/native/conversation/workspace'
import { parseNativeWorkspaceParams } from '../../../../src/shared/desktop-protocol/native-workspace'

const mocks = vi.hoisted(() => ({ runGit: vi.fn() }))
vi.mock('../../../../src/main/git', async importOriginal => ({
  ...await importOriginal<typeof import('../../../../src/main/git')>(), runGit: mocks.runGit
}))
const main = resolve('/project with spaces')
const linked = resolve('/external/old-project-linked')
const detached = resolve('/other/detached')
const revision = { selectionRevision: 2 }
const raw = (value: unknown) => JSON.stringify(value)
const registry = () => `worktree ${main}\0HEAD abc\0branch refs/heads/trunk\0\0`
  + `worktree ${linked}\0HEAD def\0branch refs/heads/topic\0\0`
  + `worktree ${detached}\0HEAD ghi\0detached\0\0`
const assertCurrent = () => {}

beforeEach(() => { mocks.runGit.mockReset() })

describe('native workspace read-only adapter', () => {
  it('uses grouped store projection and publishes only explicit metadata', async () => {
    const record = { cwd: main, name: 'Project', addedAt: 1, lastUsedAt: 2, secret: 'private' }
    const projects = { listGrouped: vi.fn().mockResolvedValue([record]) }
    const service = createNativeWorkspaceService({ projects })
    expect(await service.request('project.list', raw(revision), assertCurrent)).toEqual({
      ...revision, projects: [{ cwd: main, name: 'Project', addedAt: 1, lastUsedAt: 2 }]
    })
    expect(projects.listGrouped).toHaveBeenCalledTimes(1)
    expect(record.secret).toBe('private')
    expect(mocks.runGit).not.toHaveBeenCalled()
  })

  it('retains exact external worktree/main/current and detached identities', async () => {
    mocks.runGit.mockResolvedValueOnce(`${linked}\n`).mockResolvedValueOnce(registry())
    const projects = { listGrouped: vi.fn() }
    const value = await createNativeWorkspaceService({ projects })
      .request('project.worktrees', raw({ ...revision, cwd: linked }), assertCurrent)
    expect(value).toEqual({ ...revision, cwd: linked, projectCwd: main, worktrees: [
      { cwd: main, projectCwd: main, isMain: true, isCurrent: false, gitBranch: 'trunk' },
      { cwd: linked, projectCwd: main, isMain: false, isCurrent: true, gitBranch: 'topic' },
      { cwd: detached, projectCwd: main, isMain: false, isCurrent: false }
    ] })
    expect(mocks.runGit.mock.calls).toEqual([
      [linked, ['rev-parse', '--show-toplevel'], { trim: false }],
      [linked, ['worktree', 'list', '--porcelain', '-z'], { trim: false }]
    ])
    expect(projects.listGrouped).not.toHaveBeenCalled()
  })

  it('propagates store/Git failures, never replacing them with empty directories', async () => {
    const error = new Error('read failed')
    const projects = { listGrouped: vi.fn().mockRejectedValue(error) }
    const service = createNativeWorkspaceService({ projects })
    await expect(service.request('project.list', raw(revision), assertCurrent)).rejects.toBe(error)
    mocks.runGit.mockRejectedValueOnce(error)
    await expect(service.request('project.worktrees', raw({ ...revision, cwd: linked }), assertCurrent)).rejects.toBe(error)
    mocks.runGit.mockResolvedValueOnce(`${linked}\n`).mockRejectedValueOnce(error)
    await expect(service.request('project.worktrees', raw({ ...revision, cwd: linked }), assertCurrent)).rejects.toBe(error)
  })

  it('fences retirement before admission and between actual async completions', async () => {
    let active = true
    const guard = () => { if (!active) throw new Error('retired') }
    let finish!: (value: string) => void
    mocks.runGit.mockReturnValueOnce(new Promise<string>(resolve => { finish = resolve }))
    const projects = { listGrouped: vi.fn() }
    const service = createNativeWorkspaceService({ projects })
    const pending = service.request('project.worktrees', raw({ ...revision, cwd: linked }), guard)
    active = false
    finish(`${linked}\n`)
    await expect(pending).rejects.toThrow('retired')
    expect(mocks.runGit).toHaveBeenCalledTimes(1)
    await expect(service.request('project.list', raw(revision), guard)).rejects.toThrow('retired')
    expect(projects.listGrouped).not.toHaveBeenCalled()
  })

  it('rejects subdirectories, absent registration and ambiguous registry output', async () => {
    const service = createNativeWorkspaceService({ projects: { listGrouped: vi.fn() } })
    for (const output of ['', `worktree ${main}\0\0`, registry() + `worktree ${linked}\0\0`]) {
      mocks.runGit.mockResolvedValueOnce(`${linked}\n`).mockResolvedValueOnce(output)
      await expect(service.request('project.worktrees', raw({ ...revision, cwd: linked }), assertCurrent)).rejects.toThrow()
    }
    mocks.runGit.mockResolvedValueOnce(`${main}\n`)
    await expect(service.request('project.worktrees', raw({ ...revision, cwd: linked }), assertCurrent)).rejects.toThrow('exact Git worktree root')
  })
})

describe('native workspace strict parameters', () => {
  it('rejects unknown/missing fields, relative paths and invalid revisions', () => {
    for (const value of [null, {}, [], { ...revision, cwd: main }, { selectionRevision: 0 },
      { selectionRevision: '1' }, { selectionRevision: 1.5 }]) {
      expect(() => parseNativeWorkspaceParams('project.list', raw(value))).toThrow()
    }
    for (const cwd of ['', 'relative', 'C:relative', '/bad\0path']) {
      expect(() => parseNativeWorkspaceParams('project.worktrees', raw({ ...revision, cwd }))).toThrow()
    }
    expect(() => parseNativeWorkspaceParams('project.list', '{"selectionRevision":1,"selectionRevision":2}')).toThrow()
    expect(() => parseNativeWorkspaceParams('project.list', '{"selectionRevision":1e0}')).toThrow()
    expect(() => parseNativeWorkspaceParams('project.list', revision)).toThrow()
    expect(parseNativeWorkspaceParams('project.worktrees', raw({ ...revision, cwd: linked }))).toEqual({ ...revision, cwd: linked })
  })
})
