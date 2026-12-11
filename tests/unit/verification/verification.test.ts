import { chmod, mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import * as fs from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { delimiter, join, resolve } from 'node:path'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { CommandChunk, CommandResult, CommandSpec } from '../../../src/main/command-runner'
import { CommandRunner } from '../../../src/main/command-runner'
import { VerificationService } from '../../../src/main/verification'
import type { RunOperation, VerificationLogUpdate, VerificationPlan, VerificationRun, VerificationSnapshotUpdate } from '../../../src/shared/operations'

vi.mock('node:fs/promises', async original => {
  const actual = await original<typeof import('node:fs/promises')>()
  return { ...actual, readFile: vi.fn(actual.readFile), rename: vi.fn(actual.rename) }
})

const roots: string[] = []
const originalPath = process.env.PATH

afterEach(async () => {
  process.env.PATH = originalPath
  await Promise.all(roots.splice(0).map((root) => rm(root, {
    recursive: true,
    force: true,
    maxRetries: 10,
    retryDelay: 100
  })))
})

class FakeRunner extends CommandRunner {
  constructor(private readonly exitCodes: number[]) {
    super()
  }

  override async run(
    _id: string,
    _spec: CommandSpec,
    onChunk: (chunk: CommandChunk) => void
  ): Promise<CommandResult> {
    const exitCode = this.exitCodes.shift() ?? 0
    onChunk({ stream: exitCode === 0 ? 'stdout' : 'stderr', text: exitCode === 0 ? 'ok\n' : 'type error\n' })
    return { exitCode, durationMs: 5, cancelled: false, timedOut: false }
  }
}

async function fixture(): Promise<{ root: string; stateFile: string; npmName: string }> {
  const root = await mkdtemp(join(tmpdir(), 'pion-verification-'))
  roots.push(root)
  const bin = join(root, 'bin')
  await mkdir(bin)
  // Windows 按 PATHEXT 查找 npm.CMD/.EXE，POSIX 直接查找无扩展名的 npm
  const npmName = process.platform === 'win32' ? 'npm.cmd' : 'npm'
  const npm = join(bin, npmName)
  await writeFile(npm, process.platform === 'win32' ? '@echo off\r\nexit /b 0\r\n' : '#!/bin/sh\nexit 0\n')
  if (process.platform !== 'win32') await chmod(npm, 0o755)
  // PATH 必须用平台各自的分隔符拼接（POSIX 是 ':'，Windows 是 ';'）
  process.env.PATH = `${bin}${delimiter}${originalPath ?? ''}`
  await writeFile(join(root, 'package.json'), JSON.stringify({
    scripts: {
      typecheck: 'tsc --noEmit',
      test: 'vitest run',
      build: 'vite build'
    }
  }))
  return { root, stateFile: join(root, 'verification-state.json'), npmName }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: Error) => void
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail })
  return { promise, resolve, reject }
}

describe('VerificationService', () => {
  it.each(['{broken', 'null', '{"version":2,"policies":{},"runs":[]}', '{"version":1,"policies":{},"runs":[{}]}'])('preserves invalid storage and blocks subsequent writes and commands: %s', async (source) => {
    const { root, stateFile } = await fixture()
    await writeFile(stateFile, source)
    const runner = new FakeRunner([])
    const execute = vi.spyOn(runner, 'run')
    const service = new VerificationService(stateFile, runner)
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const discover = vi.spyOn(service, 'discover')
    await service.load()
    await expect(service.flush()).rejects.toThrow(/存储读取失败/)
    await expect(service.setPolicy(root, { autoRun: true })).rejects.toThrow(/存储读取失败/)
    await expect(service.start(root)).rejects.toThrow(/存储读取失败/)
    expect(service.getPolicy(root).autoRun).toBe(false)
    expect(await readFile(stateFile, 'utf8')).toBe(source)
    expect(discover).not.toHaveBeenCalled()
    expect(execute).not.toHaveBeenCalled()
  })

  it('reloads repaired storage after a failed first read without overwriting the bad source', async () => {
    const { root, stateFile } = await fixture()
    await writeFile(stateFile, '{broken')
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const service = new VerificationService(stateFile, new FakeRunner([]))
    await service.load()
    expect(await readFile(stateFile, 'utf8')).toBe('{broken')
    await writeFile(stateFile, JSON.stringify({ version: 1, policies: { [root]: { autoRun: true } }, runs: [] }))
    await service.load()
    expect(service.getPolicy(root).autoRun).toBe(true)
    await expect(service.flush()).resolves.toBeUndefined()
  })

  it('preserves non-missing storage read failures without publishing defaults', async () => {
    const { root, stateFile } = await fixture()
    await mkdir(stateFile)
    await writeFile(join(stateFile, 'preserved'), 'original')
    const service = new VerificationService(stateFile, new FakeRunner([]))
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    await service.load()
    await expect(service.setPolicy(root, { autoRun: true })).rejects.toThrow(/存储读取失败/)
    expect(await readFile(join(stateFile, 'preserved'), 'utf8')).toBe('original')
  })

  it('shares an actual pending load and reserves starts until a failed read settles', async () => {
    const { root, stateFile } = await fixture()
    await writeFile(stateFile, '{broken')
    const reading = deferred<string>()
    vi.mocked(fs.readFile).mockImplementationOnce(() => reading.promise)
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const service = new VerificationService(stateFile, new FakeRunner([]))
    const discover = vi.spyOn(service, 'discover')
    const loading = service.load()
    expect(service.load()).toBe(loading)
    const starting = service.start(root)
    const rejected = [
      expect(starting).rejects.toThrow(/存储读取失败/),
      expect(service.setPolicy(root, { autoRun: true })).rejects.toThrow(/存储读取失败/),
      expect(service.flush()).rejects.toThrow(/存储读取失败/)
    ]
    let finished = false
    void starting.catch(() => { finished = true })
    await Promise.resolve()
    expect(finished).toBe(false)
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    reading.resolve('{broken')
    await Promise.all([loading, ...rejected])
    expect(() => service.assertWorktreeDeletionIdle(root)).not.toThrow()
    expect(service.getPolicy(root).autoRun).toBe(false)
    expect(discover).not.toHaveBeenCalled()
    expect(await readFile(stateFile, 'utf8')).toBe('{broken')
  })

  it('retains accepted recovery state and the original source after ENOSPC, then allows an explicit flush retry', async () => {
    const { root, stateFile } = await fixture()
    const source = JSON.stringify({ version: 1,
      policies: { [root]: { autoRun: false, autoRepair: false, selectedKinds: ['test'] } },
      runs: [{ id: 'recovered', cwd: root, state: 'queued', createdAt: 1, steps: [], selectedKinds: ['test'], revision: 0 }]
    })
    await writeFile(stateFile, source)
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const writing = deferred<void>()
    vi.mocked(fs.rename).mockImplementationOnce(() => writing.promise)
    const service = new VerificationService(stateFile, new FakeRunner([]))
    const loading = service.load()
    let settled = false
    const rejected = loading.catch(error => error).finally(() => { settled = true })
    await vi.waitFor(() => expect(fs.rename).toHaveBeenCalledOnce())
    expect(service.load()).toBe(loading)
    expect(settled).toBe(false)
    expect(service.listRuns(root)[0]).toMatchObject({ id: 'recovered', state: 'interrupted', revision: 1 })
    expect(await readFile(stateFile, 'utf8')).toBe(source)

    const failure = Object.assign(new Error('disk full during recovery'), { code: 'ENOSPC' })
    writing.reject(failure)
    const error = await rejected
    expect(error).toMatchObject({ cause: failure })
    expect(service.getPolicy(root)).toMatchObject({ autoRun: false, autoRepair: false, selectedKinds: ['test'] })
    expect(await readFile(stateFile, 'utf8')).toBe(source)
    await service.load()
    expect(fs.rename).toHaveBeenCalledOnce()
    await service.flush()
    const saved = JSON.parse(await readFile(stateFile, 'utf8')) as { runs: VerificationRun[] }
    expect(saved.runs[0]).toMatchObject({ id: 'recovered', state: 'interrupted', revision: 1 })
    expect(fs.rename).toHaveBeenCalledTimes(2)
  })

  it('retains the real filesystem queue and execution slot until a failed save settles without hiding its error', async () => {
    const { root, stateFile } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([]))
    await service.load()
    const writing = deferred<void>()
    const rename = vi.mocked(fs.rename).mockImplementationOnce(() => writing.promise)
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const run = await service.start(root, { kinds: ['test'] })
    await vi.waitFor(() => expect(rename).toHaveBeenCalledOnce())
    const completion = expect(service.waitForRun(run.id)).rejects.toThrow(/存储保存失败/)
    let finished = false
    const saving = service.setPolicy(root, { autoRun: true }).then(() => { finished = true })
    await Promise.resolve()
    expect(finished).toBe(false)
    expect(rename).toHaveBeenCalledOnce()
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    expect(() => service.assertWorktreeDeletionIdle('/unrelated')).not.toThrow()
    writing.reject(Object.assign(new Error('disk full'), { code: 'ENOSPC' }))
    await Promise.all([completion, saving])
    expect(rename).toHaveBeenCalledTimes(2)
    expect(service.listRuns(root)[0].state).toBe('passed')
    expect(() => service.assertWorktreeDeletionIdle(root)).not.toThrow()
    await expect(service.waitForRun(run.id)).rejects.toThrow(/存储保存失败/)
    const saved = JSON.parse(await readFile(stateFile, 'utf8')) as { policies: Record<string, { autoRun: boolean }>; runs: VerificationRun[] }
    expect(saved.policies[resolve(root)].autoRun).toBe(true)
    expect(saved.runs[0]).toMatchObject({ id: run.id, state: 'passed' })
  })

  it('keeps failed policy changes out of memory, later run saves and automatic actions until an explicit retry', async () => {
    const { root, stateFile } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([1]))
    const original = await service.setPolicy(root, { selectedKinds: ['test'] })
    const source = await readFile(stateFile, 'utf8')
    const send = vi.fn()
    service.bind({ isAlive: () => true, send })
    const start = vi.spyOn(service, 'start')
    const repair = vi.fn(async () => null)
    service.setAutoRepairHandler(repair)
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    vi.mocked(fs.rename).mockRejectedValueOnce(new Error('disk full'))

    await expect(service.setPolicy(root, { autoRun: true, autoRepair: true })).rejects.toThrow(/存储保存失败/)
    expect(service.getPolicy(root)).toEqual(original)
    expect(await readFile(stateFile, 'utf8')).toBe(source)
    expect(send).not.toHaveBeenCalled()
    await service.handleAgentRunCompleted({ id: 'completed-agent', cwd: root, kind: 'prompt', state: 'completed', settledAt: 1 } as RunOperation)
    expect(start).not.toHaveBeenCalled()

    const run = await service.start(root)
    await service.waitForRun(run.id)
    expect(service.listRuns(root)[0].state).toBe('failed')
    expect(repair).not.toHaveBeenCalled()
    const saved = JSON.parse(await readFile(stateFile, 'utf8')) as { policies: Record<string, unknown> }
    expect(saved.policies[resolve(root)]).toEqual(original)
    await expect(service.setPolicy(root, { autoRun: true, autoRepair: true }))
      .resolves.toMatchObject({ autoRun: true, autoRepair: true })
  })

  it('merges queued policy patches after publication and snapshots subsequent run saves inside the same queue', async () => {
    const { root, stateFile } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([]))
    const original = await service.setPolicy(root, { selectedKinds: ['test'] })
    const actual = await vi.importActual<typeof import('node:fs/promises')>('node:fs/promises')
    const writing = deferred<void>()
    const rename = vi.mocked(fs.rename).mockImplementationOnce(async (...args) => {
      await writing.promise
      await actual.rename(...args)
    })
    const first = service.setPolicy(root, { autoRun: true })
    await vi.waitFor(() => expect(rename).toHaveBeenCalledTimes(2))
    expect(service.getPolicy(root)).toEqual(original)
    const second = service.setPolicy(root, { autoRepair: true, maxRepairAttempts: 3 })
    const run = await service.start(root)
    const runSave = service.flush()
    expect(rename).toHaveBeenCalledTimes(2)

    writing.resolve(undefined)
    const [firstPolicy, secondPolicy] = await Promise.all([first, second, runSave, service.waitForRun(run.id)])
    expect(firstPolicy).toMatchObject({ autoRun: true, autoRepair: false })
    expect(secondPolicy).toMatchObject({ autoRun: true, autoRepair: true, maxRepairAttempts: 3 })
    const saved = JSON.parse(await readFile(stateFile, 'utf8')) as { policies: Record<string, unknown>; runs: VerificationRun[] }
    expect(saved.policies[resolve(root)]).toEqual(secondPolicy)
    expect(service.getPolicy(root)).toEqual(secondPolicy)
    expect(saved.runs).toEqual([expect.objectContaining({ id: run.id, state: 'passed' })])
  })

  it('preserves extension fields through recovery and explicit policy saving', async () => {
    const { root, stateFile } = await fixture()
    await writeFile(stateFile, JSON.stringify({ version: 1, future: { keep: true },
      policies: { [root]: { autoRun: false, futurePolicy: 8 } },
      runs: [{ id: 'kept', cwd: root, state: 'passed', createdAt: 1, steps: [], futureRun: 'kept' }] }))
    const service = new VerificationService(stateFile, new FakeRunner([]))
    await service.load()
    await service.setPolicy(root, { autoRun: true })
    await service.shutdown()
    const saved = JSON.parse(await readFile(stateFile, 'utf8'))
    expect(saved.future).toEqual({ keep: true })
    expect(saved.policies[resolve(root)]).toMatchObject({ autoRun: true, futurePolicy: 8 })
    expect(saved.runs[0].futureRun).toBe('kept')
  })

  it('allows explicit saving after a settled failure carrying a legacy close tag', async () => {
    const { root, stateFile } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([]))
    await service.load()
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const failure = Object.assign(new Error('filesystem close unknown'), { closeUnknown: true })
    vi.mocked(fs.rename).mockRejectedValueOnce(failure)
    await expect(service.setPolicy(root, { autoRun: true })).rejects.toMatchObject({ cause: failure })
    await expect(service.setPolicy(root, { autoRun: true })).resolves.toMatchObject({ autoRun: true })
    await expect(service.flush()).resolves.toBeUndefined()
    await expect(service.shutdown()).resolves.toBeUndefined()
    expect(JSON.parse(await readFile(stateFile, 'utf8')).policies[resolve(root)].autoRun).toBe(true)
  })

  it('does not treat a command error result as proof of process close', async () => {
    const { root, stateFile } = await fixture()
    const runner = new FakeRunner([])
    vi.spyOn(runner, 'run').mockResolvedValue({ spawnError: 'unknown process exit', durationMs: 1,
      cancelled: false, timedOut: false })
    const service = new VerificationService(stateFile, runner)
    await service.start(root)
    await vi.waitFor(() => expect(service.listRuns(root)[0].state).toBe('infrastructure-error'))
    await service.flush()
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    expect(() => service.assertWorktreeDeletionIdle('/unrelated')).not.toThrow()
    await expect(service.start(root)).rejects.toThrow(/收尾尚未确认/)
    await expect(service.waitForRun('unrelated-run')).resolves.toBeUndefined()
  })

  it.each([{ closeConfirmed: true }, { spawnNotExecuted: true }] as const)('accepts a spawn error with an explicit runner receipt: %j', async (receipt) => {
    const { root, stateFile } = await fixture()
    const runner = new FakeRunner([])
    vi.spyOn(runner, 'run').mockResolvedValue({ spawnError: 'ENOENT', ...receipt,
      durationMs: 1, cancelled: false, timedOut: false })
    const service = new VerificationService(stateFile, runner)
    const run = await service.start(root)
    await service.waitForRun(run.id)
    expect(service.listRuns(root)[0].state).toBe('infrastructure-error')
    expect(() => service.assertWorktreeDeletionIdle(root)).not.toThrow()
  })

  it('joins the real command result after a failed stop request', async () => {
    const { root, stateFile } = await fixture()
    const runner = new FakeRunner([])
    const command = deferred<CommandResult>()
    const execute = vi.spyOn(runner, 'run').mockReturnValue(command.promise)
    const cancel = vi.spyOn(runner, 'cancel').mockRejectedValue(Object.assign(new Error('stop request failed'), { closeUnknown: true }))
    const service = new VerificationService(stateFile, runner)
    await service.start(root)
    await vi.waitFor(() => expect(execute).toHaveBeenCalledOnce())
    let settled = false
    const shutdown = service.shutdown().finally(() => { settled = true })
    const completed = expect(shutdown).rejects.not.toHaveProperty('closeUnknown')
    await vi.waitFor(() => expect(cancel).toHaveBeenCalledOnce())
    expect(settled).toBe(false)
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    await expect(service.setPolicy(root, { autoRun: true })).rejects.toThrow(/已关闭/)
    command.resolve({ exitCode: 0, durationMs: 1, cancelled: true, timedOut: false, closeConfirmed: true })
    await completed
    expect(() => service.assertWorktreeDeletionIdle(root)).not.toThrow()
  })

  it('closes start admission while a discovery remains physically pending', async () => {
    const { root, stateFile } = await fixture()
    const runner = new FakeRunner([])
    const execute = vi.spyOn(runner, 'run')
    const service = new VerificationService(stateFile, runner)
    const discovery = deferred<VerificationPlan>()
    vi.spyOn(service, 'discover').mockReturnValueOnce(discovery.promise)
    const starting = expect(service.start(root)).rejects.toThrow(/已关闭/)
    let settled = false
    const shutdown = service.shutdown().then(() => { settled = true })
    expect(service.shutdown()).toBe(service.shutdown())
    await Promise.resolve()
    expect(settled).toBe(false)
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    discovery.resolve({ cwd: root, discoveredAt: 1, steps: [], warnings: [] })
    await Promise.all([starting, shutdown])
    expect(execute).not.toHaveBeenCalled()
    expect(() => service.assertWorktreeDeletionIdle(root)).not.toThrow()
    await expect(service.start(root)).rejects.toThrow(/已关闭/)
  })

  it('guards starts before discovery and after pending discovery', async () => {
    const service = new VerificationService(join(tmpdir(), 'unused-verification.json'), new FakeRunner([]))
    await service.load()
    let finish!: () => void
    const discovery = vi.spyOn(service, 'discover').mockImplementation(async (cwd) => {
      await new Promise<void>((done) => { finish = done })
      return { cwd, discoveredAt: 1, steps: [], warnings: [] }
    })
    let blocked = false
    service.setMutationGuard(() => { if (blocked) throw new Error('deletion active') })
    const root = join(tmpdir(), 'project')
    const pending = service.start(root)
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    expect(() => service.assertWorktreeDeletionIdle('/other')).not.toThrow()
    await vi.waitFor(() => expect(discovery).toHaveBeenCalledOnce())
    blocked = true
    finish()
    await expect(pending).rejects.toThrow('deletion active')
    expect(() => service.assertWorktreeDeletionIdle('/other')).not.toThrow()
    await expect(service.start('/project')).rejects.toThrow('deletion active')
    expect(discovery).toHaveBeenCalledOnce()
  })

  it('revokes a pending discovery before any command or run snapshot is published', async () => {
    const { root, stateFile } = await fixture()
    const runner = new FakeRunner([])
    const execute = vi.spyOn(runner, 'run')
    const service = new VerificationService(stateFile, runner)
    await service.load()
    const plan = await service.discover(root)
    const discovery = deferred<VerificationPlan>()
    const discover = vi.spyOn(service, 'discover').mockImplementationOnce(() => discovery.promise)
    const send = vi.fn()
    service.bind({ isAlive: () => true, send })
    const controller = new AbortController()
    const pending = service.start(root, {}, controller.signal)
    const rejected = expect(pending).rejects.toMatchObject({ name: 'AbortError' })
    await vi.waitFor(() => expect(discover).toHaveBeenCalledOnce())
    controller.abort()
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    discovery.resolve(plan)
    await rejected
    expect(execute).not.toHaveBeenCalled()
    expect(send).not.toHaveBeenCalled()
    expect(service.listRuns(root)).toEqual([])
    expect(() => service.assertWorktreeDeletionIdle(root)).not.toThrow()
  })

  it('keeps a cancelled flush pending and suppresses automatic repair after it resolves', async () => {
    const { root, stateFile } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([1]))
    await service.setPolicy(root, { autoRepair: true })
    const repair = vi.fn(async () => null)
    service.setAutoRepairHandler(repair)
    const writing = deferred<void>()
    const persistence = vi.spyOn(service, 'flush').mockImplementationOnce(() => writing.promise)
    const controller = new AbortController()
    const started = await service.start(root, {}, controller.signal)
    await vi.waitFor(() => expect(persistence).toHaveBeenCalledOnce())
    expect(service.listRuns(root)[0].state).toBe('failed')
    controller.abort()
    let settled = false
    const completion = service.waitForRun(started.id).then(() => { settled = true })
    await Promise.resolve()
    expect(settled).toBe(false)
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    writing.resolve(undefined)
    await completion
    expect(repair).not.toHaveBeenCalled()
    expect(service.listRuns(root)[0].state).toBe('cancelled')
    persistence.mockRestore()
    await service.flush()
  })

  it('rechecks cancellation between steps and discards late command output', async () => {
    const { root, stateFile } = await fixture()
    const runner = new FakeRunner([])
    let lateChunk!: (chunk: CommandChunk) => void
    const execute = vi.spyOn(runner, 'run').mockImplementation(async (_id, _step, onChunk) => {
      lateChunk = onChunk
      return { exitCode: 0, durationMs: 1, cancelled: false, timedOut: false }
    })
    vi.spyOn(runner, 'cancel').mockResolvedValue(true)
    const service = new VerificationService(stateFile, runner)
    const controller = new AbortController()
    const send = vi.fn((_channel: string, update: VerificationSnapshotUpdate | VerificationLogUpdate) => {
      if ('runs' in update && update.runs[0]?.state === 'running' && update.runs[0].steps[0]?.state === 'passed') {
        controller.abort()
      }
    })
    service.bind({ isAlive: () => true, send })
    const started = await service.start(root, {}, controller.signal)
    await service.waitForRun(started.id)
    expect(execute).toHaveBeenCalledOnce()
    expect(service.listRuns(root)[0]).toMatchObject({ state: 'cancelled' })
    expect(service.listRuns(root)[0].steps.map((step) => step.state)).toEqual(['passed', 'queued', 'queued'])
    const updates = send.mock.calls.length
    lateChunk({ stream: 'stdout', text: 'late output' })
    expect(send).toHaveBeenCalledTimes(updates)
    expect(service.listRuns(root)[0].steps[0].outputTail).toBe('')
    await service.flush()
  })

  it('keeps cancelled command promises reserved until real settlement', async () => {
    const { root, stateFile } = await fixture()
    const runner = new FakeRunner([])
    let finish!: (result: CommandResult) => void
    vi.spyOn(runner, 'run').mockImplementation(() => new Promise((done) => { finish = done }))
    vi.spyOn(runner, 'cancel').mockResolvedValue(true)
    const service = new VerificationService(stateFile, runner)
    const started = await service.start(root)
    await service.cancel(started.id)
    expect(service.listRuns(root)[0].state).toBe('cancelled')
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    expect(() => service.assertWorktreeDeletionIdle('/unrelated')).not.toThrow()
    await expect(service.start(root)).rejects.toThrow(/实际结束/)
    finish({ exitCode: 0, durationMs: 1, cancelled: true, timedOut: false })
    await vi.waitFor(() => expect(() => service.assertWorktreeDeletionIdle(root)).not.toThrow())
    await service.flush()
  })

  it('retains pending repair and prevents a late cancelled repair from restarting verification', async () => {
    const { root, stateFile } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([1]))
    await service.setPolicy(root, { autoRun: true, autoRepair: true })
    const sessionPath = join(root, 'session.jsonl')
    const agentRun = { id: 'cancelled-repair', cwd: root, sessionPath, kind: 'verification-repair', state: 'completed', settledAt: 1 } as RunOperation
    let finish!: () => void
    let repairSignal: AbortSignal | undefined
    const repair = vi.fn((_run: VerificationRun, _prompt: string, signal?: AbortSignal) => {
      repairSignal = signal
      return new Promise<RunOperation>((done) => { finish = () => done(agentRun) })
    })
    service.setAutoRepairHandler(repair)
    const started = await service.start(root, { sessionPath })
    await vi.waitFor(() => expect(repair).toHaveBeenCalledOnce())
    expect(service.listRuns(root)[0].state).toBe('failed')
    await service.cancel(started.id)
    expect(repairSignal?.aborted).toBe(true)
    expect(() => service.assertWorktreeDeletionIdle(root)).toThrow(/验证/)
    finish()
    await service.waitForRun(started.id)
    expect(() => service.assertWorktreeDeletionIdle(root)).not.toThrow()
    const followup = vi.spyOn(service, 'start').mockRejectedValue(new Error('unexpected follow-up'))
    await service.handleAgentRunCompleted(agentRun)
    expect(followup).not.toHaveBeenCalled()
    await service.flush()
  })

  it('only follows the exact settled repair receipt and retains its attempt limit', async () => {
    const { root, stateFile } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([1, 1]))
    const sessionPath = join(root, 'session.jsonl')
    await service.setPolicy(root, { autoRun: true, autoRepair: true, maxRepairAttempts: 1, selectedKinds: ['test'] })
    const repair = { id: 'repair', cwd: root, sessionPath, kind: 'verification-repair', state: 'completed', settledAt: 1 } as RunOperation
    const dispatched = deferred<void>()
    const handler = vi.fn<Parameters<VerificationService['setAutoRepairHandler']>[0]>(async (_run, _prompt, _signal, _guard, register) => {
      register(repair)
      await dispatched.promise
      return repair
    })
    service.setAutoRepairHandler(handler)
    const source = await service.start(root, { sessionPath })
    await vi.waitFor(() => expect(handler).toHaveBeenCalledOnce())
    await service.handleAgentRunCompleted({ ...repair, sessionPath: join(root, 'other.jsonl') })
    await service.handleAgentRunCompleted({ ...repair, settledAt: undefined })
    expect(service.listRuns(root)).toHaveLength(1)
    const followUp = service.handleAgentRunCompleted(repair)
    dispatched.resolve(undefined)
    await followUp
    const run = service.listRuns(root, sessionPath).find(run => run.id !== source.id)
    expect(run).toMatchObject({ sourceRunId: repair.id, repairAttempt: 1, selectedKinds: ['test'] })
    await service.waitForRun(run!.id)
    await service.handleAgentRunCompleted(repair)
    expect(handler).toHaveBeenCalledOnce()
    expect(service.listRuns(root)).toHaveLength(2)
    await service.shutdown()
  })

  it('discovers exact package scripts in deterministic order', async () => {
    const { root, stateFile, npmName } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([]))
    await service.load()
    const plan = await service.discover(root)

    expect(plan.steps.map((step) => step.kind)).toEqual(['typecheck', 'test', 'build'])
    expect(plan.steps[0]).toMatchObject({ args: ['run', 'typecheck'] })
    // Windows 的 PATHEXT 后缀大小写（npm.CMD）与写入的文件名可能不一致，忽略大小写比较
    expect(plan.steps[0].executable.toLowerCase()).toBe(join(root, 'bin', npmName).toLowerCase())
  })

  it('runs steps sequentially and produces bounded repair feedback', async () => {
    const { root, stateFile } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([0, 1]))
    await service.load()
    const started = await service.start(root)

    await vi.waitFor(() => {
      expect(service.listRuns(root)[0].state).toBe('failed')
    })
    const run = service.listRuns(root)[0]
    expect(run.id).toBe(started.id)
    expect(run.steps.map((step) => step.state)).toEqual(['passed', 'failed', 'queued'])
    expect(run.repairPrompt).toContain('type error')
    expect(run.repairPrompt).toContain('不要删除、跳过或弱化现有测试')
  })

  it('persists explicit automatic verification policy', async () => {
    const { root, stateFile } = await fixture()
    const service = new VerificationService(stateFile, new FakeRunner([]))
    await service.load()
    const policy = await service.setPolicy(root, {
      autoRun: true,
      autoRepair: true,
      selectedKinds: ['typecheck', 'test']
    })

    expect(policy).toMatchObject({ autoRun: true, autoRepair: true, maxRepairAttempts: 2 })
    const reloaded = new VerificationService(stateFile, new FakeRunner([]))
    await reloaded.load()
    expect(reloaded.getPolicy(root).selectedKinds).toEqual(['typecheck', 'test'])
  })
})
