import { randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import { access, readdir } from 'node:fs/promises'
import { homedir } from 'node:os'
import { delimiter, dirname, join } from 'node:path'
import type { CreationGuard, GenerationJob, OpenProject, VisualModelSpec } from '../../../shared/creation'
import { CommandRunner } from '../../command-runner'
import { downloadDirectory, mapRequest, reportPercent, type Mapping, type Result, type VisualKind } from './mapping'

const binary = 'jimeng-novel'
const visual = { model: '--model', prompt: '--prompt', ratio: '--ratio', resolution: '--resolution' }
const mapping: Mapping = {
  image: { command: 'generate-image', fields: { ...visual, effort: '--effort' }, references: { image: '--image' } },
  video: { command: 'generate-video', fields: { ...visual, duration: '--duration', seed: '--seed', generateAudio: '--generate-audio' },
    references: { image: '--image', video: '--video', audio: '--audio' } }
}

type Runner = (args: string[]) => Promise<{ exitCode?: number; stdout: string }>
interface Model {
  modelId: string; name: string; kind?: string; type?: string
  defaultResolution?: string; defaultEffort?: string; ratioOptional?: boolean
  parameterConfig?: {
    default_combination?: Record<string, string>
    dimensions?: { key: string; label?: string; default_value?: string
      option_list?: { value: string; label: string; disabled?: boolean }[] }[]
    available_combinations?: { option_values: Record<string, string> }[]
  }
  ratios?: string[]; resolutions?: string[]; efforts?: string[]
  durations?: number[] | { min: number; max: number }; supportsGenerateAudio?: boolean
}

interface Receipt {
  status: string; error?: { code?: string }; context?: { teamId?: string | number }
  data?: Partial<Model> & {
    version?: string; models?: Model[]
    thread_id?: string; run_id?: string; submissionStatus?: string; status?: string; completed?: boolean; progress?: number | string
  }
}

async function localRunner(): Promise<Runner> {
  for (const bin of [...(process.env.PATH ?? '').split(delimiter), join(homedir(), '.local', 'bin')]) {
    if (!bin) continue
    const executable = join(bin, binary)
    try { await access(executable, constants.X_OK) } catch { continue }
    const runner = new CommandRunner()
    return async args => {
      let stdout = ''
      const result = await runner.run(randomUUID(), { executable, args, cwd: process.cwd() }, chunk => {
        if (chunk.stream === 'stdout') stdout += chunk.text
      })
      return { exitCode: result.exitCode, stdout }
    }
  }
  throw new Error(`未找到 ${binary}，请检查 PATH 或 ~/.local/bin`)
}

async function command(run: Runner, args: string[], guard?: CreationGuard) {
  guard?.()
  const { stdout, exitCode } = await run([...args, '--json', '--full'])
  let reply: Receipt
  try { reply = JSON.parse(stdout) } catch { throw new Error('即梦 CLI 未返回有效回执') }
  if (exitCode !== 0 || reply.status === 'error' || !reply.data) {
    throw new Error(`即梦操作未完成：${reply.error?.code ?? exitCode ?? '中断'}`)
  }
  return { ...reply, data: reply.data }
}

export async function jimengCapabilities(run?: Runner) {
  try {
    const { data } = await command(run ?? await localRunner(), ['version'])
    return { available: true, version: data.version, executable: binary }
  } catch (error) { return { available: false, error: (error as Error).message } }
}

// The web catalog uses numeric ratio codes, while generate-image accepts display ratios.
// An original-aspect choice is represented by omitting --ratio.
function imageOptions(item: Partial<Model>, spec: VisualModelSpec) {
  const config = item.parameterConfig
  const defaults: Record<string, string> = {}
  const labels: Record<string, string> = {}
  const values = new Map<string, Map<string, string>>()
  for (const [key, list, fallback] of [
    ['ratio', 'ratios', undefined], ['resolution', 'resolutions', item.defaultResolution], ['effort', 'efforts', item.defaultEffort]
  ] as const) {
    const field = config?.dimensions?.find(d => d.key === key)
    const choices = new Map<string, string>()
    if (field?.label) labels[key] = field.label
    for (const option of field?.option_list ?? []) {
      if (option.disabled) continue
      const value = key === 'ratio' ? option.value === '0' && item.ratioOptional ? '' : option.label : option.value
      if (value && spec[list] && !spec[list].includes(value)) continue
      choices.set(option.value, value)
      if (option.label !== value) labels[`${key}:${value}`] = option.label
    }
    if (field?.option_list?.length) spec[list] = [...choices.values()]
    const raw = config?.default_combination?.[key] ?? field?.default_value ?? fallback
    const initial = raw == null ? spec[list]?.[0] : choices.get(raw) ?? raw
    if (initial != null && spec[list]?.includes(initial)) defaults[key] = initial
    values.set(key, choices)
  }
  const pairs = config?.available_combinations
  if (pairs?.length) {
    for (const [ratioCode, ratio] of values.get('ratio')!) {
      for (const [resolutionCode, resolution] of values.get('resolution')!) {
        if (!pairs.some(({ option_values: v }) => v.ratio === ratioCode && v.resolution === resolutionCode)) {
          (spec.conflicts ??= []).push(['ratio', ratio, 'resolution', resolution])
        }
      }
    }
  }
  if (Object.keys(defaults).length) spec.defaults = defaults
  if (Object.keys(labels).length) spec.labels = labels
}

// Read the selected account model explicitly. Never reuse the EvoLink spec of a similarly named model.
export async function jimengModels(kind: VisualKind, guard: CreationGuard, run?: Runner, model?: string): Promise<VisualModelSpec[]> {
  const args = model ? ['model', 'describe', '--model-id', model] : ['model', 'list', '--type', kind]
  const { data } = await command(run ?? await localRunner(), args, guard)
  const models = model ? [data] : data.models ?? []
  return models.flatMap(item => {
    if (!item.modelId || (item.kind ?? item.type)?.toLowerCase() !== kind || model && item.modelId !== model) return []
    const spec: VisualModelSpec = { provider: binary, model: item.modelId, name: item.name, mode: kind }
    for (const key of ['ratios', 'resolutions', 'efforts'] as const) {
      const list = item[key]
      if (Array.isArray(list)) spec[key] = list.map(String)
    }
    if (kind === 'image') imageOptions(item, spec)
    if (kind === 'video') {
      const times = item.durations
      if (Array.isArray(times)) spec.durations = times.map(Number).filter(v => Number.isInteger(v) && v > 0)
      else if (times?.max && times.min > 0) spec.durations = Array.from({ length: times.max - times.min + 1 }, (_, n) => times.min + n)
      if (item.supportsGenerateAudio != null) spec.generateAudio = item.supportsGenerateAudio
    }
    return [spec]
  })
}

export function jimengArgs(open: OpenProject, job: GenerationJob) {
  const { command, fields, references } = mapRequest(mapping, job.input, open.project.assets, dirname(open.entry.file))
  const args = [command, '--no-canvas']
  for (const [flag, value] of Object.entries(fields)) {
    if (typeof value === 'boolean') args.push(`${flag}=${value}`)
    else args.push(flag, String(value))
  }
  for (const { name, file } of references) args.push(name, file)
  return args
}

export async function runJimeng(open: OpenProject, job: GenerationJob, action: 'confirm' | 'status', guard: CreationGuard,
  run?: Runner): Promise<Result> {
  const remote = { ...job.remote }
  const submit = job.status === 'draft' && action === 'confirm'
  if (!submit && (!remote.threadId || !remote.runId)) return { status: 'unknown', error: '缺少即梦原任务编号，请核对账号记录' }
  let status: Result['status'] = submit ? 'draft' : 'submitted'
  try {
    const runner = run ?? await localRunner()
    if (submit) {
      const args = jimengArgs(open, job)
      status = 'unknown'
      const { data, context } = await command(runner, args, guard)
      if (data.submissionStatus === 'failed' || data.submissionStatus === 'rejected') return { status: 'failed', error: '即梦拒绝了生成请求' }
      if (!data.thread_id || !data.run_id) throw new Error('即梦未返回完整任务编号，请核对账号记录')
      remote.threadId = String(data.thread_id)
      remote.runId = String(data.run_id)
      reportPercent(remote, data.progress)
      if (context?.teamId != null) remote.teamId = String(context.teamId)
      return { status: 'submitted', remote }
    }
    const args = ['query-result', '--no-canvas', '--thread-id', remote.threadId, '--run-id', remote.runId]
    if (remote.teamId) args.push('--team-id', remote.teamId)
    const out = action === 'confirm' ? await downloadDirectory(open, binary) : undefined
    if (out) args.push('--out', out)
    const { data } = await command(runner, args, guard)
    if (data.thread_id && String(data.thread_id) !== remote.threadId || data.run_id && String(data.run_id) !== remote.runId) {
      throw new Error('即梦回执与原任务编号不符')
    }
    if (['failed', 'error', 'cancelled', 'canceled'].includes(data.status ?? '')) return { status: 'failed', error: '即梦任务失败或已取消' }
    reportPercent(remote, data.progress)
    const completed = data.completed ?? ['success', 'completed', 'succeeded'].includes(data.status ?? '')
    if (!completed) return { status, remote }
    remote.ready = 'true'
    if (!out) return { status, remote }
    const files = (await readdir(out, { recursive: true, withFileTypes: true }))
      .filter(f => f.isFile() && !f.name.endsWith('.json'))
      .map(f => join(f.parentPath, f.name)).sort((a, b) => a.localeCompare(b, 'en', { numeric: true }))
    if (!files.length) return { status, remote, error: `未取回原件，请核对 ${out}` }
    return files.length === 1 ? { status, remote, file: files[0] } : { status, remote, files }
  } catch (error) { return { status, remote, error: (error as Error).message } }
}
