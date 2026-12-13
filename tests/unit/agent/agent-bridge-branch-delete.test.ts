import { EventEmitter } from 'node:events'
import { basename, join, resolve, sep } from 'node:path'
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import type { AgentBridge as AgentBridgeType } from '../../../src/main/agent/agent-bridge'
import { BackendPool } from '../../../src/main/agent/backend-pool'
import type { BackendRecord } from '../../../src/main/agent/types'
let AgentBridge: typeof import('../../../src/main/agent/agent-bridge').AgentBridge
let branchDelete: typeof import('../../../src/main/git/branch-delete')
const realpath = vi.fn(async (path: unknown) => String(path))

const request = { projectCwd: resolve('/project'), cwd: resolve('/worktree'), name: 'feature' }
const result = { worktreeRemoved: true, branchDeleted: true }
function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>((done) => { resolve = done })
  return { promise, resolve }
}
// Pinned SDK 1.4.0 spawns exactly three pipes; child close follows exit and every pipe close.
class HistoryProcess extends EventEmitter {
  exitCode: number | null = null
  signalCode: NodeJS.Signals | null = null
  stdio = Array.from({ length: 3 }, () => Object.assign(new EventEmitter(), { closed: false }))
  stdin = this.stdio[0]
  stdout = this.stdio[1]
  stderr = this.stdio[2]

  exit(): void {
    this.exitCode = 0
    this.emit('exit', 0, null)
    this.emitClose()
  }

  closePipe(index: number): void {
    const stream = this.stdio[index]
    if (stream.closed) return
    stream.closed = true
    stream.emit('close')
    this.emitClose()
  }

  close(): void { this.stdio.forEach((_stream, index) => this.closePipe(index)) }

  private emitClose(): void {
    if (this.exitCode !== null && this.stdio.every((stream) => stream.closed)) this.emit('close', this.exitCode, this.signalCode)
  }
}

function fixture() {
  const child = new HistoryProcess()
  const client = {
    process: child as typeof child | null,
    getState: vi.fn(async () => ({ isStreaming: false, isCompacting: false, pendingMessageCount: 0 })),
    stop: vi.fn(async () => { child.exit(); client.process = null; child.close() })
  }
  const backend = { key: 'target', cwd: request.cwd, sessionPath: resolve('/history/target.jsonl'),
    phase: 'running', busy: false, compacting: false, pendingRunIds: [], localFollowUps: [],
    companionRunIds: [], directSteering: [], rawQueue: { steering: [], followUp: [] },
    client, startPromise: Promise.resolve() } as unknown as BackendRecord
  const backendPool = new BackendPool()
  backendPool.add(backend)
  const fields = {
    win: { webContents: { id: 7, send: vi.fn() } }, activeCwd: request.projectCwd, activeKey: 'main',
    status: { cwd: request.projectCwd }, sessionSelectionGeneration: 1,
    branchDeletionCwd: undefined as string | undefined,
    historyRevision: 0, stopping: false, backendPool,
    backendKeysBySessionPath: new Map([[backend.sessionPath!, backend.key]]),
    sessionManagers: new Map(), sessionManagerSignatures: new Map(),
    runStore: { list: vi.fn((): Array<{ state: string }> => []), hasUnsettledSessionRuns: vi.fn(() => false), hasUnsettledCwdRuns: vi.fn(() => false) },
    getPendingToolPermissionRequests: vi.fn(() => []), getPendingExtensionUiRequests: vi.fn(() => []),
    clearBackendToolPermissionRequests: vi.fn(), clearBackendExtensionUiRequests: vi.fn()
  }
  const bridge = Object.assign(Object.create(AgentBridge.prototype), fields) as AgentBridgeType
  // Suite-scoped mock only; retain the real process-exit barrier and avoid filesystem/Git side effects.
  const paths = realpath.mockReset().mockImplementation(async (path) => String(path))
  const git = vi.fn(async (): Promise<typeof result & { warning?: string }> => result)
  const prepare = vi.spyOn(branchDelete, 'prepareWorktreeBranchDeletion').mockImplementation(async (_root, _cwd, _name, idle) => {
    await idle()
    return async () => { await idle(); return git() }
  })
  // Observe and mutate the actual bridge fields, not Object.assign's source snapshot.
  return { bridge, fields: bridge as unknown as typeof fields, backend, client, child, git, prepare, paths, idle: vi.fn(async () => undefined) }
}
describe('AgentBridge branch deletion lifecycle', () => {
  beforeAll(async () => {
    vi.doUnmock('node:fs/promises')
    vi.resetModules()
    vi.doMock('node:fs/promises', async (importOriginal) => {
      const actual = await importOriginal<typeof import('node:fs/promises')>()
      return { ...actual, realpath }
    })
    ;({ AgentBridge } = await import('../../../src/main/agent/agent-bridge'))
    branchDelete = await import('../../../src/main/git/branch-delete')
  })
  afterEach(() => { vi.restoreAllMocks() })
  afterAll(() => {
    vi.doUnmock('node:fs/promises')
    vi.resetModules()
  })

  it('gets real state and confirms process exit before removing records and invoking Git', async () => {
    const h = fixture()
    h.git.mockImplementation(async () => {
      expect(h.child.exitCode).toBe(0)
      expect(h.child.stdio.every((stream) => stream.closed)).toBe(true)
      expect(h.fields.backendPool.get(h.backend.key)).toBeUndefined()
      expect(h.fields.backendKeysBySessionPath.size).toBe(0)
      return result
    })
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).resolves.toEqual(result)
    expect(h.prepare).toHaveBeenCalledTimes(1)
    expect(h.prepare).toHaveBeenCalledWith(request.projectCwd, request.cwd, request.name, expect.any(Function), undefined)
    expect(h.prepare.mock.invocationCallOrder[0]).toBeLessThan(h.client.getState.mock.invocationCallOrder[0])
    expect(h.client.getState).toHaveBeenCalledTimes(1)
    expect(h.client.stop).toHaveBeenCalledTimes(1)
    expect(h.fields.branchDeletionCwd).toBeUndefined()
  })

  it('reserves only the target cwd while checking external owners', async () => {
    const h = fixture()
    const wait = deferred()
    const deletion = h.bridge.deleteBranch(request, 7, () => wait.promise)
    try {
      expect(h.fields.branchDeletionCwd).toBe(request.cwd)
      await expect(h.bridge.withSessionOperation(() => 'unrelated')).resolves.toBe('unrelated')
      expect(h.client.stop).not.toHaveBeenCalled()
    } finally { wait.resolve(); await deletion }
    expect(h.fields.branchDeletionCwd).toBeUndefined()
  })

  it.each([false, true])('uses the original Git transaction after removal, respecting a later conflict (%s)', async conflict => {
    const h = fixture()
    h.prepare.mockRestore()
    const { withScopedWorktreeRunner } = await import('../../../src/main/git')
    const writes: string[][] = []
    let removed = false
    const receipt = await withScopedWorktreeRunner(async (cwd, args) => {
      expect(cwd).toBe(request.projectCwd)
      writes.push(args)
      if (args[0] === 'worktree') {
        removed = true
        h.paths.mockRejectedValue(Object.assign(new Error('removed'), { code: 'ENOENT' }))
      }
      return Buffer.alloc(0)
    }, () => h.bridge.deleteBranch(request, 7, () => {
      if (removed && conflict) throw new Error('terminal opened')
    }))
    expect(receipt).toMatchObject({ worktreeRemoved: true, branchDeleted: !conflict })
    expect(writes).toEqual([['worktree', 'remove', '--', request.cwd],
      ...(conflict ? [] : [['branch', '-d', '--', request.name]])])
    expect(h.fields.branchDeletionCwd).toBeUndefined()
  })

  it.each(['busy', 'compacting', 'awaitingRetry', 'runCompletionPromise', 'checkpointCreatePromise'])('refuses %s before stopping', async (field) => {
    const h = fixture()
    Object.assign(h.backend, { [field]: true })
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow()
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.git).not.toHaveBeenCalled()
  })

  it('rejects the wrong owner and pending target runs before external checks', async () => {
    const h = fixture()
    await expect(h.bridge.deleteBranch(request, 8, h.idle)).rejects.toThrow('窗口或会话已变化')
    h.backend.pendingRunIds.push('actual-run')
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('排队消息')
    expect(h.idle).not.toHaveBeenCalled()
    expect(h.git).not.toHaveBeenCalled()
  })

  it('rejects SDK pending messages and rechecks activity created during the external await', async () => {
    const h = fixture()
    h.client.getState.mockResolvedValueOnce({ isStreaming: false, isCompacting: false, pendingMessageCount: 1 })
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('排队消息')
    await expect(h.bridge.deleteBranch(request, 7, async () => { h.backend.awaitingRetry = true })).rejects.toThrow('所有运行')
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.git).not.toHaveBeenCalled()
  })

  it('refuses main worktree and current worktree without switching automatically', async () => {
    const h = fixture()
    await expect(h.bridge.deleteBranch({ ...request, cwd: request.projectCwd }, 7, h.idle)).rejects.toThrow('主工作树')
    h.fields.activeCwd = request.cwd
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('请先切换到主工作树再删除')
    expect(h.client.stop).not.toHaveBeenCalled()
  })

  it('rechecks owner after state await, without invoking stop or Git', async () => {
    const h = fixture()
    h.client.getState.mockImplementation(async () => {
      h.fields.win.webContents.id = 9
      return { isStreaming: false, isCompacting: false, pendingMessageCount: 0 }
    })
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('窗口或会话已变化')
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.git).not.toHaveBeenCalled()
    expect(h.backend.historyMutation).toBe(false)
  })

  it.each(['SDK stop', 'process exit', 'stdin close', 'stdout close', 'stderr close'] as const)(
    'keeps backend records and the deletion gate until %s settles last', async (last) => {
      const h = fixture()
      const started = deferred()
      const stopped = deferred()
      h.client.stop.mockImplementation(async () => {
        started.resolve()
        await stopped.promise
        h.client.process = null // SDK escalation may discard the handle before real exit.
      })
      const deletion = h.bridge.deleteBranch(request, 7, h.idle)
      await started.promise
      const lastPipe = ['stdin close', 'stdout close', 'stderr close'].indexOf(last)
      try {
        if (last !== 'SDK stop') stopped.resolve()
        if (last !== 'process exit') h.child.exit()
        h.child.stdio.forEach((_stream, index) => { if (index !== lastPipe) h.child.closePipe(index) })
        await new Promise<void>((resolve) => setImmediate(resolve))
        expect(h.git).not.toHaveBeenCalled()
        expect(h.fields.backendPool.get(h.backend.key)).toBe(h.backend)
        expect(h.fields.backendKeysBySessionPath.get(h.backend.sessionPath!)).toBe(h.backend.key)
        expect(h.fields.branchDeletionCwd).toBe(request.cwd)
        expect(h.backend.historyMutation).toBe(true)
        expect(h.client.stop).toHaveBeenCalledTimes(1)
        if (last !== 'SDK stop') expect(h.client.process).toBeNull()
        await expect(h.bridge.withSessionOperation(() => 'unrelated')).resolves.toBe('unrelated')
      } finally {
        stopped.resolve()
        if (last === 'process exit') h.child.exit()
        h.child.close()
        await deletion
      }
      expect(h.git).toHaveBeenCalledTimes(1)
      expect(h.client.stop).toHaveBeenCalledTimes(1)
      expect(h.fields.backendPool.get(h.backend.key)).toBeUndefined()
      expect(h.fields.backendKeysBySessionPath.size).toBe(0)
      expect(h.fields.branchDeletionCwd).toBeUndefined()
      expect(h.child.listenerCount('exit')).toBe(0)
      expect(h.child.listenerCount('close')).toBe(0)
      expect(h.child.listenerCount('error')).toBe(0)
    }
  )

  it('retains missing stdio close past the UI deadline and reclaims late real closure without replaying deletion', async () => {
    vi.useFakeTimers()
    const h = fixture()
    const started = deferred()
    h.client.stop.mockImplementation(async () => {
      h.child.exit()
      h.client.process = null
      h.child.closePipe(0)
      h.child.closePipe(1)
      started.resolve()
    })
    const deletion = h.bridge.deleteBranch(request, 7, h.idle)
    // Observe immediately while advancing the UI deadline; assert the original rejection below.
    void deletion.catch(() => undefined)
    try {
      await started.promise
      await vi.advanceTimersByTimeAsync(5_000)
      await expect(deletion).rejects.toThrow(/timed out|timeout/i)
      expect(h.backend.historyStopFailed).toBe(true)
      expect(h.fields.backendPool.get(h.backend.key)).toBe(h.backend)
      expect(h.fields.backendKeysBySessionPath.get(h.backend.sessionPath!)).toBe(h.backend.key)
      expect(h.fields.branchDeletionCwd).toBeUndefined()
      await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('旧Agent退出未确认')
      h.child.closePipe(2)
      await h.backend.historyStop!.promise
      expect(h.client.stop).toHaveBeenCalledTimes(1)
      expect(h.git).not.toHaveBeenCalled()
      expect(h.backend.historyStopFailed).toBe(false)
      expect(h.fields.backendPool.get(h.backend.key)).toBeUndefined()
      expect(h.child.listenerCount('exit')).toBe(0)
      expect(h.child.listenerCount('close')).toBe(0)
      expect(h.child.listenerCount('error')).toBe(0)
      expect(vi.getTimerCount()).toBe(0)
    } finally { vi.useRealTimers() }
  })

  it('drains a rejected SDK stop through actual exit, stdio and the policy pipe, then allows explicit retry', async () => {
    const h = fixture()
    const stopped = deferred(), pipeClosing = deferred(), pipeDone = deferred()
    const pipe = { retire: vi.fn(), confirmProcessExit: vi.fn(() => { pipeClosing.resolve(); return pipeDone.promise }) }
    Object.assign(h.bridge, { policyPipes: new WeakMap([[h.client, pipe]]) })
    h.client.stop.mockImplementation(async () => {
      h.client.process = null
      stopped.resolve()
      throw new Error('stop failed')
    })
    const deletion = h.bridge.deleteBranch(request, 7, h.idle)
    await stopped.promise
    expect(h.fields.backendPool.get(h.backend.key)).toBe(h.backend)
    expect(pipe.confirmProcessExit).not.toHaveBeenCalled()
    h.child.exit()
    h.child.close()
    await pipeClosing.promise
    expect(h.fields.backendPool.get(h.backend.key)).toBe(h.backend)
    pipeDone.resolve()
    await expect(deletion).rejects.toThrow('stop failed')
    expect(pipe.confirmProcessExit).toHaveBeenCalledOnce()
    expect(h.fields.backendPool.get(h.backend.key)).toBeUndefined()
    expect(h.fields.backendKeysBySessionPath.size).toBe(0)
    expect(h.git).not.toHaveBeenCalled()
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).resolves.toEqual(result)
    expect(h.client.stop).toHaveBeenCalledOnce()
    expect(h.git).toHaveBeenCalledOnce()
  })

  it('rejects a previously discarded handle before querying or stopping', async () => {
    const h = fixture()
    h.backend.historyStopFailed = true
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('旧Agent退出未确认')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.git).not.toHaveBeenCalled()
  })

  it.each(['null', 'missing', 'undefined'] as const)('quarantines a started writer with a %s process handle', async (handle) => {
    const h = fixture()
    if (handle === 'null') h.client.process = null
    else if (handle === 'missing') Reflect.deleteProperty(h.client, 'process')
    else Object.assign(h.client, { process: undefined })
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow(
      handle === 'null' ? 'shutdown is unknown' : 'incompatible SDK RpcClient'
    )
    expect(h.backend.historyStopFailed).toBe(true)
    expect(h.fields.backendPool.get(h.backend.key)).toBe(h.backend)
    expect(h.fields.backendKeysBySessionPath.get(h.backend.sessionPath!)).toBe(h.backend.key)
    expect(h.fields.branchDeletionCwd).toBeUndefined()
    h.child.exit()
    h.child.close()
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('旧Agent退出未确认')
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.git).not.toHaveBeenCalled()
  })

  it('preflights Git before any backend state query or stop, with zero lifecycle side effects on failure', async () => {
    const h = fixture()
    h.prepare.mockRejectedValueOnce(new Error('dirty or unmerged worktree'))
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('dirty or unmerged worktree')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.git).not.toHaveBeenCalled()
    expect(h.backend.historyMutation).toBeUndefined()
    expect(h.fields.backendPool.get(h.backend.key)).toBe(h.backend)
    expect(h.fields.branchDeletionCwd).toBeUndefined()
  })

  it.each([
    'worktree',
    `${request.cwd}${sep}..${sep}${basename(request.cwd)}`,
    `${request.cwd}${sep}`,
    join(request.cwd, '.git', 'child')
  ])('rejects raw noncanonical path %s without querying or stopping', async (cwd) => {
    const h = fixture()
    await expect(h.bridge.deleteBranch({ ...request, cwd }, 7, h.idle)).rejects.toThrow('路径无效')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.prepare).not.toHaveBeenCalled()
  })

  it('checks only the requested worktree for aliases before stopping', async () => {
    const h = fixture()
    h.paths.mockResolvedValue(resolve('/replacement'))
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('别名或符号链接')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.fields.branchDeletionCwd).toBeUndefined()
  })

  it('leaves unrelated backend directories and their owners untouched', async () => {
    const h = fixture()
    h.backend.cwd = resolve('/missing')
    h.backend.historyStopFailed = true
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).resolves.toEqual(result)
    expect(h.paths.mock.calls.every(([path]) => path === request.cwd)).toBe(true)
    expect(h.fields.backendPool.get(h.backend.key)).toBe(h.backend)
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
  })

  it('rechecks cwd mappings immediately after external callbacks', async () => {
    const h = fixture()
    await expect(h.bridge.deleteBranch(request, 7, async () => {
      h.paths.mockImplementation(async (path) => String(path) === request.cwd ? resolve('/replacement') : String(path))
    })).rejects.toThrow('别名或符号链接')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.prepare).toHaveBeenCalledOnce()
    expect(h.git).not.toHaveBeenCalled()
  })

  it('rechecks cwd mappings after SDK callbacks before shutdown', async () => {
    const h = fixture()
    h.client.getState.mockImplementation(async () => {
      h.paths.mockImplementation(async (path) => String(path) === request.cwd ? resolve('/replacement') : String(path))
      return { isStreaming: false, isCompacting: false, pendingMessageCount: 0 }
    })
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('别名或符号链接')
    expect(h.client.stop).not.toHaveBeenCalled()
    expect(h.git).not.toHaveBeenCalled()
  })

  it('keeps the preflight closure across shutdown rather than recapturing changed identities', async () => {
    const h = fixture()
    let identity = 1
    h.prepare.mockImplementation(async (_root, _cwd, _name, idle) => {
      await idle()
      const captured = identity
      return async () => {
        await idle()
        if (captured !== identity) throw new Error('工作树目录身份已改变')
        return h.git()
      }
    })
    h.client.stop.mockImplementation(async () => {
      identity++
      h.child.exit()
      h.client.process = null
      h.child.close()
    })
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('目录身份已改变')
    expect(h.prepare).toHaveBeenCalledTimes(1)
    expect(h.git).not.toHaveBeenCalled()
    expect(h.fields.branchDeletionCwd).toBeUndefined()
  })

  it('uses the full cwd ledger instead of a capped list of recent runs', async () => {
    const h = fixture()
    h.fields.runStore.hasUnsettledCwdRuns.mockReturnValue(true)
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('运行记录')
    expect(h.fields.runStore.hasUnsettledCwdRuns).toHaveBeenCalledWith(request.cwd)
    expect(h.fields.runStore.list).not.toHaveBeenCalled()
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
  })

  it('does not mistake 100 old settled records for incomplete idle evidence', async () => {
    const h = fixture()
    h.fields.runStore.list.mockReturnValue(Array.from({ length: 100 }, () => ({ state: 'completed' })))
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).resolves.toEqual(result)
    expect(h.fields.runStore.list).not.toHaveBeenCalled()
    expect(h.fields.runStore.hasUnsettledCwdRuns).toHaveBeenCalledWith(request.cwd)
  })

  it.each(['window', 'webContents'])('rejects destroyed %s even with the correct owner id', async (source) => {
    const h = fixture()
    Object.assign(source === 'window' ? h.fields.win : h.fields.win.webContents, { isDestroyed: () => true })
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('窗口或会话已变化')
    expect(h.client.getState).not.toHaveBeenCalled()
    expect(h.client.stop).not.toHaveBeenCalled()
  })

  it('preserves partial Git success, and releases the gate on Git failure', async () => {
    const h = fixture()
    const partial = { worktreeRemoved: true, branchDeleted: false, warning: 'retained branch' }
    h.git.mockResolvedValueOnce(partial)
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).resolves.toEqual(partial)
    h.git.mockRejectedValueOnce(new Error('Git check failed'))
    await expect(h.bridge.deleteBranch(request, 7, h.idle)).rejects.toThrow('Git check failed')
    expect(h.fields.branchDeletionCwd).toBeUndefined()
  })
})
