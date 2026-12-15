import { randomUUID } from 'node:crypto'
import { readFile, unlink } from 'node:fs/promises'
import { basename, dirname, join, relative } from 'node:path'
import type { Asset, CreationGuard, GenerationInput, GenerationJob, OpenProject, Track } from '../../shared/creation'
import { resolveCodexImageRequestModel, resolveCodexImageRequestQuality, resolveCodexImageRequestSize,
  validateImageReferencePaths } from '../../shared/image-generation'
import { inspectGeneratedPng, validateImagePrompt } from '../agent/codex-image-transport'
import { importAssets, original } from './assets'
import { dreaminaIdentity, dreaminaMode, runDreamina } from './dreamina'
import { resolveGenerationInput } from './entities'
import type { CreationProjects } from './projects'
import { compileTrack } from './storyboard'
import { framesToSeconds, selectVersion } from './timeline'

// Pending jobs keep the local cut they were prepared against, including across restarts.
type Job = GenerationJob & { selectionAtPrepare?: Pick<Track, 'selectedId' | 'preview'> }

function sourceTrack({ project }: OpenProject, { sequenceId, trackId, kind }: GenerationInput) {
  const index = project.sequences.findIndex(s => s.id === sequenceId)
  const sequence = project.sequences[index]
  const track = sequence?.tracks.find(t => t.id === trackId)
  if ((kind === 'video' && track?.kind === 'aiVideo') || (kind === 'audio' && track?.kind === 'aiAudio')) {
    return { index, sequence, track }
  }
}

async function prepare(open: OpenProject, source: GenerationInput, origin: string): Promise<Job> {
  const { project } = open
  const { sequenceId, trackId, kind, provider, prompt, assetIds = [], model, size, quality, duration, ratio, resolution, voice, mode } = source
  const entities = source.entities?.map(({ entityId, variantId }) => ({ entityId, variantId }))
  let request: GenerationInput = { kind, provider, prompt, assetIds, entities, model, size, quality, duration, ratio, resolution, voice, mode }
  if (sequenceId || trackId) {
    if (!sequenceId || !trackId) throw new Error('请选择短片和 AI 轨道')
    request = compileTrack(project, sequenceId, trackId)
    if (provider !== request.provider || kind !== request.kind) throw new Error('生成服务或类型与 AI 轨道不符')
  }
  if (!['codex', 'dreamina'].includes(provider) || !['image', 'video', 'audio'].includes(kind)) throw new Error('请选择生成服务和媒体类型')
  const take = trackId ? sourceTrack(open, request) : undefined
  const extras = request.mode === 'animatic' ? [...new Set(take?.track.director?.animaticAssetIds)] : []
  if (extras.length) request.assetIds.push(...extras)
  const input = resolveGenerationInput(project, request)
  if (!input.prompt.trim()) throw new Error('请填写生成描述')
  if (input.mode !== 'tts') delete input.voice
  if (input.mode === 'animatic' && sequenceId && trackId) {
    const { renderAnimatic } = await import('./render')
    const file = await renderAnimatic(open, sequenceId, trackId)
    const [video] = await importAssets(open, [file])
    // Images used in the edit stay inside the silent film. Only explicitly
    // selected companion files travel separately, in the order shown.
    input.assetIds = [video.id, ...extras]
  }
  const assets = new Map(project.assets.map(asset => [asset.id, asset]))
  const references = input.assetIds.map(id => original(assets.get(id)!))
  const id = randomUUID()
  const job: Job = { id, createdAt: Date.now(), origin, input, status: 'draft' }
  if (!trackId && (request.prompt !== input.prompt || !assetIds.length && input.assetIds.length)) {
    job.draft = { prompt: request.prompt, assetIds: [...assetIds] }
  }
  if (references.length) job.references = references
  if (take) {
    const { track, sequence } = take
    // Entity covers may have turned a text-only draft into a reference request.
    if (track.modelSpec && track.modelSpec.mode !== dreaminaMode(input)) {
      input.duration = framesToSeconds(sequence, track.duration)
    }
    if (track.selectedId || track.preview) job.selectionAtPrepare = { selectedId: track.selectedId, preview: track.preview }
  }
  if (provider === 'codex') {
    if (kind !== 'image') throw new Error('Codex Images 仅接受图像任务')
    validateImagePrompt(input.prompt)
    input.model = resolveCodexImageRequestModel(input.model)
    input.size = resolveCodexImageRequestSize(input.size)
    input.quality = resolveCodexImageRequestQuality(input.quality)
    validateImageReferencePaths(references.map(asset => asset.path))
  } else job.remote = { ...dreaminaIdentity(project.id, id), mode: dreaminaMode(input) }
  return job
}

function requestView(open: OpenProject, job: Job): OpenProject {
  return job.references ? { entry: open.entry, project: { ...open.project, assets: job.references } } : open
}

// Codex already published the PNG at the final, reviewed path. Index it in place, even
// after an interruption between publishing the file and checkpointing the result.
async function indexCodex(open: OpenProject, job: Job): Promise<Asset> {
  const root = dirname(open.entry.file)
  const path = `assets/${job.id}.png`
  const { describeMedia } = await import('./media')
  const media = await describeMedia(root, path).catch(() => undefined)
  const dimensions = media?.width && media.height ? media : inspectGeneratedPng(await readFile(join(root, path)))
  const asset: Asset = { ...dimensions, id: randomUUID(), kind: 'image', name: basename(path), path,
    tags: [], folder: '', updatedAt: Date.now() }
  open.project.assets.push(asset)
  return asset
}

function finish(open: OpenProject, job: Job, asset: Asset) {
  job.status = 'done'
  job.outputId = asset.id
  asset.jobId = job.id
  delete job.error
  const { sequenceId, trackId } = job.input
  if (!sequenceId || !trackId) return
  const previous = job.selectionAtPrepare
  delete job.selectionAtPrepare
  const target = sourceTrack(open, job.input)
  if (target && !target.track.locked) {
    const { index, sequence, track } = target
    // A later choice owns both the picture and its paired sound. Add this take without re-pairing.
    if (track.selectedId !== previous?.selectedId || !!track.preview !== !!previous?.preview) {
      const versions = [...(track.versions ?? []), asset.id]
      const tracks = sequence.tracks.map(t => t === track ? { ...track, versions } : t)
      open.project.sequences[index] = { ...sequence, tracks, updatedAt: Date.now() }
      return
    }
  }
  try { selectVersion(open.project, sequenceId, trackId, asset.id) }
  catch (error) { job.error = `结果已入库，轨道未切换：${(error as Error).message}` }
}

async function importResult(open: OpenProject, job: Job, file: string) {
  const [asset] = await importAssets(open, [file])
  if (asset.kind !== job.input.kind) {
    open.project.assets.pop()
    await unlink(join(dirname(open.entry.file), asset.path))
    throw new Error('导入的文件类型与原任务不符')
  }
  finish(open, job, asset)
}

async function execute(open: OpenProject, job: Job, action: 'confirm' | 'status', agentDir: string, guard: CreationGuard) {
  const view = requestView(open, job)
  if (job.input.provider === 'codex') {
    if (action === 'confirm') {
      const { runCodex } = await import('./codex')
      await runCodex(view, job, agentDir, guard)
    }
    try { finish(open, job, await indexCodex(open, job)) }
    catch {
      job.status = 'unknown'
      job.error = `请核对 assets/${job.id}.png，Codex 未提供远端进度查询；生成可能已消耗额度。`
    }
    return
  }
  const result = await runDreamina(view, job, action, undefined, guard)
  // A provider can finish before the original reaches this project. Only finish() records delivery.
  job.status = result.status === 'done' ? 'submitted' : result.status
  if (result.remote) job.remote = result.remote
  job.error = result.error
  if (result.quote || result.status === 'draft') job.quote = result.quote
  if (result.quote && result.remote?.model) job.input = { ...job.input, model: result.remote.model }
  if (action === 'confirm' && result.file) {
    try {
      await importResult(open, job, result.file)
    } catch {
      job.status = 'submitted'
      job.error = `结果未入库，请核对已取回的原件：${relative(dirname(open.entry.file), result.file)}`
    }
  }
}

/** The caller owns the serialized project and revision. Checkpoints record facts outside
 * the undo stack. Commit each item separately so a later failure leaves earlier work intact. */
export async function runGeneration(projects: CreationProjects, open: OpenProject, op: string, args: Record<string, unknown>,
  origin: string, agentDir: string, guard: CreationGuard): Promise<OpenProject> {
  guard()
  const { project } = open
  open = { ...open, project: { ...project, jobs: [...project.jobs], assets: [...project.assets], sequences: [...project.sequences] } }
  if (op === 'generate.prepare') {
    if (!Array.isArray(args.inputs) || !args.inputs.length) throw new Error('请提供生成内容')
    for (const input of args.inputs) {
      open.project.jobs.push(await prepare(open, input, origin))
      guard()
    }
    return projects.checkpoint(open)
  }
  if (op !== 'generate.status' && origin !== 'window') throw new Error('请在创作窗口确认、取消任务或关联原件')
  if (op === 'generate.attach') {
    const index = project.jobs.findIndex(job => job.id === args.id)
    const original = project.jobs[index]
    if (!original || original.input.provider !== 'dreamina' || !['video', 'audio'].includes(original.input.kind)) {
      throw new Error('请选择即梦视频或音频任务')
    }
    // Only inspect() records a resource ID, after matching the original operation and media type.
    const { remote } = original
    if (original.status !== 'submitted' || !remote?.projectId || !remote.submitId || !remote.resourceId) {
      throw new Error('请先查询原任务，确认唯一资源已就绪')
    }
    if (typeof args.path !== 'string' || !args.path.trim()) throw new Error('请填写从即梦导出的原件路径')
    const job = { ...original, remote: { ...remote, delivery: 'manual' } }
    await importResult(open, job, args.path)
    open.project.jobs[index] = job
    return projects.checkpoint(open)
  }
  if (op !== 'generate.confirm' && op !== 'generate.cancel' && op !== 'generate.status') throw new Error('未知生成操作')
  if (!Array.isArray(args.ids) || !args.ids.length) throw new Error('请选择生成任务')
  const byId = new Map(open.project.jobs.map((job, i) => [job.id, i]))
  const indices = [...new Set(args.ids)].map(id => {
    const index = byId.get(id)
    if (index === undefined) throw new Error(`找不到生成任务：${id}`)
    return index
  })
  if (op === 'generate.cancel') {
    const chosen = new Set(indices)
    const kept = open.project.jobs.filter(({ status }, i) => !chosen.has(i) || (status !== 'draft' && status !== 'quoted'))
    if (kept.length === open.project.jobs.length) return open
    open.project.jobs = kept
    return projects.checkpoint(open)
  }
  const action = op === 'generate.status' ? 'status' : 'confirm'
  for (const index of indices) {
    const job = { ...open.project.jobs[index] }
    if (job.status === 'done' || job.status === 'failed') continue
    const pending = job.status === 'submitted' || job.status === 'unknown'
    if (action === 'status' && !pending) continue
    const codex = job.input.provider === 'codex'
    if (action === 'confirm' && pending && (codex || job.input.kind !== 'image' || job.status !== 'submitted' || !job.remote?.resourceId)) continue
    guard()
    // Only the local copy can proceed to payment. A restart always sees the original
    // submit ID in the query-only state, even if the provider never replies.
    if (action === 'confirm' && (job.status === 'quoted' || codex)) {
      open.project.jobs[index] = { ...job, status: 'unknown', error: '提交结果待核对，请查询原任务' }
      open = await projects.checkpoint(open)
      try { guard() }
      catch (error) {
        // Nothing has been dispatched yet. Restore the draft or quote, without retrying it.
        open.project.jobs[index] = job
        await projects.checkpoint(open)
        throw error
      }
    }
    try { await execute(open, job, action, agentDir, guard) }
    catch (error) {
      job.status = codex ? 'failed' : open.project.jobs[index].status
      job.error = codex && error instanceof Error ? error.message : '即梦操作中断，请核对原任务'
    }
    open.project.jobs[index] = job
    open = await projects.checkpoint(open)
  }
  return open
}
