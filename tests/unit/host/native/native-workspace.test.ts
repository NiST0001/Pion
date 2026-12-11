import { beforeEach, describe, expect, it, vi } from 'vitest'
import { resolve } from 'node:path'
import { createNativeWorkspaceService } from '../../../../src/host/native/conversation/workspace'
import { parseNativeWorkspaceParams } from '../../../../src/shared/desktop-protocol/native-workspace'

const mocks = vi.hoisted(() => ({ runGitBuffer: vi.fn() }))
vi.mock('../../../../src/main/git/process', () => ({ runGitBuffer: mocks.runGitBuffer }))
const main = resolve('/project with spaces')
const linked = resolve('/external/old-project-linked')
const detached = resolve('/other/detached')
const revision = { selectionRevision: 2 }
const raw = (value: unknown) => JSON.stringify(value)
const registry = () => `worktree ${main}\0HEAD abc\0branch refs/heads/trunk\0\0`
  + `worktree ${linked}\0HEAD def\0branch refs/heads/topic\0\0`
  + `worktree ${detached}\0HEAD ghi\0detached\0\0`
const assertCurrent = () => {}

beforeEach(() => { mocks.runGitBuffer.mockReset() })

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
    expect(mocks.runGitBuffer).not.toHaveBeenCalled()
  })

  it.each([main, linked, detached])('retains exact worktree/main/current and detached identities for %s', async cwd => {
    mocks.runGitBuffer.mockResolvedValueOnce(Buffer.from(registry()))
    const projects = { listGrouped: vi.fn() }
    const value = await createNativeWorkspaceService({ projects })
      .request('project.worktrees', raw({ ...revision, cwd }), assertCurrent)
    expect(value).toEqual({ ...revision, cwd, projectCwd: main, worktrees: [
      { cwd: main, projectCwd: main, isMain: true, isCurrent: cwd === main, gitBranch: 'trunk' },
      { cwd: linked, projectCwd: main, isMain: false, isCurrent: cwd === linked, gitBranch: 'topic' },
      { cwd: detached, projectCwd: main, isMain: false, isCurrent: cwd === detached }
    ] })
    expect(mocks.runGitBuffer.mock.calls).toEqual([
      [cwd, ['worktree', 'list', '--porcelain', '-z'], { env: {
        LC_ALL: 'C', GIT_OPTIONAL_LOCKS: '0', GIT_NO_LAZY_FETCH: '1', GIT_TERMINAL_PROMPT: '0'
      } }]
    ])
    expect(projects.listGrouped).not.toHaveBeenCalled()
  })

  it('propagates store/Git failures, never replacing them with empty directories', async () => {
    const error = new Error('read failed')
    const projects = { listGrouped: vi.fn().mockRejectedValue(error) }
    const service = createNativeWorkspaceService({ projects })
    await expect(service.request('project.list', raw(revision), assertCurrent)).rejects.toBe(error)
    mocks.runGitBuffer.mockRejectedValueOnce(error)
    await expect(service.request('project.worktrees', raw({ ...revision, cwd: linked }), assertCurrent)).rejects.toBe(error)
  })

  it('keeps the actual Git promise pending after retirement and fences publication on completion', async () => {
    let active = true
    const guard = () => { if (!active) throw new Error('retired') }
    let finish!: (value: Buffer) => void
    mocks.runGitBuffer.mockReturnValueOnce(new Promise<Buffer>(resolve => { finish = resolve }))
    const projects = { listGrouped: vi.fn() }
    const service = createNativeWorkspaceService({ projects })
    const pending = service.request('project.worktrees', raw({ ...revision, cwd: linked }), guard)
    let settled = false
    void pending.then(() => { settled = true }, () => { settled = true })
    active = false
    await Promise.resolve()
    expect(settled).toBe(false)
    finish(Buffer.from(registry()))
    await expect(pending).rejects.toThrow('retired')
    expect(settled).toBe(true)
    expect(mocks.runGitBuffer).toHaveBeenCalledTimes(1)
    await expect(service.request('project.list', raw(revision), guard)).rejects.toThrow('retired')
    expect(projects.listGrouped).not.toHaveBeenCalled()
  })

  it('rejects missing roots, malformed NUL output and invalid UTF-8', async () => {
    const service = createNativeWorkspaceService({ projects: { listGrouped: vi.fn() } })
    for (const output of [Buffer.from(''), Buffer.from('HEAD abc\0\0'),
      Buffer.from(`worktree ${linked}\n`), Buffer.from([0xff, 0])]) {
      mocks.runGitBuffer.mockResolvedValueOnce(output)
      await expect(service.request('project.worktrees', raw({ ...revision, cwd: linked }), assertCurrent)).rejects.toThrow()
    }
  })

  it.each([linked, resolve(main, 'subdirectory')])('rejects cwd outside the registry: %s', async cwd => {
    const service = createNativeWorkspaceService({ projects: { listGrouped: vi.fn() } })
    mocks.runGitBuffer.mockResolvedValueOnce(Buffer.from(`worktree ${main}\0\0`))
    await expect(service.request('project.worktrees', raw({ ...revision, cwd }), assertCurrent))
      .rejects.toThrow('Requested worktree is not registered')
  })

  it('retains duplicate records along the shared registry parser', async () => {
    const service = createNativeWorkspaceService({ projects: { listGrouped: vi.fn() } })
    mocks.runGitBuffer.mockResolvedValueOnce(Buffer.from(registry() + `worktree ${linked}\0\0`))
    const value = await service.request('project.worktrees', raw({ ...revision, cwd: linked }), assertCurrent)
    expect(value.worktrees).toHaveLength(4)
    expect(value.worktrees[3]).toEqual({ cwd: linked, projectCwd: main, isMain: false, isCurrent: true })
  })
})

describe('native workspace parameters', () => {
  it('requires raw JSON, required fields, absolute paths and positive safe integer revisions', () => {
    for (const value of [null, {}, [], { selectionRevision: 0 }, { selectionRevision: -1 },
      { selectionRevision: '1' }, { selectionRevision: 1.5 }, { selectionRevision: Number.MAX_SAFE_INTEGER + 1 }]) {
      expect(() => parseNativeWorkspaceParams('project.list', raw(value))).toThrow()
    }
    for (const cwd of ['', 'relative', 'C:relative', '/bad\0path']) {
      expect(() => parseNativeWorkspaceParams('project.worktrees', raw({ ...revision, cwd }))).toThrow()
    }
    expect(() => parseNativeWorkspaceParams('project.worktrees', raw(revision))).toThrow()
    expect(() => parseNativeWorkspaceParams('project.worktrees', raw({ cwd: linked }))).toThrow()
    expect(() => parseNativeWorkspaceParams('project.list', revision)).toThrow()
    expect(parseNativeWorkspaceParams('project.worktrees', raw({ ...revision, cwd: linked }))).toEqual({ ...revision, cwd: linked })
  })

  it('accepts extension fields while validating the final revision value', () => {
    expect(parseNativeWorkspaceParams('project.list', raw({ ...revision, cwd: main })))
      .toEqual({ ...revision, cwd: main })
    expect(() => parseNativeWorkspaceParams('project.list', '{"selectionRevision":2,"selectionRevision":0}')).toThrow()
  })

  it.each([
    ['{"selectionRevision":1,"selectionRevision":2}', 2],
    ['{"selectionRevision":1e0}', 1]
  ])('accepts normal JSON integer semantics: %s', (input, selectionRevision) => {
    expect(parseNativeWorkspaceParams('project.list', input)).toEqual({ selectionRevision })
  })
})
