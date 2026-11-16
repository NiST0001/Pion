import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { GitSelectionRequest, GitWorkspaceSnapshot } from '../../../src/shared/operations'

const mocks = vi.hoisted(() => ({ text: vi.fn(), buffer: vi.fn(), tree: vi.fn(), access: vi.fn() }))
vi.mock('../../../src/main/git/process', () => ({ runGitText: mocks.text, runGitBuffer: mocks.buffer }))
vi.mock('../../../src/main/git/commit-tree', () => ({ getGitCommitTree: mocks.tree }))
vi.mock('node:fs/promises', async (importOriginal) => ({
  ...await importOriginal<typeof import('node:fs/promises')>(), access: mocks.access
}))

import { GitService } from '../../../src/main/git-service'

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: unknown) => void
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no })
  return { promise, resolve, reject }
}

const missing = () => Object.assign(new Error('missing'), { code: 'ENOENT' })
const empty = () => Buffer.alloc(0)

beforeEach(() => {
  vi.resetAllMocks()
  mocks.text.mockImplementation(async (_cwd: string, args: string[]) =>
    args.includes('--show-toplevel') ? '/project' : '/project/.git/marker')
  mocks.buffer.mockResolvedValue(empty())
  mocks.access.mockRejectedValue(missing())
})

describe('GitService shutdown', () => {
  it('closes all external admission synchronously and shares the tree drain', async () => {
    const tree = deferred<never>()
    mocks.tree.mockReturnValue(tree.promise)
    const service = new GitService()
    const request = service.getCommitTree('/project')
    const shutdown = service.shutdown()
    expect(service.shutdown()).toBe(shutdown)
    const calls = [
      () => service.getCommitTree('/project'), () => service.getStatus('/project'),
      () => service.getDiff('/project', 'a', 'unstaged'),
      () => service.stagePaths('/project', 'id', ['a']), () => service.unstagePaths('/project', 'id', ['a']),
      () => service.discardPaths('/project', 'id', ['a']),
      () => service.applySelection({} as GitSelectionRequest), () => service.commit('/project', 'id', 'x'),
      () => service.readConflict('/project', 'a'), () => service.resolveConflict('/project', 'id', 'a', 'ours'),
      () => service.continueOperation('/project', 'id'), () => service.abortOperation('/project', 'id')
    ]
    for (const call of calls) await expect(call()).rejects.toThrow('关闭')
    let done = false
    void shutdown.then(() => { done = true })
    await Promise.resolve()
    expect(done).toBe(false)
    tree.resolve(undefined as never)
    await Promise.all([request, shutdown])
    expect(mocks.tree).toHaveBeenCalledTimes(1)
    expect(mocks.text).not.toHaveBeenCalled()
  })

  it('keeps an admitted write and its internal changed snapshot alive without publishing to a retired sink', async () => {
    const service = new GitService()
    const write = deferred<Buffer>()
    const writeStarted = deferred<void>()
    const changed = deferred<GitWorkspaceSnapshot>()
    const snapshot = {
      root: '/project', snapshotId: 'id', files: [{ path: 'a', unstaged: true }]
    } as GitWorkspaceSnapshot
    const internals = service as unknown as { getStatusInternal(cwd: string): Promise<GitWorkspaceSnapshot> }
    const status = vi.spyOn(internals, 'getStatusInternal').mockResolvedValueOnce(snapshot).mockReturnValueOnce(changed.promise)
    mocks.buffer.mockImplementation(() => { writeStarted.resolve(); return write.promise })
    const sink = { isAlive: vi.fn(() => true), send: vi.fn() }
    service.bind(sink)
    const operation = service.stagePaths('/project', 'id', ['a'])
    await writeStarted.promise
    const shutdown = service.shutdown()
    service.bind(sink)
    let done = false
    void shutdown.then(() => { done = true })
    write.resolve(empty())
    await Promise.resolve()
    await Promise.resolve()
    expect(done).toBe(false)
    changed.resolve(snapshot)
    await expect(operation).resolves.toBe(snapshot)
    await shutdown
    expect(status).toHaveBeenCalledTimes(2)
    expect(sink.send).not.toHaveBeenCalled()
  })

  it('holds the slot for every parallel branch after an error and reports failure', async () => {
    const status = deferred<Buffer>()
    const started = deferred<void>()
    const error = new Error('status failed')
    mocks.buffer.mockImplementation((_cwd: string, args: string[]) => {
      if (args[0] === 'status') { started.resolve(); return status.promise }
      return Promise.resolve(empty())
    })
    const marker = deferred<string>()
    mocks.text.mockImplementation((_cwd: string, args: string[]) =>
      args.includes('--show-toplevel') ? Promise.resolve('/project') : marker.promise)
    const service = new GitService()
    const request = service.getStatus('/project')
    await started.promise
    const shutdown = service.shutdown()
    let done = false
    void shutdown.then(() => { done = true }, () => { done = true })
    status.reject(error)
    await Promise.resolve()
    await Promise.resolve()
    expect(done).toBe(false)
    marker.resolve('/project/.git/marker')
    await expect(request).rejects.toBe(error)
    await expect(shutdown).rejects.toThrow('请求失败')
    expect(done).toBe(true)
  })

  it('propagates marker probe errors rather than reporting a clean operation', async () => {
    const error = new Error('git failed')
    mocks.text.mockImplementation((_cwd: string, args: string[]) =>
      args.includes('--show-toplevel') ? Promise.resolve('/project') : Promise.reject(error))
    const service = new GitService()
    await expect(service.getStatus('/project')).rejects.toBe(error)
  })
})
