import type { HostEventSink } from '../host/event-sink'
import { access, mkdir, readFile, rename, writeFile } from 'node:fs/promises'
import { constants as fsConstants } from 'node:fs'
import { delimiter, dirname, join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { IPC_EVENTS } from '../shared/ipc'
import type {
  RunOperation,
  StartVerificationOptions,
  VerificationCommand,
  VerificationKind,
  VerificationLogUpdate,
  VerificationPlan,
  VerificationPolicy,
  VerificationRun,
  VerificationSnapshotUpdate,
  VerificationStepResult
} from '../shared/operations'
import { CommandRunner } from './command-runner'

interface VerificationFile {
  version: 1
  policies: Record<string, VerificationPolicy>
  runs: VerificationRun[]
}

const RUN_CHANNEL = IPC_EVENTS.VerificationRuns
const LOG_CHANNEL = IPC_EVENTS.VerificationLog
const KINDS: VerificationKind[] = ['typecheck', 'lint', 'test', 'build']
const MAX_RUNS = 60
const MAX_STEP_OUTPUT = 16_000
const DEFAULT_POLICY = {
  autoRun: false,
  autoRepair: false,
  maxRepairAttempts: 2,
  selectedKinds: [...KINDS]
} satisfies Omit<VerificationPolicy, 'cwd'>

function cloneRun(run: VerificationRun): VerificationRun {
  return structuredClone(run)
}

function throwIfAborted(signal?: AbortSignal): void {
  if (!signal?.aborted) return
  const error = new Error('验证已取消')
  error.name = 'AbortError'
  throw error
}

function cleanOutput(text: string): string {
  return text.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, '').replace(/\r/g, '')
}

function stepTimeout(kind: VerificationKind): number {
  return kind === 'test' || kind === 'build' ? 10 * 60_000 : 5 * 60_000
}

async function exists(path: string): Promise<boolean> {
  try {
    await access(path)
    return true
  } catch {
    return false
  }
}

async function findExecutable(names: string[]): Promise<string | null> {
  const paths = (process.env.PATH ?? '').split(delimiter).filter(Boolean)
  const suffixes = process.platform === 'win32'
    ? (process.env.PATHEXT ?? '.EXE;.CMD;.BAT').split(';')
    : ['']
  for (const name of names) {
    if (name.includes('/') || name.includes('\\')) {
      try {
        await access(name, fsConstants.X_OK)
        return name
      } catch {
        continue
      }
    }
    for (const directory of paths) {
      for (const suffix of suffixes) {
        const candidate = join(directory, process.platform === 'win32' ? `${name}${suffix}` : name)
        try {
          await access(candidate, fsConstants.X_OK)
          return candidate
        } catch {
          // Try the next PATH entry.
        }
      }
    }
  }
  return null
}

function normalizePolicy(cwd: string, value?: Partial<VerificationPolicy>): VerificationPolicy {
  const selectedKinds = Array.isArray(value?.selectedKinds)
    ? value.selectedKinds.filter((kind): kind is VerificationKind => KINDS.includes(kind as VerificationKind))
    : [...KINDS]
  return {
    cwd: resolve(cwd),
    autoRun: value?.autoRun === true,
    autoRepair: value?.autoRepair === true,
    maxRepairAttempts: Math.max(0, Math.min(3, Math.round(value?.maxRepairAttempts ?? 2))),
    selectedKinds: selectedKinds.length > 0 ? selectedKinds : [...KINDS]
  }
}

function normalizeRun(value: unknown): VerificationRun | null {
  if (!value || typeof value !== 'object') return null
  const run = value as Partial<VerificationRun>
  if (typeof run.id !== 'string' || typeof run.cwd !== 'string' || typeof run.createdAt !== 'number') {
    return null
  }
  const state = run.state === 'queued' || run.state === 'running' ? 'interrupted' : run.state
  if (!state || !Array.isArray(run.steps)) return null
  return {
    id: run.id,
    cwd: resolve(run.cwd),
    sessionPath: run.sessionPath ? resolve(run.sessionPath) : undefined,
    sourceRunId: run.sourceRunId,
    state,
    createdAt: run.createdAt,
    startedAt: run.startedAt,
    finishedAt: state === 'interrupted' ? Date.now() : run.finishedAt,
    currentStepId: state === 'interrupted' ? undefined : run.currentStepId,
    steps: run.steps.map((step) => ({
      ...step,
      state: step.state === 'running' ? 'infrastructure-error' : step.state,
      outputTail: typeof step.outputTail === 'string' ? step.outputTail : '',
      outputTruncated: step.outputTruncated === true
    })),
    selectedKinds: Array.isArray(run.selectedKinds) ? run.selectedKinds : [],
    repairAttempt: typeof run.repairAttempt === 'number' ? run.repairAttempt : 0,
    repairPrompt: run.repairPrompt,
    error: state === 'interrupted'
      ? 'Pion 在验证完成前退出；可以重新运行验证。'
      : run.error,
    revision: typeof run.revision === 'number' ? run.revision + (state === 'interrupted' ? 1 : 0) : 0
  }
}

export class VerificationService {
  private readonly runner: CommandRunner
  private readonly runs = new Map<string, VerificationRun>()
  private readonly policies = new Map<string, VerificationPolicy>()
  private readonly activeByCwd = new Map<string, string>()
  private readonly executions = new Map<string, { cwd: string; controller: AbortController; settled: Promise<void> }>()
  private readonly cancellations = new Map<string, Promise<VerificationRun>>()
  private pendingStarts = 0
  private closing = false
  private shutdownPromise?: Promise<void>
  private readonly pending = new Set<Promise<unknown>>()

  private admit<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closing) return Promise.reject(new Error('验证服务正在关闭'))
    let resolve!: (value: T | PromiseLike<T>) => void
    let reject!: (error: unknown) => void
    const pending = new Promise<T>((yes, no) => { resolve = yes; reject = no })
    this.pending.add(pending)
    void pending.then(() => this.pending.delete(pending), () => this.pending.delete(pending))
    try { resolve(operation()) } catch (error) { reject(error) }
    return pending
  }

  private assertOpen(): void { if (this.closing) throw new Error('验证服务正在关闭') }

  shutdown(): Promise<void> {
    if (this.shutdownPromise) return this.shutdownPromise
    this.closing = true
    this.sink = null
    if (this.writeTimer) { clearTimeout(this.writeTimer); this.writeTimer = null }
    // Publish before any cancellation callback can synchronously re-enter.
    this.shutdownPromise = Promise.resolve().then(async () => {
      this.loading ??= this.loadStorage()
      const cancellations = [...this.executions.keys()].map(id => this.cancelAdmitted(id))
      const results = await Promise.allSettled(cancellations)
      while (this.pending.size) await Promise.allSettled([...this.pending])
      await this.loading
      await Promise.allSettled([...this.executions.values()].map(execution => execution.settled))
      await Promise.allSettled([...this.cancellations.values()])
      await this.flushAdmitted()
      const failed = results.find((result): result is PromiseRejectedResult => result.status === 'rejected')
      if (failed) throw failed.reason
      if (this.commandExitUnconfirmed) throw new Error('验证命令实际收尾尚未确认')
    })
    for (const execution of this.executions.values()) execution.controller.abort()
    return this.shutdownPromise
  }
  private commandExitUnconfirmed = false
  private mutationGuard?: () => void

  setMutationGuard(guard: () => void): void { this.mutationGuard = guard }

  assertWorktreeDeletionIdle(_cwd: string): void {
    // Deliberately conservative across all projects, including cancelled runs
    // whose command/repair promise has not actually settled.
    if (this.commandExitUnconfirmed || this.pendingStarts || this.executions.size || this.activeByCwd.size
      || [...this.runs.values()].some((run) => run.state === 'queued' || run.state === 'running')) {
      throw new Error('验证操作尚未结束，不能删除工作树')
    }
  }
  private readonly planCache = new Map<string, VerificationPlan>()
  private readonly autoRepairAgentAttempts = new Map<string, { attempt: number; signal?: AbortSignal }>()
  private autoRepairHandler?: (run: VerificationRun, prompt: string, signal?: AbortSignal) => Promise<RunOperation | null>
  private sink: HostEventSink | null = null
  private loading?: Promise<void>
  private storageError?: Error
  private logSequence = 0
  private writeTimer: ReturnType<typeof setTimeout> | null = null
  private writeQueue: Promise<void> = Promise.resolve()

  constructor(readonly filePath: string, runner = new CommandRunner()) {
    this.filePath = resolve(filePath)
    this.runner = runner
  }

  bind(sink: HostEventSink): void {
    if (this.closing) return
    this.sink = sink
  }

  unbind(sink: HostEventSink): void {
    if (this.sink === sink) this.sink = null
  }

  setAutoRepairHandler(
    handler: (run: VerificationRun, prompt: string, signal?: AbortSignal) => Promise<RunOperation | null>
  ): void {
    this.autoRepairHandler = handler
  }

  load(): Promise<void> {
    if (this.closing) return Promise.reject(new Error('验证服务正在关闭'))
    return this.loading ??= this.admit(() => this.loadStorage())
  }

  private async loadStorage(): Promise<void> {
    try {
      let source: string
      try { source = await readFile(this.filePath, 'utf8') } catch (error) {
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') return
        throw error
      }
      const parsed = JSON.parse(source) as Partial<VerificationFile> | null
      if (!parsed || parsed.version !== 1 || !parsed.policies || typeof parsed.policies !== 'object'
        || Array.isArray(parsed.policies) || !Array.isArray(parsed.runs)) throw new Error('验证文件格式无效')
      const policies = new Map<string, VerificationPolicy>()
      const runs = new Map<string, VerificationRun>()
      for (const [cwd, policy] of Object.entries(parsed.policies)) {
        if (!policy || typeof policy !== 'object' || Array.isArray(policy)) throw new Error('验证策略无效')
        policies.set(resolve(cwd), normalizePolicy(cwd, policy))
      }
      for (const value of parsed.runs) {
        const run = normalizeRun(value)
        if (!run || runs.has(run.id)) throw new Error('验证记录无效或重复')
        runs.set(run.id, run)
      }
      for (const [cwd, policy] of policies) this.policies.set(cwd, policy)
      for (const [id, run] of runs) this.runs.set(id, run)
    } catch {
      this.storageError = new Error('验证存储读取失败，已保留原文件并停止后续写入')
      console.error('[pion] verification storage unavailable:', this.storageError)
      return
    }
    try { await this.persist() } catch {
      this.storageError = new Error('验证存储保存失败，已停止后续写入并保留现场')
      console.error('[pion] verification storage unavailable:', this.storageError)
    }
  }

  discover(cwd: string, force = false): Promise<VerificationPlan> {
    return this.admit(() => this.discoverAdmitted(cwd, force))
  }

  private async discoverAdmitted(cwd: string, force: boolean): Promise<VerificationPlan> {
    const root = resolve(cwd)
    const cached = this.planCache.get(root)
    if (!force && cached && Date.now() - cached.discoveredAt < 30_000) return structuredClone(cached)

    const steps: VerificationCommand[] = []
    const warnings: string[] = []
    let packageManager: string | undefined
    const packageFile = join(root, 'package.json')
    if (await exists(packageFile)) {
      try {
        const manifest = JSON.parse(await readFile(packageFile, 'utf8')) as {
          scripts?: Record<string, unknown>
          packageManager?: string
        }
        const requested = manifest.packageManager?.split('@')[0]
        const preferred = requested
          ? [requested]
          : await exists(join(root, 'pnpm-lock.yaml'))
            ? ['pnpm', 'npm', 'yarn', 'bun']
            : await exists(join(root, 'yarn.lock'))
              ? ['yarn', 'npm', 'pnpm', 'bun']
              : await exists(join(root, 'bun.lockb')) || await exists(join(root, 'bun.lock'))
                ? ['bun', 'npm', 'pnpm', 'yarn']
                : ['npm', 'pnpm', 'yarn', 'bun']
        const executable = await findExecutable(preferred)
        if (executable) {
          // Windows 上解析到的是 npm.CMD / bun.exe，先去掉扩展名再做大小写不敏感匹配
          const resolvedName = executable.toLowerCase().replace(/\.(exe|cmd|bat|com)$/, '')
          packageManager = preferred.find((name) => resolvedName.endsWith(name))
            ?? requested
            ?? 'package-manager'
          for (const kind of KINDS) {
            if (typeof manifest.scripts?.[kind] !== 'string') continue
            steps.push({
              id: `package:${kind}`,
              kind,
              label: kind,
              executable,
              args: ['run', kind],
              cwd: root,
              source: `package.json#scripts.${kind}`,
              timeoutMs: stepTimeout(kind)
            })
          }
        } else {
          warnings.push('发现 package.json，但 PATH 中没有可用的 npm / pnpm / yarn / bun。')
        }
      } catch (error) {
        warnings.push(`无法读取 package.json：${error instanceof Error ? error.message : String(error)}`)
      }
    }

    if (await exists(join(root, 'go.mod'))) {
      const go = await findExecutable(['go'])
      if (go) {
        if (!steps.some((step) => step.kind === 'lint')) steps.push({
          id: 'go:vet', kind: 'lint', label: 'go vet', executable: go,
          args: ['vet', './...'], cwd: root, source: 'go.mod', timeoutMs: stepTimeout('lint')
        })
        if (!steps.some((step) => step.kind === 'test')) steps.push({
          id: 'go:test', kind: 'test', label: 'go test', executable: go,
          args: ['test', './...'], cwd: root, source: 'go.mod', timeoutMs: stepTimeout('test')
        })
        if (!steps.some((step) => step.kind === 'build')) steps.push({
          id: 'go:build', kind: 'build', label: 'go build', executable: go,
          args: ['build', './...'], cwd: root, source: 'go.mod', timeoutMs: stepTimeout('build')
        })
      }
    }

    if (await exists(join(root, 'Cargo.toml'))) {
      const cargo = await findExecutable(['cargo'])
      if (cargo) {
        if (!steps.some((step) => step.kind === 'typecheck')) steps.push({
          id: 'cargo:check', kind: 'typecheck', label: 'cargo check', executable: cargo,
          args: ['check', '--all-targets'], cwd: root, source: 'Cargo.toml', timeoutMs: stepTimeout('typecheck')
        })
        if (!steps.some((step) => step.kind === 'test')) steps.push({
          id: 'cargo:test', kind: 'test', label: 'cargo test', executable: cargo,
          args: ['test'], cwd: root, source: 'Cargo.toml', timeoutMs: stepTimeout('test')
        })
        if (!steps.some((step) => step.kind === 'build')) steps.push({
          id: 'cargo:build', kind: 'build', label: 'cargo build', executable: cargo,
          args: ['build'], cwd: root, source: 'Cargo.toml', timeoutMs: stepTimeout('build')
        })
      }
    }

    steps.sort((left, right) => KINDS.indexOf(left.kind) - KINDS.indexOf(right.kind))
    const plan = { cwd: root, discoveredAt: Date.now(), packageManager, steps, warnings }
    this.planCache.set(root, plan)
    return structuredClone(plan)
  }

  getPolicy(cwd: string): VerificationPolicy {
    const root = resolve(cwd)
    return structuredClone(this.policies.get(root) ?? normalizePolicy(root, DEFAULT_POLICY))
  }

  setPolicy(cwd: string, updates: Partial<Omit<VerificationPolicy, 'cwd'>>): Promise<VerificationPolicy> {
    return this.admit(() => this.setPolicyAdmitted(cwd, updates))
  }

  private async setPolicyAdmitted(cwd: string, updates: Partial<Omit<VerificationPolicy, 'cwd'>>): Promise<VerificationPolicy> {
    await (this.loading ??= this.loadStorage())
    this.assertOpen()
    if (this.storageError) throw this.storageError
    const root = resolve(cwd)
    const policy = normalizePolicy(root, { ...this.getPolicy(root), ...updates })
    this.policies.set(root, policy)
    await this.flushAdmitted()
    return structuredClone(policy)
  }

  listRuns(cwd?: string, sessionPath?: string): VerificationRun[] {
    const root = cwd ? resolve(cwd) : undefined
    const session = sessionPath ? resolve(sessionPath) : undefined
    return [...this.runs.values()]
      .filter((run) => !root || run.cwd === root)
      .filter((run) => !session || run.sessionPath === session)
      .sort((left, right) => right.createdAt - left.createdAt)
      .slice(0, 30)
      .map(cloneRun)
  }

  start(cwd: string, options: StartVerificationOptions = {}, signal?: AbortSignal): Promise<VerificationRun> {
    return this.admit(() => this.startAdmitted(cwd, options, signal))
  }

  private async startAdmitted(cwd: string, options: StartVerificationOptions, signal?: AbortSignal): Promise<VerificationRun> {
    this.assertOpen()
    throwIfAborted(signal)
    this.mutationGuard?.()
    throwIfAborted(signal)
    if (this.commandExitUnconfirmed) throw new Error('验证命令实际收尾尚未确认')
    this.pendingStarts += 1
    try {
      await (this.loading ??= this.loadStorage())
      this.assertOpen()
      throwIfAborted(signal)
      if (this.storageError) throw this.storageError
      this.mutationGuard?.()
      return await this.startReserved(cwd, options, signal)
    } finally { this.pendingStarts -= 1 }
  }

  private async startReserved(cwd: string, options: StartVerificationOptions, signal?: AbortSignal): Promise<VerificationRun> {
    const root = resolve(cwd)
    let ownedRun: VerificationRun | undefined
    const onAbort = (): void => {
      if (ownedRun) void this.cancelAdmitted(ownedRun.id).catch((error) => {
        console.error('[pion] verification cancellation failed:', error)
      })
    }
    signal?.addEventListener('abort', onAbort, { once: true })
    try {
      throwIfAborted(signal)
      const activeId = this.activeByCwd.get(root)
      if (activeId) {
        const active = this.runs.get(activeId)
        if (active && (active.state === 'queued' || active.state === 'running')) return cloneRun(active)
      }
      if ([...this.executions.values()].some((execution) => execution.cwd === root)) throw new Error('此前验证尚未实际结束')
      const plan = await this.discover(root, true)
      this.assertOpen()
      throwIfAborted(signal)
      this.mutationGuard?.()
      throwIfAborted(signal)
      const concurrentId = this.activeByCwd.get(root)
      if (concurrentId) {
        const concurrent = this.runs.get(concurrentId)
        if (concurrent && (concurrent.state === 'queued' || concurrent.state === 'running')) return cloneRun(concurrent)
      }
      if ([...this.executions.values()].some((execution) => execution.cwd === root)) throw new Error('此前验证尚未实际结束')
      const policy = this.getPolicy(root)
      const selectedKinds = options.kinds?.length ? options.kinds : policy.selectedKinds
      const selected = plan.steps.filter((step) => selectedKinds.includes(step.kind))
      if (selected.length === 0) throw new Error('项目中没有发现可运行的验证命令')

      const run: VerificationRun = {
        id: randomUUID(),
        cwd: root,
        sessionPath: options.sessionPath ? resolve(options.sessionPath) : undefined,
        sourceRunId: options.sourceRunId,
        state: 'queued',
        createdAt: Date.now(),
        steps: selected.map((step): VerificationStepResult => ({
          ...step,
          state: 'queued',
          outputTail: '',
          outputTruncated: false
        })),
        selectedKinds: [...new Set(selected.map((step) => step.kind))],
        repairAttempt: Math.max(0, options.repairAttempt ?? 0),
        revision: 0
      }
      // Reserve the identity, signal and actual execution before publishing any
      // snapshot: a progress callback can synchronously revoke this start.
      ownedRun = run
      this.runs.set(run.id, run)
      this.activeByCwd.set(root, run.id)
      const controller = new AbortController()
      const settled = Promise.resolve().then(() => this.execute(run.id, controller.signal)).catch(async (error: unknown) => {
        if (run.state !== 'cancelled' && !signal?.aborted) {
          run.state = 'infrastructure-error'
          run.error = error instanceof Error ? error.message : String(error)
          run.finishedAt = Date.now()
          const current = run.steps.find((step) => step.id === run.currentStepId)
          if (current?.state === 'running') {
            current.state = 'infrastructure-error'
            current.error = run.error
            current.finishedAt = run.finishedAt
          }
          run.currentStepId = undefined
          run.revision += 1
          this.changed(run)
        }
        await this.flushAdmitted()
      }).finally(async () => {
        try {
          const cancellation = this.cancellations.get(run.id)
          if (cancellation) await cancellation
        } finally {
          signal?.removeEventListener('abort', onAbort)
          this.executions.delete(run.id)
          if (this.activeByCwd.get(root) === run.id) this.activeByCwd.delete(root)
        }
      })
      this.executions.set(run.id, { cwd: root, controller, settled })
      void settled.catch((error) => { console.error('[pion] verification cleanup failed:', error) })
      this.trimRuns()
      this.changed(run)
      return cloneRun(run)
    } catch (error) {
      if (!ownedRun) throwIfAborted(signal)
      throw error
    } finally {
      if (!ownedRun) signal?.removeEventListener('abort', onAbort)
    }
  }

  /** Main-process barrier; terminal snapshots alone do not settle execution. */
  async waitForRun(runId: string): Promise<void> {
    await this.executions.get(runId)?.settled
    if (this.commandExitUnconfirmed) throw new Error('验证命令实际收尾尚未确认')
  }

  async rerun(runId: string): Promise<VerificationRun> {
    const source = this.runs.get(runId)
    if (!source) throw new Error('验证记录不存在')
    return this.start(source.cwd, {
      kinds: source.selectedKinds,
      sessionPath: source.sessionPath,
      sourceRunId: source.sourceRunId,
      repairAttempt: source.repairAttempt
    })
  }

  cancel(runId: string): Promise<VerificationRun> {
    if (this.closing) {
      // Other producers may join cancellation of already-owned work during global drain.
      const pending = this.cancellations.get(runId)
      if (pending) return pending
      if (this.executions.has(runId)) return this.cancelAdmitted(runId)
      const run = this.runs.get(runId)
      if (run && run.state !== 'queued' && run.state !== 'running') return Promise.resolve(cloneRun(run))
      return Promise.reject(new Error('验证服务正在关闭'))
    }
    return this.admit(() => this.cancelAdmitted(runId))
  }

  private async cancelAdmitted(runId: string): Promise<VerificationRun> {
    const pending = this.cancellations.get(runId)
    if (pending) return pending
    const run = this.runs.get(runId)
    if (!run) throw new Error('验证记录不存在')
    if (run.state === 'cancelled' || (run.state !== 'queued' && run.state !== 'running' && !this.executions.has(runId))) return cloneRun(run)
    run.state = 'cancelled'
    run.finishedAt = Date.now()
    run.revision += 1
    this.executions.get(runId)?.controller.abort()
    const current = run.currentStepId
    const cancellation = Promise.resolve().then(async () => {
      if (current) await this.runner.cancel(`${run.id}:${current}`)
      await this.flushAdmitted()
      return cloneRun(run)
    }).catch((error: unknown) => {
      this.commandExitUnconfirmed = true
      throw error
    }).finally(() => { this.cancellations.delete(runId) })
    this.cancellations.set(runId, cancellation)
    // Keep activeByCwd/executions until the command, persistence and repair
    // promises, including an in-flight cancellation request, actually settle.
    this.changed(run)
    return cancellation
  }

  handleAgentRunCompleted(run: RunOperation): Promise<void> {
    if (this.closing) return Promise.resolve()
    return this.admit(() => this.handleAgentRunCompletedAdmitted(run))
  }

  private async handleAgentRunCompletedAdmitted(run: RunOperation): Promise<void> {
    if (this.closing) return
    const repair = this.autoRepairAgentAttempts.get(run.id)
    this.autoRepairAgentAttempts.delete(run.id)
    const policy = this.getPolicy(run.cwd)
    if (repair?.signal?.aborted || !policy.autoRun || run.state !== 'completed') return
    const repairAttempt = repair?.attempt ?? 0
    try {
      await this.start(run.cwd, {
        kinds: policy.selectedKinds,
        sessionPath: run.sessionPath,
        sourceRunId: run.id,
        repairAttempt
      })
    } catch (error) {
      console.error('[pion] automatic verification could not start:', error)
    }
  }

  private async execute(runId: string, signal?: AbortSignal): Promise<void> {
    const run = this.runs.get(runId)
    if (!run) return
    const cancelled = (): boolean => this.closing || signal?.aborted === true || run.state === 'cancelled'
    if (cancelled()) { await this.flushAdmitted(); return }
    if (run.state !== 'queued') return
    run.state = 'running'
    run.startedAt = Date.now()
    run.revision += 1
    this.changed(run)

    for (const step of run.steps) {
      if (cancelled() || run.state !== 'running') break
      step.state = 'running'
      step.startedAt = Date.now()
      run.currentStepId = step.id
      run.revision += 1
      this.changed(run)
      if (cancelled()) { step.state = 'cancelled'; break }
      this.mutationGuard?.()
      if (cancelled()) { step.state = 'cancelled'; break }
      const result = await this.runner.run(`${run.id}:${step.id}`, step, (chunk) => {
        if (cancelled() || this.runs.get(runId) !== run || step.state !== 'running') return
        const text = cleanOutput(chunk.text)
        if (!text) return
        const combined = `${step.outputTail}${text}`
        step.outputTruncated ||= combined.length > MAX_STEP_OUTPUT
        step.outputTail = combined.slice(-MAX_STEP_OUTPUT)
        const update: VerificationLogUpdate = {
          runId: run.id,
          stepId: step.id,
          sequence: ++this.logSequence,
          stream: chunk.stream,
          text
        }
        const sink = this.sink
        if (sink?.isAlive() && this.sink === sink) sink.send(LOG_CHANNEL, update)
      }).catch((error: unknown) => {
        // A custom runner rejection is not evidence of child-process close.
        this.commandExitUnconfirmed = true
        throw error
      })
      // Custom runners may return on error without the local child/stdio close receipt.
      if (result.spawnError && result.closeReceipt?.boundary !== 'child-and-stdio-closed') this.commandExitUnconfirmed = true
      step.finishedAt = Date.now()
      step.durationMs = result.durationMs
      step.exitCode = result.exitCode
      step.signal = result.signal
      if (result.cancelled || cancelled()) {
        step.state = 'cancelled'
        run.state = 'cancelled'
        break
      }
      if (result.spawnError || result.timedOut) {
        step.state = 'infrastructure-error'
        step.error = result.spawnError ?? `超过 ${Math.round(step.timeoutMs / 1000)} 秒超时`
        run.state = 'infrastructure-error'
        run.error = step.error
        break
      }
      if (result.exitCode !== 0) {
        step.state = 'failed'
        run.state = 'failed'
        break
      }
      step.state = 'passed'
      run.revision += 1
      this.changed(run)
    }

    if (cancelled()) run.state = 'cancelled'
    else if (run.state === 'running') run.state = 'passed'
    run.finishedAt = Date.now()
    run.currentStepId = undefined
    if (run.state === 'failed') run.repairPrompt = this.buildRepairPrompt(run)
    run.revision += 1
    this.changed(run)
    await this.flushAdmitted()
    if (cancelled()) return

    const policy = this.getPolicy(run.cwd)
    if (
      run.state === 'failed'
      && policy.autoRepair
      && run.repairAttempt < policy.maxRepairAttempts
      && run.repairPrompt
      && this.autoRepairHandler
    ) {
      try {
        this.mutationGuard?.()
        if (cancelled()) return
        const agentRun = await this.autoRepairHandler(cloneRun(run), run.repairPrompt, signal)
        // Retain the real repair identity even if it returns after revocation;
        // its eventual completion must not restart an automatic verify loop.
        if (agentRun) this.autoRepairAgentAttempts.set(agentRun.id, { attempt: run.repairAttempt + 1, signal })
      } catch (error) {
        console.error('[pion] automatic verification repair could not start:', error)
      }
    }
  }

  private buildRepairPrompt(run: VerificationRun): string {
    const failed = run.steps.find((step) => step.state === 'failed')
    const diagnostics = failed?.outputTail.slice(-8_000) ?? '没有捕获到命令输出。'
    return [
      '自动验证失败，请修复实现并重新运行相关验证。',
      failed ? `失败步骤：${failed.label}（${failed.executable} ${failed.args.join(' ')}）` : '验证步骤失败。',
      '不要删除、跳过或弱化现有测试来掩盖失败；先定位根因，完成最小修复。',
      '验证输出：',
      '```text',
      diagnostics,
      '```'
    ].join('\n\n')
  }

  private changed(run: VerificationRun): void {
    const update: VerificationSnapshotUpdate = { runs: [cloneRun(run)] }
    const sink = this.sink
    if (sink?.isAlive() && this.sink === sink) sink.send(RUN_CHANNEL, update)
    this.scheduleWrite()
  }

  private trimRuns(): void {
    const sorted = [...this.runs.values()].sort((left, right) => left.createdAt - right.createdAt)
    while (sorted.length > MAX_RUNS) {
      const victim = sorted.shift()
      if (victim && victim.state !== 'running' && victim.state !== 'queued' && !this.executions.has(victim.id)) this.runs.delete(victim.id)
    }
  }

  private scheduleWrite(): void {
    if (this.closing || this.writeTimer) return
    this.writeTimer = setTimeout(() => {
      this.writeTimer = null
      void this.flush().catch(error => console.error('[pion] verification write failed:', error))
    }, 250)
  }

  flush(): Promise<void> {
    return this.admit(() => this.flushAdmitted())
  }

  private flushAdmitted(): Promise<void> {
    if (this.writeTimer) {
      clearTimeout(this.writeTimer)
      this.writeTimer = null
    }
    return this.loading ? this.loading.then(() => this.persist()) : this.persist()
  }

  private persist(): Promise<void> {
    if (this.storageError) return Promise.reject(this.storageError)
    const target = this.filePath
    const temp = `${target}.${randomUUID()}.tmp`
    const payload: VerificationFile = {
      version: 1,
      policies: Object.fromEntries(this.policies),
      runs: [...this.runs.values()].sort((left, right) => left.createdAt - right.createdAt)
    }
    const serialized = `${JSON.stringify(payload, null, 2)}\n`
    const write = this.writeQueue.then(async () => {
      if (this.storageError) throw this.storageError
      await mkdir(dirname(target), { recursive: true })
      await writeFile(temp, serialized, 'utf8')
      await rename(temp, target)
    })
    this.writeQueue = write.catch((error) => {
      this.storageError ??= new Error('验证存储写入或关闭未核验，保留原文件和暂存文件', { cause: error })
      console.error('[pion] failed to persist verification state:', error)
    })
    return write
  }
}
