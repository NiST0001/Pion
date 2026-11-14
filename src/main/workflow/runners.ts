import { RpcClient } from '@earendil-works/pi-coding-agent'
import { constants } from 'node:fs'
import { open } from 'node:fs/promises'
import { dirname, isAbsolute, join, resolve, sep } from 'node:path'
import type { Duplex } from 'node:stream'
import type { AgentRuntimeFactory } from '../../host/agent-runtime'
import type { attachPolicyOwnerPipe } from '../../host/policy-pipe'
import type { PolicyExecutionRequest } from '../../shared/desktop-protocol/policy-runtime'
import type { VerificationRun } from '../../shared/operations'
import type { VerificationService } from '../verification'
import { prepareProcessStart, stopWithProcessExit, stopWithProcessExitBarrier } from '../process-exit'
import { ACTIVE_VERIFICATION, MAX_ACTIVE_WORKERS, WORKER_TIMEOUT_MS } from './constants'
import { clip } from './utils'
import type {
  WorkflowVerificationResult,
  WorkflowVerificationRunner,
  WorkflowWorkerInput,
  WorkflowWorkerResult,
  WorkflowWorkerRunner
} from './types'

function hasUnknownClose(error: unknown): boolean {
  return (error as { closeUnknown?: unknown } | null)?.closeUnknown === true
}

function workerTools(role: WorkflowWorkerInput['role']): string {
  return role === 'implementer'
    ? 'read,grep,find,ls,write,edit'
    : 'read,grep,find,ls'
}

function assistantText(message: unknown): string {
  if (!message || typeof message !== 'object') return ''
  const content = (message as { content?: unknown }).content
  if (typeof content === 'string') return content
  if (!Array.isArray(content)) return ''
  return content
    .filter((part): part is { type?: string; text?: string } => Boolean(part && typeof part === 'object'))
    .filter((part) => part.type === 'text' && typeof part.text === 'string')
    .map((part) => part.text ?? '')
    .join('\n')
}

function respondToUi(client: RpcClient, id: string, value: string): void {
  const process = (client as unknown as {
    process?: { stdin?: { destroyed?: boolean; writable?: boolean; write(value: string): unknown } } | null
  }).process
  const stdin = process?.stdin
  if (!stdin || stdin.destroyed || stdin.writable === false) return
  stdin.write(`${JSON.stringify({ type: 'extension_ui_response', id, value })}\n`)
}

type WorkflowPolicyPort = ReturnType<typeof attachPolicyOwnerPipe>
interface WorkflowRunnerOptions {
  runtimeFactory: AgentRuntimeFactory & { didNotSpawn?(client: RpcClient): boolean }
  sdkAgentDir: string
  attachPolicyPipe(stream: Duplex, options: { cwd: string; assertCurrent(): void; authorize(request: PolicyExecutionRequest): Promise<() => void> }): WorkflowPolicyPort
}

/** Isolated Pi runner. Explicit CLI flags disable discovered extensions, skills and project resources. */
export class PiWorkflowWorkerRunner implements WorkflowWorkerRunner {
  private readonly clients = new Map<string, { cwd: string; cancel: () => void; stop: () => Promise<void> }>()

  constructor(private readonly permissionExtensionPath: () => Promise<string>, private readonly options?: WorkflowRunnerOptions) {}

  assertWorktreeDeletionIdle(cwd: string): void {
    const target = resolve(cwd)
    if ([...this.clients.values()].some((worker) => worker.cwd === target
      || worker.cwd.startsWith(`${target}${sep}`) || target.startsWith(`${worker.cwd}${sep}`))) {
      throw new Error('Agent 进程或收尾尚未确认，工作树已保留')
    }
  }

  async run(input: WorkflowWorkerInput, onProgress: (message: string) => void): Promise<WorkflowWorkerResult> {
    if (this.clients.has(input.id)) throw new Error('此 worker 的操作或收尾仍被保留')
    this.assertWorktreeDeletionIdle(input.cwd)
    if (this.clients.size >= MAX_ACTIVE_WORKERS) throw new Error('多 Agent 并发上限为 2，请等待当前 worker 完成')
    const deadline = Date.now() + WORKER_TIMEOUT_MS
    let client: RpcClient | undefined
    let operationError: Error | undefined
    let rejectFailure!: (error: Error) => void
    const failure = new Promise<never>((_resolve, reject) => { rejectFailure = reject })
    void failure.catch(() => undefined)
    const fail = (error: Error): void => {
      if (operationError) return
      operationError = error
      rejectFailure(error)
    }
    const timeoutError = (): Error => new Error(`Timeout waiting for Agent completion. Stderr: ${client?.getStderr() ?? ''}`)
    const check = (): void => {
      if (!operationError && Date.now() >= deadline) fail(timeoutError())
      if (operationError) throw operationError
    }
    const pending = new Set<Promise<unknown>>()
    const track = <T>(promise: Promise<T>): Promise<T> => {
      pending.add(promise)
      void promise.then(() => pending.delete(promise), () => pending.delete(promise))
      return promise
    }
    const wait = async <T>(effect: () => Promise<T>): Promise<T> => {
      // A rejected race stops admission, while the original effect retains its
      // reservation until it actually settles.
      check()
      const result = await Promise.race([track(effect()), failure])
      check()
      return result
    }
    let stopWait: Promise<void> | undefined
    let cleanedUp: Promise<void> | undefined
    let startInvoked = false
    let port: WorkflowPolicyPort | undefined
    const neverSpawned = (): boolean => !startInvoked || this.options?.runtimeFactory.didNotSpawn?.(client!) === true
    let policyExit: Promise<void> | undefined
    const confirmPolicyExit = (): Promise<void> => policyExit ??= (async () => {
      if (port) await port.confirmProcessExit()
      else if (!neverSpawned()) throw new Error('工作流策略管道未确认')
    })()
    const stop = (): Promise<void> => {
      const target = client
      // A preparation-stage cancellation must not cache a no-client stop.
      if (!target) return Promise.resolve()
      // SDK start spawns synchronously, before its initialization await. Do not
      // wait for start's promise here: it can remain pending indefinitely.
      return stopWait ??= stopWithProcessExit(target, !neverSpawned())
        .then(confirmPolicyExit).finally(() => { stopWait = undefined })
    }
    const operation = {
      cwd: resolve(input.cwd),
      cancel: () => {
        if (operationError || this.clients.get(input.id) !== operation) return
        const error = new Error('Agent 已取消')
        error.name = 'AbortError'
        fail(error)
        // Abort is best effort and never delays stop, but its actual RPC still
        // retains the reservation alongside preparation/start/prompt/state.
        if (client && startInvoked) {
          try { track(client.abort()) } catch { /* Stop still owns process cleanup. */ }
        }
      },
      stop
    }
    const cleanup = (): Promise<void> => {
      if (!cleanedUp) {
        cleanedUp = (async () => {
          // The bounded stop wait may expire; actual cleanup keeps owning the
          // id/cwd/capacity until the shared barrier and original RPCs settle.
          if (client) {
            await stopWithProcessExitBarrier(client, !neverSpawned())
            await confirmPolicyExit()
          }
          while (pending.size > 0) await Promise.allSettled([...pending])
          if (this.clients.get(input.id) === operation) this.clients.delete(input.id)
        })()
        void cleanedUp.catch(() => undefined)
      }
      return cleanedUp
    }
    // Preparation counts toward both concurrency and the operation deadline.
    this.clients.set(input.id, operation)
    const onAbort = (): void => operation.cancel()
    input.signal?.addEventListener('abort', onAbort, { once: true })
    if (input.signal?.aborted) operation.cancel()
    const timer = setTimeout(() => fail(timeoutError()), Math.max(0, deadline - Date.now()))
    let output = ''
    let stopReason = ''
    let errorMessage = ''
    let sawFinalMessage = false
    let dispatched = false
    let disposition: Awaited<ReturnType<RpcClient['prompt']>> | undefined
    let active = false
    let settled = false
    let complete!: () => void
    const completion = new Promise<void>((resolve) => { complete = resolve })
    const finishIfReady = (): void => {
      // A handled input may still have started independent extension work.
      if (dispatched && !active && (settled || disposition === 'handled')) complete()
    }
    const record = (message: { content?: unknown; stopReason?: string; errorMessage?: string }): void => {
      output = assistantText(message)
      stopReason = message.stopReason ?? ''
      errorMessage = message.errorMessage ?? ''
    }
    let primaryFailure: unknown
    let failed = false
    let unsubscribe = (): void => {}
    try {
      const extensionPath = await wait(() => this.permissionExtensionPath())
      check()
      const options = this.options
      if (!options || !isAbsolute(options.sdkAgentDir)) throw new Error('工作流 Node runtime 尚未接线')
      const entry = options.runtimeFactory.cliPath()
      client = options.runtimeFactory.createClient({
        cliPath: entry,
        onHostPipe: (stream) => {
          if (port) throw new Error('工作流策略管道重复')
          port = options.attachPolicyPipe(stream, {
            cwd: input.cwd,
            assertCurrent: () => {
              check()
              if (this.clients.get(input.id) !== operation) throw new Error('工作流 owner 已退休')
            },
            authorize: async (request) => {
              const risks = request.permission?.risks
              // Missing risk evidence must not grant a role execution.
              if (!Array.isArray(risks) || risks.length !== 0) throw new Error('工作流风险凭证不可用或请求包含风险')
              let handle: Awaited<ReturnType<typeof open>> | undefined
              let bytes: Buffer
              try {
                handle = await open(input.permissionConfigPath, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0))
                const stat = await handle.stat()
                if (!stat.isFile() || stat.size > 65536) throw new Error('工作流策略文件无效')
                const buffer = Buffer.alloc(65537)
                let size = 0
                while (size < buffer.length) {
                  const read = await handle.read(buffer, size, buffer.length - size, size)
                  if (read.bytesRead === 0) break
                  size += read.bytesRead
                }
                if (size > 65536) throw new Error('工作流策略文件过大')
                const after = await handle.stat()
                if (size !== stat.size || after.size !== stat.size || after.ino !== stat.ino || after.dev !== stat.dev || after.mtimeMs !== stat.mtimeMs || after.ctimeMs !== stat.ctimeMs) throw new Error('工作流策略读取期间发生变化')
                bytes = buffer.subarray(0, size)
              } finally {
                if (handle) await handle.close()
              }
              const config: unknown = JSON.parse(bytes.toString('utf8'))
              const object = (value: unknown): value is Record<string, unknown> => !!value && typeof value === 'object' && !Array.isArray(value)
              if (!object(config) || Object.keys(config).sort().join(',') !== 'projects,version' || config.version !== 1 || !object(config.projects)) throw new Error('工作流策略格式无效')
              const entries = Object.entries(config.projects)
              const keys = ['read', 'write', 'shell', 'network', 'external']
              if (entries.length > 16 || entries.some(([cwd, rules]) => !isAbsolute(cwd) || resolve(cwd) !== cwd || !object(rules) || Object.keys(rules).length !== keys.length || keys.some(key => rules[key] !== 'allow' && rules[key] !== 'deny'))) throw new Error('工作流角色策略无效')
              const rules = config.projects[resolve(input.cwd)]
              if (!object(rules) || request.categories.some(category => rules[category] !== 'allow')) throw new Error('工作流角色策略拒绝')
              return () => undefined
            }
          })
        },
        cwd: input.cwd,
        args: [
          '--no-approve',
          '--no-extensions',
          '--no-skills',
          '--extension', extensionPath,
          '--tools', workerTools(input.role)
        ],
        env: {
          PION_TOOL_PERMISSION_CONFIG: input.permissionConfigPath,
          PION_WORKFLOW_ID: input.workflowId,
          PION_WORKFLOW_ROLE: input.role,
          PI_CODING_AGENT_DIR: options.sdkAgentDir,
          PION_POLICY_OWNER_REQUIRED: '1',
          PION_POLICY_CLIENT_ENTRY: join(dirname(entry), 'policy-client.mjs')
        }
      })
      const currentClient = client
      check()
      unsubscribe = currentClient.onEvent((event) => {
        try { check() } catch { return }
        const value = event as unknown as {
          type?: string
          id?: string
          method?: string
          title?: string
          toolName?: string
          message?: { role?: string; stopReason?: string; errorMessage?: string; content?: unknown }
          messages?: Array<{ role?: string; stopReason?: string; errorMessage?: string; content?: unknown }>
        }
        if (value.type === 'extension_ui_request' && value.method === 'select' && value.id) {
          onProgress('已拒绝超出 worker 权限信封的工具请求')
          // Progress callbacks can synchronously cancel this operation.
          try { check() } catch { return }
          respondToUi(currentClient, value.id, 'deny')
        }
        if (value.type === 'tool_execution_start' && value.toolName) {
          onProgress(`运行工具：${value.toolName}`)
          try { check() } catch { return }
        }
        if (value.type === 'agent_start' || value.type === 'run_started') {
          active = true
          settled = false
          sawFinalMessage = false
        }
        if (value.type === 'message_end' && value.message?.role === 'assistant') {
          sawFinalMessage = true
          record(value.message)
        }
        if (value.type === 'agent_end' && !sawFinalMessage) {
          const assistant = [...(value.messages ?? [])].reverse().find((message) => message.role === 'assistant')
          if (assistant) record(assistant)
        }
        if (value.type === 'agent_settled') {
          active = false
          settled = true
          finishIfReady()
        }
      })
      await wait(() => {
        prepareProcessStart(currentClient)
        startInvoked = true
        return currentClient.start()
      })
      if (!port) throw new Error('工作流策略管道未创建')
      await wait(() => port!.ready)
      await wait(() => currentClient.getState())
      check()
      onProgress('Agent 已启动')
      disposition = await wait(() => currentClient.prompt(input.prompt))
      dispatched = true
      finishIfReady()
      // This is a logical event gate, separate from the actual prompt RPC.
      await Promise.race([completion, failure])
      check()
      const state = await wait(() => currentClient.getState().catch(() => null))
      check()
      if (!output && state?.sessionFile) onProgress('Agent 已结束，正在保存会话')
      check()
      if (stopReason === 'error') {
        throw new Error([errorMessage || output || 'Agent 返回错误', currentClient.getStderr()].filter(Boolean).join('\n'))
      }
      // A provider's ordinary aborted final message is not a worker failure.
      if (stopReason === 'aborted' && !output) output = 'Agent 已取消'
      return { output: output || 'Agent 已完成，但没有返回文本输出。', sessionPath: state?.sessionFile }
    } catch (error) {
      failed = true
      primaryFailure = error
      throw error
    } finally {
      clearTimeout(timer)
      try {
        unsubscribe()
      } finally {
        try {
          const actualCleanup = cleanup()
          await stop()
          await actualCleanup
        } catch (cleanupError) {
          const diagnostic = cleanupError instanceof Error ? cleanupError.message : String(cleanupError)
          const primary = primaryFailure instanceof Error ? primaryFailure.message : String(primaryFailure)
          throw Object.assign(new Error([
            ...(failed ? [primary] : []),
            `Agent 收尾未确认：${diagnostic}`
          ].join('\n')), {
            cause: failed ? primaryFailure : cleanupError,
            cleanupError,
            closeUnknown: hasUnknownClose(cleanupError)
          })
        } finally {
          input.signal?.removeEventListener('abort', onAbort)
        }
        if (!failed && operationError) throw operationError
      }
    }
  }

  async cancel(workerId: string): Promise<void> {
    const worker = this.clients.get(workerId)
    if (!worker) return
    worker.cancel()
    // Acknowledges only the stop request/barrier. run() still owns all actual
    // preparation and RPC promises, and keeps id/cwd/capacity reserved.
    await worker.stop()
  }
}

export class VerificationWorkflowRunner implements WorkflowVerificationRunner {
  private readonly operations = new Set<{ cwd: string; runId?: string; cancel: () => Promise<void> }>()

  constructor(private readonly service: VerificationService) {}

  assertWorktreeDeletionIdle(cwd: string): void {
    const target = resolve(cwd)
    if ([...this.operations].some((operation) => operation.cwd === target
      || operation.cwd.startsWith(`${target}${sep}`) || target.startsWith(`${operation.cwd}${sep}`))) {
      throw new Error('验证准备或收尾尚未确认，工作树已保留')
    }
    this.service.assertWorktreeDeletionIdle(cwd)
  }

  async run(cwd: string, onProgress: (message: string, runId?: string) => void, signal?: AbortSignal): Promise<WorkflowVerificationResult> {
    this.assertWorktreeDeletionIdle(cwd)
    const controller = new AbortController()
    let cancelled = signal?.aborted === true
    let timedOut = false
    let cancellation: Promise<void> | undefined
    let execution: Promise<void> | undefined
    let unknown = false
    let failed = false
    let primaryFailure: unknown
    const deadline = Date.now() + WORKER_TIMEOUT_MS
    const operation = {
      cwd: resolve(cwd),
      runId: undefined as string | undefined,
      cancel: (): Promise<void> => {
        cancelled = true
        controller.abort()
        if (!operation.runId) return Promise.resolve()
        const runId = operation.runId
        return cancellation ??= Promise.resolve().then(() => this.service.cancel(runId)).then(() => undefined)
      }
    }
    const waitForExecution = (): Promise<void> => {
      const runId = operation.runId
      return runId ? execution ??= Promise.resolve().then(() => this.service.waitForRun(runId)) : Promise.resolve()
    }
    const onAbort = (): void => { void operation.cancel().catch(() => undefined) }
    const revoked = (): boolean => {
      if (!cancelled && Date.now() >= deadline) {
        timedOut = true
        onAbort()
      }
      return cancelled
    }
    const cancelledResult = (): WorkflowVerificationResult => timedOut
      ? { runId: operation.runId, state: 'infrastructure-error', summary: '验证超过 30 分钟，已请求取消。' }
      : { runId: operation.runId, state: 'cancelled', summary: '验证已取消。' }
    this.operations.add(operation)
    signal?.addEventListener('abort', onAbort, { once: true })
    const timer = setTimeout(() => {
      if (!cancelled) { timedOut = true; onAbort() }
    }, WORKER_TIMEOUT_MS)
    try {
      if (revoked()) return cancelledResult()
      const plan = await this.service.discover(cwd, true)
      if (revoked()) return cancelledResult()
      if (plan.steps.length === 0) {
        return { state: 'not-found', summary: '未发现 typecheck、lint、test 或 build 命令。' }
      }
      const kinds = [...new Set(plan.steps.map((step) => step.kind))]
      const started = await this.service.start(cwd, { kinds }, controller.signal)
      operation.runId = started.id
      // The same private signal reaches start's own discovery, before a run ID
      // exists. A late start remains owned and never publishes stale progress.
      if (revoked()) { await operation.cancel(); return cancelledResult() }
      onProgress(`已启动 ${started.steps.length} 个验证步骤`, started.id)
      let lastProgress = ''
      while (!revoked()) {
        const current = this.service.listRuns(cwd).find((run) => run.id === started.id)
        if (revoked()) break
        if (!current) throw new Error('验证记录在运行期间丢失')
        if (!ACTIVE_VERIFICATION.has(current.state)) {
          await waitForExecution()
          if (revoked()) break
          const settled = this.service.listRuns(cwd).find((run) => run.id === started.id)
          if (!settled) throw new Error('验证记录在收尾期间丢失')
          return this.result(settled)
        }
        const active = current.steps.find((step) => step.state === 'running')
        const progress = active ? `正在运行：${active.label}` : ''
        if (progress && progress !== lastProgress) {
          lastProgress = progress
          onProgress(progress, current.id)
          if (revoked()) break
        }
        await new Promise((done) => setTimeout(done, 250))
      }
      await operation.cancel()
      return cancelledResult()
    } catch (error) {
      unknown ||= hasUnknownClose(error)
      if (revoked() && error instanceof Error && error.name === 'AbortError') return cancelledResult()
      failed = true
      primaryFailure = error
      // Preserve the task/storage error. Cleanup below still joins cancellation
      // even when the execution barrier rejects with an ordinary settled error.
      void operation.cancel().catch(() => undefined)
      throw error
    } finally {
      clearTimeout(timer)
      const results = await Promise.allSettled([waitForExecution()])
      // A signal can start cancellation while the actual execution is pending.
      if (cancellation) results.push(...await Promise.allSettled([cancellation]))
      const errors = results.flatMap((result) => result.status === 'rejected' ? [result.reason as unknown] : [])
      unknown ||= errors.some(hasUnknownClose)
      signal?.removeEventListener('abort', onAbort)
      if (!unknown) this.operations.delete(operation)
      const cleanupError = errors.find(hasUnknownClose) ?? errors[0]
      if (errors.length && (!failed || hasUnknownClose(cleanupError) && !hasUnknownClose(primaryFailure))) {
        if (!failed) throw cleanupError
        throw Object.assign(new Error([
          primaryFailure instanceof Error ? primaryFailure.message : String(primaryFailure),
          `验证收尾未确认：${cleanupError instanceof Error ? cleanupError.message : String(cleanupError)}`
        ].join('\n')), { cause: primaryFailure, cleanupError, closeUnknown: true })
      }
    }
  }

  async cancel(runId: string): Promise<void> {
    const operation = [...this.operations].find((item) => item.runId === runId)
    if (operation) await operation.cancel()
    else await this.service.cancel(runId)
  }

  private result(run: VerificationRun): WorkflowVerificationResult {
    const failed = run.steps.find((step) => step.state === 'failed' || step.state === 'infrastructure-error')
    const summary = failed
      ? `${failed.label}：${clip(failed.outputTail || failed.error || '验证失败', 4_000).text}`
      : run.state === 'passed'
        ? `${run.steps.length} 个验证步骤全部通过。`
        : run.error || `验证状态：${run.state}`
    return { runId: run.id, state: run.state, summary }
  }
}
