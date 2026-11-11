import { execFile, execFileSync } from 'node:child_process'
import { EventEmitter } from 'node:events'
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  WorkflowManager,
  type WorkflowVerificationRunner,
  type WorkflowWorkerInput,
  type WorkflowWorkerResult,
  type WorkflowWorkerRunner
} from '../../src/main/workflow-manager'
import type { WorkflowSnapshot, WorkflowState } from '../../src/shared/workflows'

const hooks = vi.hoisted(() => ({
  failPermissionWrite: false,
  failStorageWrite: false,
  storageOpen: undefined as undefined | ((path: string, flags: string, mode?: number) => Promise<import('node:fs/promises').FileHandle>),
  gitChild: undefined as undefined | ((callback: (error: Error | null, stdout: string, stderr: string) => void) => unknown)
}))
vi.mock('node:fs/promises', async (original) => {
  const actual = await original<typeof import('node:fs/promises')>()
  return { ...actual,
    open: async (...args: Parameters<typeof actual.open>) => {
      if (String(args[0]).includes('workflows.json.')) {
        if (hooks.storageOpen) return hooks.storageOpen(String(args[0]), String(args[1]), args[2] as number | undefined)
        const handle = await actual.open(...args)
        if (hooks.failStorageWrite) {
          return { writeFile: () => Promise.reject(new Error('storage write failed')),
            sync: () => handle.sync(), close: () => handle.close() }
        }
        return handle
      }
      return actual.open(...args)
    },
    writeFile: (...args: Parameters<typeof actual.writeFile>) => {
      if (hooks.failPermissionWrite && String(args[0]).endsWith('permissions.json')) return Promise.reject(new Error('write close unknown'))
      return actual.writeFile(...args)
    }
  }
})
vi.mock('node:child_process', async (original) => {
  const actual = await original<typeof import('node:child_process')>()
  const execFile = (...args: Parameters<typeof actual.execFile>) => {
    if (hooks.gitChild) return hooks.gitChild(args[args.length - 1] as (error: Error | null, stdout: string, stderr: string) => void)
    return Reflect.apply(actual.execFile, undefined, args)
  }
  // git.ts also promisifies this export; preserve Node's { stdout, stderr }
  // result and child handle rather than the generic single-value promisification.
  Object.defineProperty(execFile, Symbol.for('nodejs.util.promisify.custom'),
    Object.getOwnPropertyDescriptor(actual.execFile, Symbol.for('nodejs.util.promisify.custom'))!)
  return { ...actual, execFile }
})

const roots: string[] = []

function git(cwd: string, ...args: string[]): string {
  return execFileSync('git', args, { cwd, encoding: 'utf8' }).trim()
}

async function repository(): Promise<string> {
  const root = await mkdtemp(join(tmpdir(), 'pion-workflow-'))
  roots.push(root)
  git(root, 'init', '-q')
  git(root, 'config', 'user.name', 'Pion Test')
  git(root, 'config', 'user.email', 'pion@example.invalid')
  // 固定行尾行为，避免 Windows 全局 core.autocrlf 把 LF 检出成 CRLF
  git(root, 'config', 'core.autocrlf', 'false')
  await writeFile(join(root, 'README.md'), '# base\n')
  git(root, 'add', 'README.md')
  git(root, 'commit', '-qm', 'base')
  return root
}

class FakeWorkers implements WorkflowWorkerRunner {
  reviewerVerdict: 'pass' | 'fail' = 'pass'

  async run(input: WorkflowWorkerInput): Promise<WorkflowWorkerResult> {
    if (input.role === 'planner') return { output: '1. implement feature\n2. verify behavior' }
    if (input.role === 'implementer') {
      await writeFile(join(input.cwd, 'feature.txt'), 'implemented\n')
      return { output: 'implemented feature.txt' }
    }
    return {
      output: `Review completed.\nPION_REVIEW_VERDICT: ${this.reviewerVerdict}`
    }
  }

  async cancel(): Promise<void> {}
}

class FakeVerification implements WorkflowVerificationRunner {
  constructor(private readonly state: 'passed' | 'not-found' = 'passed') {}

  async run(): Promise<{ runId?: string; state: 'passed' | 'not-found'; summary: string }> {
    return this.state === 'passed'
      ? { runId: 'verification-1', state: 'passed', summary: 'all checks passed' }
      : { state: 'not-found', summary: 'no commands' }
  }

  async cancel(): Promise<void> {}
}

async function waitForState(manager: WorkflowManager, id: string, state: WorkflowState): Promise<void> {
  const deadline = Date.now() + 5_000
  while (Date.now() < deadline) {
    if (manager.get(id)?.state === state) return
    await new Promise((done) => setTimeout(done, 20))
  }
  const current = manager.get(id)
  throw new Error(`workflow did not reach ${state}; current=${current?.state}; error=${current?.error ?? '(none)'}`)
}

// 状态先在内存中可见，后台操作的收尾（状态持久化）可能尚未完成；
// Windows 文件写入较慢时该窗口更明显，遇到“操作正在进行”时短暂重试。
async function settle<T>(action: () => Promise<T>): Promise<T> {
  const deadline = Date.now() + 10_000
  while (true) {
    try {
      return await action()
    } catch (error) {
      if (Date.now() > deadline || !String(error).includes('正在进行')) throw error
      await new Promise((done) => setTimeout(done, 25))
    }
  }
}

async function manager(_root: string, verification: WorkflowVerificationRunner): Promise<WorkflowManager> {
  const state = await mkdtemp(join(tmpdir(), 'pion-workflow-state-'))
  roots.push(state)
  const value = new WorkflowManager({
    filePath: join(state, 'workflows.json'),
    worktreeRoot: join(state, 'worktrees'),
    permissionExtensionPath: async () => join(state, 'permission.ts'),
    verification,
    workerRunner: new FakeWorkers()
  })
  await value.load()
  return value
}

afterEach(async () => {
  hooks.failPermissionWrite = false
  hooks.failStorageWrite = false
  hooks.storageOpen = undefined
  hooks.gitChild = undefined
  // Windows 上 git 子进程可能短暂占用 worktree 目录，需要重试清理
  await Promise.all(roots.splice(0).map((root) => rm(root, {
    recursive: true,
    force: true,
    maxRetries: 10,
    retryDelay: 100
  })))
})

describe('WorkflowManager', () => {
  function isolatedManager() {
    const workflows = new WorkflowManager({
      filePath: join(tmpdir(), 'unused-workflow.json'),
      worktreeRoot: join(tmpdir(), 'unused-worktrees'),
      permissionExtensionPath: async () => 'unused',
      verification: new FakeVerification(), workerRunner: new FakeWorkers()
    })
    const internal = workflows as unknown as {
      workflows: Map<string, WorkflowSnapshot>
      changed(workflow: WorkflowSnapshot): Promise<void>
      launch(workflow: WorkflowSnapshot, operation: () => Promise<void>): void
      runAgent(workflow: WorkflowSnapshot, role: 'planner', cwd: string, prompt: string): Promise<string>
      runner: WorkflowWorkerRunner
      finalFlush(): Promise<void>
      loadStorage(): Promise<void>
      loading?: Promise<void>
      unconfirmedWorkers: Map<string, string>
      git(cwd: string, args: string[]): Promise<string>
      writePermissionConfig(workflow: WorkflowSnapshot): Promise<void>
      persist(): Promise<void>
      filePath: string
      worktreeRoot: string
    }
    vi.spyOn(internal, 'changed').mockResolvedValue(undefined)
    vi.spyOn(internal, 'loadStorage').mockResolvedValue(undefined)
    vi.spyOn(internal, 'finalFlush').mockResolvedValue(undefined)
    return { workflows, internal }
  }

  function snapshot(id: string, state: WorkflowState = 'awaiting_start'): WorkflowSnapshot {
    return { version: 1, id, cwd: '/project', goal: 'goal', state,
      createdAt: 1, updatedAt: 1, revision: 0, workers: [], worktrees: {},
      repairAttempts: 0, maxRepairAttempts: 2 }
  }

  it.each(['completed', 'failed', 'cancelled'] as const)('does not release a %s workflow worktree without real exit evidence', (state) => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('retained-worker', state)
    value.worktrees = { implementer: '/linked/feature' }
    internal.workflows.set(value.id, value)
    expect(() => workflows.assertWorktreeDeletionIdle('/linked/feature')).toThrow(/工作流管理/)
    expect(() => workflows.assertWorktreeDeletionIdle('/linked')).toThrow(/工作流管理/)
    expect(() => workflows.assertWorktreeDeletionIdle('/linked/feature/subdir')).toThrow(/工作流管理/)
    expect(() => workflows.assertWorktreeDeletionIdle('/linked/feature-other')).not.toThrow()
  })

  it('checks retained worker paths even without a worktrees map entry', () => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('retained-worker', 'completed')
    value.workers = [{ id: 'worker', role: 'implementer', kind: 'agent', status: 'completed',
      worktreePath: '/linked/feature', outputTail: '', outputTruncated: false,
      permission: { read: true, write: true, shell: true, network: false, external: false, note: 'mock' } }]
    internal.workflows.set(value.id, value)
    expect(() => workflows.assertWorktreeDeletionIdle('/linked/feature')).toThrow(/工作流管理/)
  })

  it('guards every mutation entry before discovery, workers or commands', async () => {
    const { workflows } = isolatedManager()
    workflows.setMutationGuard(() => { throw new Error('deletion active') })
    await expect(workflows.create({ cwd: '/project', goal: 'goal' })).rejects.toThrow('deletion active')
    for (const action of ['start', 'approvePlan', 'repair', 'waiveTests', 'resume', 'merge', 'cleanup'] as const) {
      await expect(workflows[action]('missing')).rejects.toThrow('deletion active')
    }
    expect(() => workflows.assertWorktreeDeletionIdle('/project')).not.toThrow()
  })

  it('checks all private snapshots rather than the bounded display list', () => {
    const { workflows, internal } = isolatedManager()
    internal.workflows.set('old', snapshot('old', 'planning'))
    for (let index = 0; index < 35; index += 1) {
      internal.workflows.set(`new-${index}`, { ...snapshot(`new-${index}`), updatedAt: index + 2 })
    }
    expect(workflows.list().some((value) => value.id === 'old')).toBe(false)
    expect(() => workflows.assertWorktreeDeletionIdle('/unrelated')).toThrow(/工作流/)
  })

  it('keeps cancelled background operations reserved until their real promises settle', async () => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('pending-worker', 'planning')
    internal.workflows.set(value.id, value)
    let finish!: () => void
    internal.launch(value, () => new Promise<void>((done) => { finish = done }))
    await Promise.resolve()
    await workflows.cancel(value.id)
    expect(workflows.get(value.id)?.state).toBe('cancelled')
    expect(() => workflows.assertWorktreeDeletionIdle('/project')).toThrow(/工作流/)
    finish()
    await vi.waitFor(() => expect(() => workflows.assertWorktreeDeletionIdle('/project')).not.toThrow())
  })

  it('keeps shutdown pending until cancelled background preparation actually settles', async () => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('pending-preparation', 'preparing')
    internal.workflows.set(value.id, value)
    let finish!: () => void
    internal.launch(value, () => new Promise<void>((done) => { finish = done }))
    await Promise.resolve()
    let closed = false
    const shutdown = workflows.shutdown().then(() => { closed = true })
    await Promise.resolve()
    await Promise.resolve()
    expect(closed).toBe(false)
    expect(value.state).toBe('interrupted')
    finish()
    await shutdown
    expect(closed).toBe(true)
  })

  it('shares shutdown and waits for an admitted mutation across loading and persistence', async () => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('pending-start')
    internal.workflows.set(value.id, value)
    let finishLoad!: () => void
    let finishSave!: () => void
    internal.loading = new Promise<void>((done) => { finishLoad = done })
    vi.mocked(internal.changed).mockImplementationOnce(() => new Promise<void>((done) => { finishSave = done }))
    const run = vi.spyOn(internal.runner, 'run')
    const starting = workflows.start(value.id)
    const shutdown = workflows.shutdown()
    expect(workflows.shutdown()).toBe(shutdown)
    let closed = false
    void shutdown.then(() => { closed = true })
    await expect(workflows.start(value.id)).rejects.toThrow(/关闭/)
    await expect(workflows.cancel(value.id)).rejects.toThrow(/关闭/)
    await expect(workflows.load()).rejects.toThrow(/关闭/)
    await expect(workflows.flush()).rejects.toThrow(/关闭/)
    finishLoad()
    await vi.waitFor(() => expect(finishSave).toBeDefined())
    expect(closed).toBe(false)
    finishSave()
    await starting
    await shutdown
    expect(value.state).toBe('interrupted')
    expect(run).not.toHaveBeenCalled()
    expect(closed).toBe(true)
  })

  it('blocks a stale startup callback from launching after shutdown', async () => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('pending-start')
    internal.workflows.set(value.id, value)
    const run = vi.spyOn(internal.runner, 'run')
    let finish!: () => void
    vi.mocked(internal.changed).mockImplementationOnce(() => new Promise<void>((done) => { finish = done }))
    const starting = workflows.start(value.id)
    value.state = 'stale'
    const shutdown = workflows.shutdown()
    finish()
    await starting
    await shutdown
    expect(run).not.toHaveBeenCalled()
    expect(value.state).toBe('stale')
  })

  it('waits for a previously admitted flush and its own final writer', async () => {
    const { workflows, internal } = isolatedManager()
    let finishFirst!: () => void
    let finishFinal!: () => void
    vi.mocked(internal.finalFlush)
      .mockImplementationOnce(() => new Promise<void>((done) => { finishFirst = done }))
      .mockImplementationOnce(() => new Promise<void>((done) => { finishFinal = done }))
    const flushing = workflows.flush()
    const shutdown = workflows.shutdown()
    let closed = false
    void shutdown.then(() => { closed = true })
    expect(closed).toBe(false)
    finishFirst()
    await flushing
    await vi.waitFor(() => expect(finishFinal).toBeDefined())
    expect(closed).toBe(false)
    finishFinal()
    await shutdown
    expect(closed).toBe(true)
  })

  it('waits for every merge preflight branch after one fails before shutdown', async () => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('pending-merge', 'awaiting_merge')
    Object.assign(value, { baseOid: 'base', candidateOid: 'candidate', candidateBranch: 'candidate', targetBranch: 'main',
      review: { verdict: 'pass' }, verification: { state: 'passed' } })
    internal.workflows.set(value.id, value)
    let finish!: (value: string) => void
    const gitCall = vi.spyOn(internal, 'git').mockImplementation((_cwd, args) => {
      if (args[0] === 'symbolic-ref') return Promise.reject(new Error('branch failed'))
      if (args[0] === 'status') return new Promise<string>((resolve) => { finish = resolve })
      return Promise.resolve('oid')
    })
    const merging = workflows.merge(value.id)
    await vi.waitFor(() => expect(finish).toBeDefined())
    const shutdown = workflows.shutdown()
    let settled = false
    void shutdown.then(() => { settled = true }, () => { settled = true })
    await Promise.resolve()
    await Promise.resolve()
    expect(settled).toBe(false)
    finish('')
    expect((await merging).state).toBe('failed')
    await shutdown
    expect(gitCall).toHaveBeenCalledTimes(4)
  })

  it('preserves the Node execFile promisify contract used by worktree setup', async () => {
    const root = await repository()
    const pending = promisify(execFile)('git', ['rev-parse', '--show-toplevel'], { cwd: root, encoding: 'utf8' })
    expect(pending.child).toBeDefined()
    expect((await pending).stdout.trim()).toBe(git(root, 'rev-parse', '--show-toplevel'))
  })

  it('preserves successful NUL-delimited git output until the actual child close', async () => {
    const { internal } = isolatedManager()
    const child = new EventEmitter()
    let callback!: (error: Error | null, stdout: string, stderr: string) => void
    hooks.gitChild = (cb) => { callback = cb; return child }
    const pending = internal.git('/project', ['worktree', 'list', '--porcelain', '-z'])
    let settled = false
    void pending.then(() => { settled = true })
    callback(null, 'worktree /project\0HEAD abc\0\0', '')
    await Promise.resolve()
    expect(settled).toBe(false)
    child.emit('close', 0)
    await expect(pending).resolves.toBe('worktree /project\0HEAD abc\0\0')
  })

  it('waits for the original git child close after an error callback', async () => {
    const { internal } = isolatedManager()
    const child = new EventEmitter()
    let callback!: (error: Error | null, stdout: string, stderr: string) => void
    hooks.gitChild = (cb) => { callback = cb; return child }
    const pending = internal.git('/project', ['status'])
    let settled = false
    void pending.catch(() => { settled = true })
    callback(new Error('spawn failed'), '', '')
    await Promise.resolve()
    expect(settled).toBe(false)
    child.emit('close', null)
    await expect(pending).rejects.toThrow('spawn failed')
  })

  it('keeps unknown permission write closure sticky through shutdown and later mutations', async () => {
    const { workflows, internal } = isolatedManager()
    const state = await mkdtemp(join(tmpdir(), 'pion-workflow-role-write-'))
    roots.push(state)
    internal.worktreeRoot = state
    const value = snapshot('12345678-1234-4234-8234-123456789abc', 'planning')
    value.worktrees = { planner: '/project/role' }
    internal.workflows.set(value.id, value)
    hooks.failPermissionWrite = true
    await expect(internal.writePermissionConfig(value)).rejects.toThrow('write close unknown')
    await expect(workflows.cleanup(value.id)).rejects.toThrow(/收口未知/)
    expect(() => workflows.assertWorktreeDeletionIdle('/unrelated')).toThrow(/工作流/)
    await expect(workflows.shutdown()).rejects.toThrow(/收口未知/)
  })

  it('retains storage write isolation through later mutations and shutdown', async () => {
    const { workflows, internal } = isolatedManager()
    const state = await mkdtemp(join(tmpdir(), 'pion-workflow-save-'))
    roots.push(state)
    internal.filePath = join(state, 'workflows.json')
    const source = '{"version":1,"workflows":[]}\n'
    await writeFile(internal.filePath, source)
    hooks.failStorageWrite = true
    await expect(internal.persist()).rejects.toThrow('storage write failed')
    expect(await readFile(internal.filePath, 'utf8')).toBe(source)
    const temps = (await readdir(state)).filter((path) => path.endsWith('.tmp'))
    expect(temps).toHaveLength(1)
    expect(await readFile(join(state, temps[0]), 'utf8')).toBe('')
    hooks.failStorageWrite = false
    await expect(workflows.create({ cwd: '/project', goal: 'goal' })).rejects.toThrow('storage write failed')
    vi.mocked(internal.finalFlush).mockImplementation(() => internal.persist())
    await expect(workflows.shutdown()).rejects.toThrow('storage write failed')
  })

  it.each(['open', 'write', 'sync', 'close'] as const)('holds cleanup and shutdown through the original storage %s', async (stage) => {
    const { workflows, internal } = isolatedManager()
    const state = await mkdtemp(join(tmpdir(), 'pion-workflow-fd-'))
    roots.push(state)
    internal.filePath = join(state, 'workflows.json')
    const source = '{"version":1,"workflows":[]}\n'
    await writeFile(internal.filePath, source)
    const value = snapshot('12345678-1234-4234-8234-123456789abc', 'completed')
    internal.workflows.set(value.id, value)
    vi.mocked(internal.changed).mockRestore()
    vi.mocked(internal.finalFlush).mockImplementation(() => internal.persist())
    let release!: () => void
    const gate = new Promise<void>((resolve) => { release = resolve })
    const entered = vi.fn()
    const wait = async (current: typeof stage): Promise<void> => {
      if (current === stage) { entered(); await gate }
    }
    hooks.storageOpen = async (path, flags, mode) => {
      expect(flags).toBe('wx')
      expect(mode).toBe(0o600)
      await wait('open')
      return {
        writeFile: async (data: string) => { await wait('write'); await writeFile(path, data, 'utf8') },
        sync: async () => { await wait('sync') },
        close: async () => { await wait('close') }
      } as unknown as import('node:fs/promises').FileHandle
    }
    const cleanup = workflows.cleanup(value.id)
    let cleanupSettled = false
    void cleanup.then(() => { cleanupSettled = true }, () => { cleanupSettled = true })
    await vi.waitFor(() => expect(entered).toHaveBeenCalled())
    const shutdown = workflows.shutdown()
    let shutdownSettled = false
    void shutdown.then(() => { shutdownSettled = true }, () => { shutdownSettled = true })
    await Promise.resolve()
    expect(cleanupSettled).toBe(false)
    expect(shutdownSettled).toBe(false)
    expect(await readFile(internal.filePath, 'utf8')).toBe(source)
    expect(() => workflows.assertWorktreeDeletionIdle('/unrelated')).toThrow(/工作流/)
    release()
    await expect(cleanup).resolves.toMatchObject({ cleanupCompletedAt: expect.any(Number) })
    await expect(shutdown).resolves.toBeUndefined()
    const saved = JSON.parse(await readFile(internal.filePath, 'utf8'))
    expect(saved.workflows[0].cleanupCompletedAt).toBe(value.cleanupCompletedAt)
  })

  it.each([false, true])('retains the original cleanup, FD and shutdown after close rejection (write failure: %s)', async (writeFails) => {
    const { workflows, internal } = isolatedManager()
    const state = await mkdtemp(join(tmpdir(), 'pion-workflow-close-'))
    roots.push(state)
    internal.filePath = join(state, 'workflows.json')
    const source = '{"version":1,"workflows":[]}\n'
    await writeFile(internal.filePath, source)
    const value = snapshot('12345678-1234-4234-8234-123456789abc', 'completed')
    internal.workflows.set(value.id, value)
    vi.mocked(internal.changed).mockRestore()
    vi.mocked(internal.finalFlush).mockImplementation(() => internal.persist())
    let temp = ''
    const close = vi.fn(async () => { throw new Error('FD close unknown') })
    const handle = {
      writeFile: async () => { await writeFile(temp, 'partial temp'); if (writeFails) throw new Error('write failed') },
      sync: vi.fn(async () => {}), close
    }
    hooks.storageOpen = vi.fn(async (path: string) => { temp = path; return handle as unknown as import('node:fs/promises').FileHandle })
    const cleanup = workflows.cleanup(value.id)
    let cleanupSettled = false
    void cleanup.then(() => { cleanupSettled = true }, () => { cleanupSettled = true })
    const retained = internal as unknown as {
      storageError?: Error
      storageHandles: Map<string, { handle: unknown; close?: Promise<void> }>
      admitted: Set<Promise<unknown>>
      operations: Set<string>
    }
    await vi.waitFor(() => expect(retained.storageError?.message).toContain('FD close unknown'))
    const shutdown = workflows.shutdown()
    let shutdownSettled = false
    void shutdown.then(() => { shutdownSettled = true }, () => { shutdownSettled = true })
    await Promise.resolve()
    expect(cleanupSettled).toBe(false)
    expect(shutdownSettled).toBe(false)
    expect(retained.admitted.size).toBe(1)
    expect(retained.operations.has(value.id)).toBe(true)
    expect(retained.storageHandles.get(temp)?.handle).toBe(handle)
    await expect(retained.storageHandles.get(temp)?.close).rejects.toThrow('FD close unknown')
    expect(await readFile(internal.filePath, 'utf8')).toBe(source)
    expect(await readFile(temp, 'utf8')).toBe('partial temp')
    await expect(workflows.cleanup(value.id)).rejects.toThrow(/关闭/)
    expect(hooks.storageOpen).toHaveBeenCalledTimes(1)
    expect(close).toHaveBeenCalledTimes(1)
  })

  it('waits for all worker cancellations and rejects unknown exit after final flush', async () => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('pending-cancel', 'planning')
    value.workers = ['one', 'two'].map((id): WorkflowSnapshot['workers'][number] => ({ id, role: 'planner', kind: 'agent', status: 'running',
      worktreePath: `/isolated/${id}`, outputTail: '', outputTruncated: false,
      permission: { read: true, write: false, shell: false, network: false, external: false, note: 'mock' } }))
    internal.workflows.set(value.id, value)
    let finish!: () => void
    vi.spyOn(internal.runner, 'cancel').mockImplementation((id) => id === 'one'
      ? Promise.reject(new Error('cancel failed')) : new Promise<void>((done) => { finish = done }))
    const shutdown = workflows.shutdown()
    let settled = false
    void shutdown.catch(() => { settled = true })
    await vi.waitFor(() => expect(finish).toBeDefined())
    expect(settled).toBe(false)
    finish()
    await expect(shutdown).rejects.toThrow('cancel failed')
    expect(internal.finalFlush).toHaveBeenCalled()

    const unknown = isolatedManager()
    unknown.internal.unconfirmedWorkers.set('worker', '/isolated')
    await expect(unknown.workflows.shutdown()).rejects.toThrow(/尚未确认/)
    expect(unknown.internal.finalFlush).toHaveBeenCalled()
  })

  it('does not invoke a worker cancelled while its running snapshot is still being saved', async () => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('12345678-1234-4234-8234-123456789abc', 'planning')
    internal.workflows.set(value.id, value)
    const run = vi.spyOn(internal.runner, 'run')
    const cancel = vi.spyOn(internal.runner, 'cancel')
    let finish!: () => void
    vi.mocked(internal.changed).mockImplementationOnce(() => new Promise<void>((done) => { finish = done }))
    const running = internal.runAgent(value, 'planner', '/isolated/planner', 'plan')
    const rejected = expect(running).rejects.toThrow(/已停止/)
    await workflows.cancel(value.id)
    expect(cancel).toHaveBeenCalledTimes(1)
    expect(run).not.toHaveBeenCalled()
    finish()
    await rejected
    expect(run).not.toHaveBeenCalled()
    expect(workflows.get(value.id)?.state).toBe('cancelled')
  })

  it('reserves startup persistence and rechecks the guard before launch', async () => {
    const { workflows, internal } = isolatedManager()
    const value = snapshot('pending-start')
    internal.workflows.set(value.id, value)
    let finish!: () => void
    vi.mocked(internal.changed).mockImplementationOnce(() => new Promise<void>((done) => { finish = done }))
    let blocked = false
    workflows.setMutationGuard(() => { if (blocked) throw new Error('deletion active') })
    const starting = workflows.start(value.id)
    // Test the reservation independently of the snapshot's running-state gate.
    value.state = 'cancelled'
    expect(() => workflows.assertWorktreeDeletionIdle('/project')).toThrow(/工作流/)
    blocked = true
    finish()
    await starting
    await vi.waitFor(() => expect(() => workflows.assertWorktreeDeletionIdle('/project')).not.toThrow())
    expect(value.worktrees).toEqual({})
  })

  it('plans, implements, reviews, tests, and fast-forward merges only after approval', async () => {
    const root = await repository()
    const workflows = await manager(root, new FakeVerification())
    const created = await workflows.create({ cwd: root, goal: 'add feature.txt' })

    await workflows.start(created.id)
    await waitForState(workflows, created.id, 'awaiting_plan')
    expect(workflows.get(created.id)?.plan).toContain('implement feature')
    expect(workflows.get(created.id)?.worktrees.planner).toBe(join(root, '.pion-workflow-worktrees', created.id, 'planner'))
    expect(git(root, 'status', '--porcelain')).toBe('')

    await settle(() => workflows.approvePlan(created.id))
    await waitForState(workflows, created.id, 'awaiting_merge')
    const candidate = workflows.get(created.id)
    expect(candidate?.review?.verdict).toBe('pass')
    expect(candidate?.verification?.state).toBe('passed')
    for (const role of ['planner', 'implementer', 'reviewer', 'tester'] as const) {
      expect(candidate?.worktrees[role]).toBe(join(root, '.pion-workflow-worktrees', created.id, role))
    }
    const metadataRoot = (workflows as unknown as { worktreeRoot: string }).worktreeRoot
    const permissions = JSON.parse(await readFile(join(metadataRoot, created.id, 'permissions.json'), 'utf8'))
    expect(permissions.projects[candidate!.worktrees.implementer!].write).toBe('allow')
    expect(permissions.projects[candidate!.worktrees.reviewer!].write).toBe('deny')
    expect(git(root, 'status', '--porcelain')).toBe('')
    expect(git(root, 'check-ignore', '--', '.pion-workflow-worktrees/')).toBe('.pion-workflow-worktrees/')
    expect(git(root, 'show', `${candidate?.candidateOid}:feature.txt`)).toBe('implemented')
    await expect(readFile(join(root, 'feature.txt'), 'utf8')).rejects.toThrow()

    const merged = await settle(() => workflows.merge(created.id))
    expect(merged.state).toBe('completed')
    expect(await readFile(join(root, 'feature.txt'), 'utf8')).toBe('implemented\n')

    const cleaned = await settle(() => workflows.cleanup(created.id))
    expect(cleaned.cleanupCompletedAt).toBeTypeOf('number')
    expect(cleaned.worktrees).toEqual({})
  })

  it('rejects merge when the target advances after review', async () => {
    const root = await repository()
    const workflows = await manager(root, new FakeVerification())
    const created = await workflows.create({ cwd: root, goal: 'add feature.txt' })
    await workflows.start(created.id)
    await waitForState(workflows, created.id, 'awaiting_plan')
    await settle(() => workflows.approvePlan(created.id))
    await waitForState(workflows, created.id, 'awaiting_merge')

    await writeFile(join(root, 'target-change.txt'), 'advanced\n')
    git(root, 'add', 'target-change.txt')
    git(root, 'commit', '-qm', 'advance target')
    const result = await settle(() => workflows.merge(created.id))
    expect(result.state).toBe('stale')
    await expect(readFile(join(root, 'feature.txt'), 'utf8')).rejects.toThrow()
  })

  it('reconciles running workers as interrupted without invisible restart', async () => {
    const root = await repository()
    const state = await mkdtemp(join(tmpdir(), 'pion-workflow-recovery-'))
    roots.push(state)
    const filePath = join(state, 'workflows.json')
    await mkdir(state, { recursive: true })
    await writeFile(filePath, JSON.stringify({
      version: 1,
      workflows: [{
        version: 1,
        id: 'interrupted-1',
        cwd: root,
        goal: 'unfinished work',
        state: 'implementing',
        createdAt: 1,
        updatedAt: 1,
        revision: 1,
        workers: [{
          id: 'worker-1', role: 'implementer', kind: 'agent', status: 'running',
          outputTail: '', outputTruncated: false,
          permission: { read: true, write: true, shell: false, network: false, external: false, note: 'bounded' }
        }],
        worktrees: {},
        repairAttempts: 0,
        maxRepairAttempts: 2
      }]
    }))
    const recovered = new WorkflowManager({
      filePath,
      worktreeRoot: join(state, 'worktrees'),
      permissionExtensionPath: async () => join(state, 'permission.ts'),
      verification: new FakeVerification(),
      workerRunner: new FakeWorkers()
    })

    await recovered.load()
    expect(recovered.get('interrupted-1')).toMatchObject({
      state: 'interrupted',
      interruptedFrom: 'implementing',
      workers: [{ status: 'interrupted' }]
    })
  })

  it('requires an explicit test waiver when no verification command exists', async () => {
    const root = await repository()
    const workflows = await manager(root, new FakeVerification('not-found'))
    const created = await workflows.create({ cwd: root, goal: 'add feature.txt' })
    await workflows.start(created.id)
    await waitForState(workflows, created.id, 'awaiting_plan')
    await settle(() => workflows.approvePlan(created.id))
    await waitForState(workflows, created.id, 'blocked')

    expect(workflows.get(created.id)?.blockedReason).toBe('no-verification')
    const waived = await settle(() => workflows.waiveTests(created.id))
    expect(waived.state).toBe('awaiting_merge')
    expect(waived.verification?.state).toBe('waived')
  })
})
