import { createHash, randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import { access, mkdir, mkdtemp, stat } from 'node:fs/promises'
import { homedir } from 'node:os'
import { delimiter, dirname, join, resolve } from 'node:path'
import type { CreationGuard, GenerationInput, GenerationJob, MediaKind, OpenProject } from '../../shared/creation'
import { CommandRunner } from '../command-runner'

export type DreaminaRunner = (args: string[]) => Promise<{ exitCode?: number; stdout: string }>
type Result = Pick<GenerationJob, 'status' | 'remote' | 'quote' | 'error'> & { file?: string }
type Remote = Record<string, string>
type ReadData = <T>(...args: string[]) => Promise<T>
interface Command {
  name: string; subcommands?: Command[]; flags?: { name: string; constraints?: string }[]
}
interface Model {
  model: string; aliases?: string[]
  modes: {
    name: string
    flags?: { flag: string; required: boolean; values?: (string | number)[]; min?: number; max?: number; step?: number }[]
    references?: { min: number; max: number; types: { mediaType: string; min: number; max: number }[]; requireAnyOfTypes?: string[] }
  }[]
}
type ModelMode = Model['modes'][number]
type ModelFlag = NonNullable<ModelMode['flags']>[number]
interface VoicePage { items: { voiceName: string }[]; hasMore: boolean; nextOffset: number }
interface SavedGeneration {
  mode?: string; prompt?: string; model?: string; voiceName?: string; ratio?: string; resolution?: string
  durationSeconds?: number; outputCount?: number; references?: { kind: string; id: string }[]
}
interface SavedNode { nodeId: string; generation?: SavedGeneration }
type Api = Awaited<ReturnType<typeof discover>>
interface RunItem { nodeId: string; submitId: string; state: string }
interface Operation {
  operationRef: string; state: string; submission?: { state: string }
  resources: { resourceId: string; state: string }[]
}

class CliError extends Error {
  constructor(message: string, readonly code?: number, readonly item?: RunItem,
    readonly submissionPhase?: string, readonly confirmationRequired = false) { super(message) }
}

// Find the CLI only when the creation service is asked about Dreamina. The desktop PATH
// often omits the user installation. Never substitute the separate `dreamina` product.
async function localRunner(): Promise<DreaminaRunner> {
  for (const bin of [...(process.env.PATH ?? '').split(delimiter), join(homedir(), '.local', 'bin')]) {
    if (!bin) continue
    const executable = join(bin, 'dreamina-canvas')
    try { await access(executable, constants.X_OK) } catch { continue }
    const runner = new CommandRunner()
    return async args => {
      let stdout = ''
      const result = await runner.run(randomUUID(), { executable, args, cwd: process.cwd() }, chunk => {
        if (chunk.stream === 'stdout') stdout += chunk.text
      })
      if (result.spawnError) throw new CliError('即梦 CLI 启动或通信失败')
      return { exitCode: result.exitCode, stdout }
    }
  }
  throw new CliError('未找到 dreamina-canvas，请检查 PATH 或 ~/.local/bin')
}

function client(run: DreaminaRunner, guard?: CreationGuard): ReadData {
  return async (...args: string[]) => {
    guard?.()
    const { exitCode, stdout } = await run([...args, '--format', 'json', '--non-interactive'])
    // Keep stdout, stderr, prompts and the one-use credit token out of persisted errors.
    let reply
    try { reply = JSON.parse(stdout) } catch { throw new CliError('即梦 CLI 未返回有效的 JSON 回执') }
    if (reply?.schemaVersion !== '1') throw new CliError('即梦 CLI 回执版本暂未适配')
    if (exitCode !== 0 || reply.ok !== true) {
      const reason = reply.error?.validation?.reasonCode ?? reply.error?.code ?? exitCode ?? '中断'
      const request = reply.meta?.requestId ? `，请求 ${reply.meta.requestId}` : ''
      throw new CliError(`即梦操作未完成：${reason}${request}`, exitCode, reply.partialData?.items?.[0],
        reply.error?.localStorage?.submissionPhase, reply.error?.code === 'cli.generation_confirmation_required')
    }
    return reply.data
  }
}

const unavailable = '视频和音频请从即梦画布导出，再在原任务中关联文件'
const errorText = (error: unknown) => error instanceof CliError ? error.message : '即梦操作中断，请核对原任务'

async function discover(call: ReadData) {
  const { version, distribution } = await call<{ version: string; distribution: string }>('version')
  const schema = await call<{ command: string; subcommands: Command[] }>('schema')
  if (schema.command !== 'dreamina-canvas') throw new CliError('即梦 CLI 命令契约暂未适配')
  function lookup(path: string) {
    let command: Command | undefined = { name: schema.command, subcommands: schema.subcommands }
    for (const name of path.split(' ')) command = command?.subcommands?.find(child => child.name === name)
    return command
  }
  function has(path: string, ...names: string[]) {
    const command = lookup(path)
    return !!command && names.every(name => command.flags?.some(flag => flag.name === name))
  }
  const upload = has('resource upload', 'project-id', 'file', 'resource-id', 'type')
  const download = has('resource download', 'output', 'project-id') ? ['image'] : []
  const quote = has('node quote', 'project-id', 'node-id')
  const status = has('operation status', 'project-id') && has('resource get', 'project-id')
  const submit = has('node confirm', 'project-id', 'node-id', 'credit-ceiling')
    && has('node run', 'project-id', 'node-id', 'submit-id', 'credit-token')
  const ready = quote && submit && status && has('auth status') && has('canvas create', 'project-id')
  function modes(kind: MediaKind) {
    const command = `node create ${kind}`
    if (!ready || (kind === 'image' && !download.length)
      || !has(command, 'project-id', 'node-id', 'update-id', 'title', 'mode', 'prompt')) return []
    const values = lookup(command)?.flags?.find(f => f.name === 'mode')?.constraints?.split(' ')[0].split('|')
    return (kind === 'image' ? ['t2i', 'i2i'] : kind === 'video' ? ['t2v', 'm2v'] : ['music', 'tts'])
      .filter(mode => values?.includes(mode))
      .filter(mode => mode === 'tts' ? has('voice list', 'model', 'offset', 'count') && has(command, 'voice-name')
        : has('model list', 'type') && has(command, 'model'))
      .filter(mode => !['i2i', 'm2v'].includes(mode) || (upload && has(command, 'ref')))
  }
  const media = { image: modes('image'), video: modes('video'), audio: modes('audio') }
  const parameters = Object.fromEntries(Object.entries(media).map(([kind, supported]) => [kind,
    supported.some(mode => mode !== 'tts')
      ? ['ratio', 'resolution', 'duration', 'count'].filter(key => has(`node create ${kind}`, key)) : []]))
  return {
    has, capabilities: {
      version, distribution, available: Object.values(media).some(list => list.length), modes: media, parameters,
      upload, quote, submit, status, download,
      notice: `${unavailable}。素材数量、参数取值和音色以登录后的目录为准。配音每项限一种音色，配音和配乐均无参考素材。未接首尾帧锁定和独立音效。`
    }
  }
}

/** Local release capabilities only. No login, account, model or voice request on panel open. */
export async function dreaminaCapabilities(run?: DreaminaRunner) {
  try { return (await discover(client(run ?? await localRunner()))).capabilities }
  catch (error) { return { available: false, error: errorText(error) } }
}

async function requireAccount(call: ReadData) {
  const auth = await call<{ loggedIn: boolean }>('auth', 'status')
  if (!auth.loggedIn) throw new CliError('请先在即梦 CLI 完成登录')
}

async function readModels(call: ReadData, kind: MediaKind, api: Api, choice?: string) {
  const query = choice && api.has('model find', 'type') ? ['find', choice] : ['list']
  const { items } = await call<{ items: Model[] }>('model', ...query, '--type', kind)
  return items
}

const modeFlags = (spec: ModelMode) => new Map(spec.flags?.map(f => [f.flag.replace(/^--/, ''), f]))
// Use the same decimal steps in the chooser and the saved request, including fractional seconds.
const stepValue = (min: number, step: number, index: number) => Number((min + step * index).toPrecision(15))

function accepts(rule: ModelFlag, value: string | number) {
  const { values, min = 0, max = Infinity, step } = rule
  if (values?.length && !values.some(option => typeof value === 'number' ? Number(option) === value : String(option) === value)) return false
  return typeof value === 'string' || (Number.isFinite(value) && value >= min && value <= max
    && (!step || stepValue(min, step, Math.round((value - min) / step)) === value))
}

function durationOptions(rule?: ModelFlag) {
  if (!rule) return
  const { values, ...range } = rule
  const { min, max, step } = range
  let options = values?.map(Number)
  if (!options?.length && min !== undefined && max !== undefined) {
    if (min === max) options = [min]
    else if (step && step > 0) options = Array.from({ length: Math.round((max - min) / step) + 1 }, (_, i) => stepValue(min, step, i))
  }
  if (!options) return
  return [...new Set(options.filter(n => n > 0 && accepts(range, n)))].sort((a, b) => a - b)
}

/** Explicit window action only. Keep the current account and per-mode flags out of local discovery. */
export async function dreaminaModels(kind: MediaKind, run?: DreaminaRunner, guard?: CreationGuard) {
  const call = client(run ?? await localRunner(), guard)
  const api = await discover(call)
  const supported = api.capabilities.modes[kind].filter(mode => mode !== 'tts')
  if (!supported.length) return { kind, models: [] }
  await requireAccount(call)
  const items = await readModels(call, kind, api)
  const parameters = api.capabilities.parameters[kind]
  const models = items.flatMap(({ model, modes }) => modes.filter(m => supported.includes(m.name)).map(spec => {
    const flags = modeFlags(spec)
    const durations = parameters.includes('duration') ? durationOptions(flags.get('duration')) : undefined
    const resolutions = parameters.includes('resolution') ? flags.get('resolution')?.values?.map(String) : undefined
    const refs = spec.references
    return {
      model, mode: spec.name,
      ...(durations?.length && { durations }),
      ...(resolutions?.length && { resolutions }),
      ...(refs && { references: {
        min: refs.min, max: refs.max, types: refs.types.map(({ mediaType, min, max }) => ({ mediaType, min, max })),
        ...(refs.requireAnyOfTypes && { requireAnyOfTypes: refs.requireAnyOfTypes })
      } })
    }
  }))
  return { kind, models }
}

async function resolveVoice(call: ReadData, voice?: string) {
  const { models } = await call<{ models: Record<string, VoicePage> }>('voice', 'list', '--offset', '0', '--count', '100')
  const names: string[] = []
  for (const [model, first] of Object.entries(models)) {
    let page = first
    for (;;) {
      for (const { voiceName } of page.items) {
        if (voiceName === voice) return voiceName
        names.push(voiceName)
      }
      if (!page.hasMore) break
      const next = await call<{ models: Record<string, VoicePage> }>('voice', 'list', '--offset', String(page.nextOffset), '--count', '100', '--model', model)
      page = next.models[model]
    }
  }
  throw new CliError(names.length ? `请指定可用的即梦音色：${names.join('、')}` : '当前即梦音色目录为空')
}

async function generation(call: ReadData, input: GenerationInput, mode: string, kinds: MediaKind[], api: Api, pinned?: string) {
  const args = ['--mode', mode, '--prompt', input.prompt]
  if (mode === 'tts') {
    const voice = await resolveVoice(call, input.voice)
    return { args: [...args, '--voice-name', voice], label: `配音 · ${voice}（按文字朗读，时长由即梦决定）` }
  }
  const choice = pinned || input.model
  const items = await readModels(call, input.kind, api, choice)
  const models = items.filter(item => item.modes.some(m => m.name === mode))
  const name = choice?.toLowerCase()
  const exact = models.filter(item => item.model.toLowerCase() === name)
  const matches = !name ? models : (exact.length || pinned) ? exact
    : models.filter(item => item.aliases?.some(alias => alias.toLowerCase() === name))
  if (matches.length !== 1) throw new CliError(models.length ? `请指定即梦模型：${models.map(m => m.model).join('、')}` : `即梦当前暂无 ${mode} 模型`)
  const [model] = matches
  const spec = model.modes.find(m => m.name === mode)!
  if (kinds.length || spec.references) {
    const refs = spec.references
    if (!refs || kinds.length < refs.min || kinds.length > refs.max
      || kinds.some(kind => !refs.types.some(t => t.mediaType === kind))
      || (refs.requireAnyOfTypes?.length && !kinds.some(kind => refs.requireAnyOfTypes?.includes(kind)))
      || refs.types.some(t => {
        const n = kinds.filter(kind => kind === t.mediaType).length
        return n < t.min || n > t.max
      })) throw new CliError('所选即梦模型未声明支持这组参考素材，请调整类型或数量')
  }
  args.push('--model', model.model)
  const flags = modeFlags(spec)
  const count = input.kind !== 'audio' && flags.has('count') ? 1 : undefined
  for (const [key, value] of Object.entries({ ratio: input.ratio, resolution: input.resolution, duration: input.duration, count })) {
    const rule = flags.get(key)
    if (value === undefined) {
      if (rule?.required) throw new CliError(`所选即梦模型需要指定 ${key}`)
      continue
    }
    if (!rule || !accepts(rule, value)) {
      throw new CliError(`所选即梦模型未声明支持 ${key}=${value}`)
    }
    args.push(`--${key}`, String(value))
  }
  const label = input.model && input.model !== model.model ? `${input.model} → ${model.model}` : model.model
  return { args, model: model.model, label: [label, input.ratio, input.resolution, input.duration !== undefined && `${input.duration} 秒`].filter(Boolean).join(' · ') }
}

// Allocate all public identities in the local draft, before any canvas operation.
function identity(jobId: string, purpose: string) {
  const hash = createHash('sha256').update(`${jobId}:${purpose}`).digest('hex')
  return `${hash.slice(0, 8)}-${hash.slice(8, 12)}-8${hash.slice(13, 16)}-a${hash.slice(17, 20)}-${hash.slice(20, 32)}`
}
export function dreaminaIdentity(projectId: string, jobId: string): Remote {
  return { projectId, nodeId: `node_${identity(jobId, 'node').replaceAll('-', '').slice(0, 10)}`,
    updateId: identity(jobId, 'update'), submitId: identity(jobId, 'submit') }
}
const projectArgs = (remote: Remote) => ['--project-id', remote.projectId]
const nodeArgs = (remote: Remote) => [...projectArgs(remote), '--node-id', remote.nodeId]

export function dreaminaMode({ kind, assetIds, mode }: GenerationInput) {
  if (kind === 'image') return assetIds.length ? 'i2i' : 't2i'
  if (kind === 'video') return assetIds.length || mode === 'animatic' ? 'm2v' : 't2v'
  return mode ?? 'music'
}

const draftVersion = (value: string | number) => typeof value === 'string' || Number.isSafeInteger(value) ? String(value) : ''

function digest(value: unknown) {
  const json = JSON.stringify(value, (_, item) => item && typeof item === 'object' && !Array.isArray(item)
    ? Object.fromEntries(Object.keys(item).sort().map(key => [key, item[key]])) : item)
  return createHash('sha256').update(json).digest('hex')
}

// A quote covers a price. Keep the actual saved recipe separate, including the order of the originals.
function recipe({ id, input, references }: GenerationJob, remote: Remote) {
  const model = input.model === remote.requestedModel ? remote.model : input.model
  return digest([id, remote.projectId, remote.nodeId, remote.updateId, remote.submitId, remote.mode, remote.model,
    input.kind, input.mode, input.prompt, model, input.voice, input.ratio, input.resolution, input.duration, input.assetIds,
    references?.map(asset => [asset.id, asset.kind, asset.path])])
}

function checkSaved(saved: SavedGeneration, { id, input }: GenerationJob, remote: Remote) {
  if (saved.outputCount !== undefined && saved.outputCount !== 1) throw new CliError('请在即梦画布中核对输出数量')
  if (remote.mode !== 'tts' && input.duration !== undefined && saved.durationSeconds !== undefined && saved.durationSeconds !== input.duration) {
    throw new CliError(`即梦将时长改为 ${saved.durationSeconds} 秒，请调整轨道或模型后重新询价`)
  }
  const requested = { mode: remote.mode, prompt: input.prompt, model: remote.model, voiceName: input.voice,
    ratio: input.ratio, resolution: input.resolution }
  const names = { mode: '模式', prompt: '描述', model: '模型', voiceName: '音色', ratio: '比例', resolution: '分辨率' }
  let complete = remote.mode === 'tts' || input.duration === undefined || saved.durationSeconds !== undefined
  for (const key of Object.keys(requested) as (keyof typeof requested)[]) {
    if (requested[key] === undefined) continue
    if (saved[key] === undefined) complete = false
    else if (saved[key] !== requested[key]) throw new CliError(`即梦保存的${names[key]}与生成草案不符，请核对画布`)
  }
  if (saved.references && (saved.references.length !== input.assetIds.length || saved.references.some((ref, index) =>
    ref.kind === 'node' || ref.id !== identity(id, `ref:${index}`)))) throw new CliError('即梦保存的参考素材或顺序与生成草案不符')
  return complete && (!input.assetIds.length || !!saved.references)
}

async function prepare(call: ReadData, open: OpenProject, job: GenerationJob, remote: Remote, api: Api) {
  const { input } = job
  const { kind, assetIds } = input
  const animatic = input.mode === 'animatic'
  const mode = dreaminaMode(input)
  if (kind === 'image' && !api.capabilities.download.length) throw new CliError('当前即梦 CLI 缺少原图下载接口')
  if (!api.capabilities.modes[kind].includes(mode)) throw new CliError(`当前即梦 CLI 未提供 ${mode} 创作能力`)
  if (kind === 'audio' && assetIds.length) throw new CliError('当前即梦音频接口未提供素材引用')
  if (kind === 'audio' && (input.ratio || input.resolution)) throw new CliError('请移除音频任务的画面比例和分辨率')
  if (mode === 'tts' && input.model) throw new CliError('即梦配音只选音色，请移除模型参数')
  if (kind !== 'audio' && input.mode && input.mode !== 'references' && !(kind === 'video' && animatic)) {
    throw new CliError('请核对生成模式和媒体类型')
  }
  if ((input.size && input.size !== 'auto') || (input.quality && input.quality !== 'auto')) throw new CliError('即梦使用比例和分辨率，请移除尺寸与质量选项')
  const assets = new Map(open.project.assets.map(a => [a.id, a]))
  const refs = assetIds.map(id => {
    const asset = assets.get(id)
    if (!asset) throw new CliError(`找不到参考素材：${id}`)
    return { kind: asset.kind, file: resolve(dirname(open.entry.file), asset.path) }
  })
  if (animatic && (refs[0]?.kind !== 'video' || (!input.trackId && refs.length !== 1))) throw new CliError('请重新准备分镜预演视频')
  await requireAccount(call)
  const plan = await generation(call, input, mode, refs.map(r => r.kind), api, remote.model)
  if (!api.has(`node create ${kind}`, ...plan.args.filter((_, i) => i % 2 === 0).map(arg => arg.slice(2)))) {
    throw new CliError('当前即梦 CLI 缺少所选模型要求的参数')
  }
  remote.mode = mode
  if (plan.model) remote.model = plan.model
  if (input.model && input.model !== plan.model) remote.requestedModel = input.model
  remote.label = plan.label
  const canvas = open.project.jobs.find(j => j.remote?.projectId === remote.projectId && j.remote.canvasUrl)?.remote
  if (canvas) remote.canvasUrl = canvas.canvasUrl
  else {
    const { project } = await call<{ project: { projectId: string; webUrl: string } }>('canvas', 'create', 'Oneiron', ...projectArgs(remote))
    if (project.projectId !== remote.projectId) throw new CliError('即梦画布身份与当前工程不符')
    remote.canvasUrl = project.webUrl
  }
  for (const [index, ref] of refs.entries()) {
    const id = identity(job.id, `ref:${index}`)
    const result = await call<{ resourceId: string; mediaType: string }>('resource', 'upload', ...projectArgs(remote),
      '--resource-id', id, '--file', ref.file, '--type', ref.kind)
    if (result.resourceId !== id || result.mediaType.toLowerCase() !== ref.kind) throw new CliError('即梦上传回执与参考素材不符')
    plan.args.push('--ref', `res:${id}`)
  }
  const saved = await call<{
    node?: SavedNode
    mutation: { savedDraftVersion: number | string; effectiveGeneration?: SavedGeneration }
  }>('node', 'create', kind, ...nodeArgs(remote), '--update-id', remote.updateId, '--title', 'Oneiron', ...plan.args)
  if (saved.node && saved.node.nodeId !== remote.nodeId) throw new CliError('即梦回执与保存的节点不符')
  const version = draftVersion(saved.mutation?.savedDraftVersion)
  if (!version) throw new CliError('即梦未返回保存版本，请核对画布中的节点')
  remote.draftVersion = version
  if (saved.mutation.effectiveGeneration) checkSaved(saved.mutation.effectiveGeneration, job, remote)
  if (saved.node?.generation && checkSaved(saved.node.generation, job, remote)) remote.generationHash = digest(saved.node.generation)
  remote.recipe = recipe(job, remote)
}

async function quote(call: ReadData, kind: MediaKind, remote: Remote, api: Api): Promise<Result> {
  const price = await call<{
    items: { nodeId: string; maxCredits?: number; error?: unknown }[]
    totalMaxCredits: number; draftVersion: number | string; confirmable?: boolean
  }>('node', 'quote', ...nodeArgs(remote))
  const [item] = price.items
  const total = price.totalMaxCredits
  const version = draftVersion(price.draftVersion)
  if (price.items.length !== 1 || item.nodeId !== remote.nodeId || item.error || price.confirmable === false
    || !version || !Number.isSafeInteger(total) || total < 0 || item.maxCredits !== total) {
    throw new CliError('即梦未提供完整报价，请核对画布中的节点')
  }
  if (version !== remote.draftVersion) {
    // Another node may have advanced the canvas. Only a matching readback can renew this card.
    const readback = remote.generationHash && api.has('node show', 'project-id', 'node-id')
      ? await call<{ items: { state: string; node?: SavedNode }[] }>('node', 'show', ...nodeArgs(remote)) : undefined
    const node = readback?.items.find(item => item.state === 'FOUND' && item.node?.nodeId === remote.nodeId)?.node
    if (!node?.generation || digest(node.generation) !== remote.generationHash) {
      throw new CliError('即梦画布版本已变，原卡片与当前节点无法核对。请按当前内容新建生成草案')
    }
    remote.draftVersion = version
  }
  remote.ceiling = String(total)
  const note = kind === 'image' ? '' : `。${unavailable}`
  return { status: 'quoted', remote, quote: `${remote.label} · 1 项，预计最多 ${total} 积分，确认上限 ${total} 积分${note}` }
}

function accepted(item: RunItem | undefined, remote: Remote): Result {
  if (item?.submitId === remote.submitId && item?.nodeId === remote.nodeId) {
    if (item.state?.toLowerCase() === 'accepted') return { status: 'submitted', remote }
    if (item.state?.toLowerCase() === 'rejected') return { status: 'failed', remote, error: '即梦拒绝了本次生成' }
  }
  return { status: 'unknown', remote, error: '即梦提交结果待核对，请查询原任务' }
}

async function inspect(call: ReadData, open: OpenProject, job: GenerationJob, remote: Remote, retrieve: boolean): Promise<Result> {
  const operation = await call<Operation>('operation', 'status', remote.submitId, ...projectArgs(remote))
  if (operation.operationRef !== remote.submitId || operation.submission?.state?.toLowerCase() === 'absent') {
    return { status: 'unknown', remote, error: '即梦未能定位原提交，请核对画布或积分记录' }
  }
  const state = operation.state.toLowerCase()
  if (state === 'running' || state === 'pending') return { status: remote.resourceId ? 'unknown' : 'submitted', remote }
  if (state === 'failed' || state === 'rejected') return { status: 'failed', remote, error: '即梦生成失败' }
  const [resource] = operation.resources ?? []
  if (state !== 'succeeded' || !resource || operation.resources.length !== 1 || resource.state.toLowerCase() !== 'succeeded' || !resource.resourceId) {
    return { status: 'unknown', remote, error: '原任务尚无可确认的唯一产物，请在即梦画布中核对' }
  }
  const id = resource.resourceId
  if (remote.resourceId && remote.resourceId !== id) return { status: 'unknown', remote, error: '即梦原任务的产物已变化，请核对画布' }
  const info = await call<{ resourceId: string; type: string; status: string }>('resource', 'get', id, ...projectArgs(remote))
  if (info.resourceId !== id || info.type.toLowerCase() !== job.input.kind || info.status.toLowerCase() !== 'success') {
    return { status: 'unknown', remote, error: '即梦素材与原任务不符或仍未就绪' }
  }
  remote.resourceId = id
  if (job.input.kind !== 'image') return { status: 'submitted', remote, error: `即梦资源已就绪。${unavailable}。` }
  if (!retrieve) return { status: 'submitted', remote, error: '即梦原图已就绪，请确认取回原件' }
  const root = resolve(dirname(open.entry.file), 'Cache')
  await mkdir(root, { recursive: true })
  const output = await mkdtemp(join(root, 'dreamina-'))
  const result = await call<{ resourceId: string; path: string; size: number; sha256: string }>('resource', 'download', id, ...projectArgs(remote), '--output', output)
  const file = resolve(output, result.path)
  if (result.resourceId !== id || result.size <= 0 || result.size !== (await stat(file)).size) throw new CliError('即梦已生成，下载的文件与回执不符')
  remote.sha256 = result.sha256
  return { status: 'done', remote, file }
}

/** The first human confirmation authorizes saving the plan and uploading the selected
 * references. Only a second confirmation of the displayed ceiling can spend credits. */
export async function runDreamina(open: OpenProject, job: GenerationJob, action: 'confirm' | 'status', run?: DreaminaRunner,
  guard?: CreationGuard): Promise<Result> {
  const remote: Remote = { ...job.remote }
  if (job.input.provider !== 'dreamina') return { status: job.status, error: '请选择即梦任务' }
  if (job.status === 'done' || job.status === 'failed') return { status: job.status, remote, error: job.error }
  const inspecting = job.status === 'submitted' || job.status === 'unknown'
  if (action === 'status' && !inspecting) return { status: job.status, remote, quote: job.quote, error: job.error }
  if (!remote.projectId || !remote.submitId) return { status: job.status, remote, error: '缺少即梦原任务标识' }
  let submitting = false
  try {
    const invoke = run ?? await localRunner()
    const call = client(args => {
      submitting = args[0] === 'node' && args[1] === 'run'
      return invoke(args)
    }, guard)
    const api = await discover(call)
    if (inspecting) {
      if (!api.capabilities.status) throw new CliError('当前即梦 CLI 缺少原任务查询接口')
      return await inspect(call, open, job, remote, action === 'confirm' && job.status === 'submitted' && !!remote.resourceId && api.capabilities.download.length > 0)
    }
    if (!api.capabilities.submit || !api.capabilities.quote || !remote.nodeId || !remote.updateId) {
      throw new CliError('缺少即梦提交接口或原报价标识')
    }
    if (job.status === 'draft' && !remote.draftVersion) await prepare(call, open, job, remote, api)
    if (!remote.draftVersion || remote.recipe !== recipe(job, remote)) {
      throw new CliError('生成卡片与原保存请求无法核对，请重新创建生成草案')
    }
    const review = async () => {
      const current = await quote(call, job.input.kind, remote, api)
      if (job.status !== 'quoted') return current
      if (current.quote !== job.quote || remote.draftVersion !== job.remote?.draftVersion || remote.ceiling !== job.remote?.ceiling) {
        return { ...current, error: '即梦报价或画布已更新，请核对后重新确认' }
      }
    }
    const pending = await review()
    if (pending) return pending
    const approval = await call<{ creditConfirmationToken: string; creditCeiling: number; draftVersion?: number | string }>(
      'node', 'confirm', ...nodeArgs(remote), '--credit-ceiling', remote.ceiling)
    if (!approval.creditConfirmationToken || String(approval.creditCeiling) !== remote.ceiling) throw new CliError('即梦未确认所选积分上限')
    // A credit token alone says nothing about edits made during confirmation.
    if (approval.draftVersion === undefined) {
      const changed = await review()
      if (changed) return changed
    } else if (draftVersion(approval.draftVersion) !== remote.draftVersion) throw new CliError('即梦确认时画布已变化，请重新核对生成草案')
    const result = await call<{ items: RunItem[] }>('node', 'run', ...nodeArgs(remote), '--submit-id', remote.submitId, '--credit-token', approval.creditConfirmationToken)
    return accepted(result.items[0], remote)
  } catch (error) {
    if (inspecting) return { status: job.status, remote, error: errorText(error) }
    if (submitting) {
      if (error instanceof CliError && error.item?.state) return accepted(error.item, remote)
      const unconfirmed = error instanceof CliError && error.code === 10 && error.confirmationRequired
        && error.item?.nodeId === remote.nodeId && error.item?.submitId === remote.submitId && error.submissionPhase !== 'after_submit'
      if (!unconfirmed && !(error instanceof CliError && error.submissionPhase === 'before_submit')) {
        return { status: 'unknown', remote, error: errorText(error) }
      }
    }
    delete remote.ceiling
    const message = error instanceof CliError && error.code === 10 ? '即梦需要重新核价，请再次查看报价' : errorText(error)
    return { status: 'draft', remote, quote: undefined, error: message }
  }
}
