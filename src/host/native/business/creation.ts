import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { settleJsonQueue, writeAtomicJson } from '../../../main/atomic-json-file'
import type { CreationWorkspace } from '../../../main/creation/workspace'
import { CREATION_TOOL_OPERATIONS } from '../../../shared/capabilities'
import { creationInstalled, type CreationActor, type CreationCommand, type CreationGuard, type CreationSettings, type GenerationJob, type ProjectEntry } from '../../../shared/creation'
import type { NativeBusinessDomain } from './types'

type Source = { cwd: string; sessionPath?: string; sessionId?: string }
interface Options {
  userData: string
  agentDir: string
  people(): Promise<CreationActor[]>
  actor(source: Source): CreationActor
  changed(): void
  committed?(change: import('../../../shared/desktop-protocol/agent').CreationProjectChange): void
  progress?(value: import('../../../shared/desktop-protocol/agent').CreationRenderProgress): void
}

// The SDK factory asks for this bit synchronously. Starting the shell only reads the
// preference; the project registry and all media code stay behind the dynamic import.
function preferences(path: string): CreationSettings {
  const defaults = { installed: creationInstalled, enabled: creationInstalled, recentLimit: 8 }
  if (!creationInstalled) return defaults
  try {
    const { enabled, recentLimit } = JSON.parse(readFileSync(path, 'utf8'))
    if (typeof enabled !== 'boolean' || !Number.isSafeInteger(recentLimit) || recentLimit < 0) throw new Error('创作偏好格式错误')
    return { installed: true, enabled, recentLimit }
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return defaults
    throw error
  }
}

export function createCreationDomain(options: Options): NativeBusinessDomain & {
  enabled(): boolean
  call(source: Source, command: CreationCommand): Promise<unknown>
} {
  const file = join(options.userData, 'creation', 'settings.json')
  let workspace: CreationWorkspace | undefined
  let retired = false, tail = Promise.resolve()
  const reads = new Set<Promise<void>>()
  const timers = new Map<string, ReturnType<typeof setTimeout>>()
  const collecting = new Set<Promise<void>>()
  function stopWatching() {
    for (const timer of timers.values()) clearTimeout(timer)
    timers.clear()
  }
  function watch(entry: ProjectEntry, job: GenerationJob) {
    const owner = workspace
    if (!owner || retired || job.status !== 'submitted' || job.error) return
    const remote = job.remote
    if (!(job.input.provider === 'jimeng-novel' && remote?.threadId && remote.runId
      || job.input.provider === 'evolink' && remote?.taskId)) return
    const key = JSON.stringify([entry.id, job.id])
    if (timers.has(key)) return
    const guard = () => {
      active()
      if (workspace !== owner || timers.get(key) !== timer) throw new Error('创作已关闭')
    }
    const poll = async () => {
      if (!enabled() || workspace !== owner) return
      const commit = await owner.collect(entry, job, guard)
      if (!commit || retired || workspace !== owner) return
      const write = tail.then(commit)
      tail = settleJsonQueue(write)
      const result = await write
      if (result?.revision) {
        const { id, status, remote, error } = result.job
        options.committed?.({ projectId: entry.id, revision: result.revision,
          job: { id, running: status === 'submitted' && !error, progress: remote?.progress } })
      }
      return result?.job
    }
    const timer = setTimeout(() => {
      const done = poll().then(next => {
        if (timers.get(key) !== timer) return
        timers.delete(key)
        if (next) watch(entry, next)
      }, () => {
        if (timers.get(key) === timer) timers.delete(key)
      })
      collecting.add(done)
      void done.then(() => collecting.delete(done))
    }, 5000)
    timers.set(key, timer)
  }
  // Other windows have their own Node host. Observe the profile's atomic publication
  // both at SDK registration and when an admitted command reaches the queue head.
  function readSettings() {
    const settings = preferences(file)
    if (!settings.enabled) { stopWatching(); workspace = undefined }
    return settings
  }
  function enabled() {
    try { return !retired && readSettings().enabled }
    catch { return false } // The settings page reports the underlying read error.
  }
  const active = () => { if (retired) throw new Error('创作连接已关闭') }
  const tools: readonly string[] = CREATION_TOOL_OPERATIONS
  const operations = ['settings', 'configure', 'people', 'grants.set', 'create', 'import', 'copy', 'unpack', 'relocate',
    'forgetRecent', 'deletePreview', 'deleteProject', 'sequences.remove', 'assets.createFolder', 'folders.edit', 'folders.delete', 'assets.delete', 'history.delete', 'assets.copy', 'assets.move', 'nodes.edit', 'nodes.audio', 'generate.preview', 'generate.confirm', 'generate.cancel', 'generate.attach', 'preview', 'hover', 'playback', 'playback.live', 'recording.take', 'save', ...tools]

  async function execute({ op, args }: CreationCommand, guard: CreationGuard, actor?: CreationActor, ticket?: number) {
    guard()
    const settings = readSettings()
    if (op === 'settings') return { settings }
    if (op === 'configure' && creationInstalled) {
      const next = { enabled: args.enabled ?? settings.enabled, recentLimit: args.recentLimit ?? settings.recentLimit }
      if (typeof next.enabled !== 'boolean' || typeof next.recentLimit !== 'number'
        || !Number.isSafeInteger(next.recentLimit) || next.recentLimit < 0) throw new Error('最近工程数量请填写非负整数')
      await writeAtomicJson(file, next, guard)
      const changed = settings.enabled !== next.enabled
      if (!next.enabled) { stopWatching(); workspace = undefined }
      if (changed) options.changed()
      return { settings: { installed: true, ...next } }
    }
    if (creationInstalled && settings.enabled) {
      if (op === 'people') return { people: await options.people() }
      if (!workspace) {
        const { CreationWorkspace } = await import('../../../main/creation/workspace')
        guard()
        workspace ??= new CreationWorkspace(options.userData, options.agentDir)
      }
      const result = await workspace.run({ op, args }, guard, actor, !actor && ticket !== undefined && options.progress
        ? (frame, total) => { if (!retired) options.progress?.({ ticket, frame, total }) } : undefined)
      if ('deletedProject' in result) {
        for (const [key, timer] of timers) {
          if (JSON.parse(key)[0] !== result.deletedProject) continue
          clearTimeout(timer)
          timers.delete(key)
        }
      }
      if (!actor && 'project' in result && 'entry' in result && result.entry && (op === 'open' || op === 'relocate'
        || op === 'generate.confirm' || op === 'generate.status')) {
        for (const job of result.project.jobs) watch(result.entry, job)
      }
      if (actor && op !== 'open' && 'project' in result && (op === 'transfer' || result.project.revision !== args.revision)) {
        options.committed?.({ projectId: result.project.id, revision: result.project.revision })
      }
      return result
    }
    throw new Error(creationInstalled ? '创作已关闭' : '请先安装创作组件')
  }

  // The editors read immutable snapshots. A slow account catalog must
  // not queue playback or saves behind it. Settings changes still drain all reads.
  function enqueue(command: CreationCommand, guard: CreationGuard, actor?: CreationActor, ticket?: number) {
    active()
    const before = command.op === 'configure' ? Promise.all([tail, ...reads]) : tail
    const operation = before.then(() => execute(command, guard, actor, ticket))
    const done = settleJsonQueue(operation)
    if (!actor && (command.op === 'generate.preview' || command.op === 'providers.models')) {
      reads.add(done)
      void done.then(() => reads.delete(done))
    } else tail = done
    return operation.catch(error => ({
      error: error instanceof Error ? error.message : '创作操作失败',
      ...(!actor && error?.staleProject ? { staleProject: error.staleProject } : {})
    }))
  }
  return {
    domain: 'creation', operations, enabled,
    execute(op, args, context) {
      return enqueue({ op, args: args as CreationCommand['args'] }, context.assertCurrent, undefined, context.intentRevision)
    },
    async call(source, command) {
      if (!enabled() || !tools.includes(command.op)) throw new Error('请在创作窗口操作')
      return enqueue(command, active, options.actor(source))
    },
    retire() { retired = true; stopWatching() },
    async shutdown() { retired = true; stopWatching(); await Promise.all([tail, ...reads, ...collecting]); workspace = undefined }
  }
}
