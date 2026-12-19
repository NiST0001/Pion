import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { CREATION_BATCH_OPERATIONS } from '../../shared/capabilities'
import type { CreationActor, CreationCommand, CreationGuard, GenerationJob, OpenProject, ProjectEntry } from '../../shared/creation'
import { writeAtomicJson } from '../atomic-json-file'
import { applyAssetEdit, deleteAssets, importRendered, transferAssets, type AssetRename, type ItemProgress } from './assets'
import { trackSelection } from './assets-track'
import { assetLayout, createAssetFolder, defaultCanvas, editFolder, folderBranch, forgetFolders, primary, videoFolder } from './folders'
import { applyEntityEdit } from './entities'
import { lanes, owner, subject } from './lanes'
import { hoverPreview, libraryHome, projectView, sequencePoster } from './library'
import { editNodes, nodeOutputs } from './nodes'
import { CreationProjects } from './projects'
import { applyTimelineEdit } from './timeline'
import { editable } from './trim'

type Grants = Record<string, CreationActor[]>
const localEdits: readonly string[] = CREATION_BATCH_OPERATIONS
const matches = (a: CreationActor, b: CreationActor) => a.kind === b.kind && a.id === b.id

function resolveEntry(entries: ProjectEntry[], key: unknown) {
  const byId = entries.find(item => item.id === key)
  if (byId) return byId
  const named = entries.filter(item => item.name === key)
  if (named.length > 1) throw new Error(`工程重名，请指定 ID：${named.map(item => item.id).join('、')}`)
  if (!named.length) throw new Error('找不到可用工程，请检查工程名称或授权')
  return named[0]
}

async function edit(draft: OpenProject, { op, args }: CreationCommand, moves: AssetRename[], progress?: ItemProgress) {
  switch (op) {
    case 'rename': draft.project.name = String(args.name ?? ''); return
    case 'types.save': case 'entities.save': case 'entities.remove': return applyEntityEdit(draft.project, op, args)
    case 'sequences.save': case 'timeline.edit': {
      const id = op === 'sequences.save' ? (args.sequence as { id?: string }).id : args.sequenceId
      const sequences = draft.project.sequences
      const index = sequences.findIndex(s => s.id === id)
      // Materialize the same lane IDs shown on open, including in an old project.
      if (index >= 0) sequences[index] = lanes(sequences[index])
      applyTimelineEdit(draft.project, op, args)
      const saved = index < 0 ? sequences.length - 1 : index
      sequences[saved] = lanes(sequences[saved])
      return
    }
    case 'assets.import': case 'assets.relink': case 'assets.update': return applyAssetEdit(draft, op, args, progress, moves)
    case 'batch': {
      if (!Array.isArray(args.edits) || !args.edits.length) throw new Error('请指定一组编辑')
      for (const command of args.edits) {
        if (!localEdits.includes(command.op)) throw new Error(`此操作需单独执行：${command.op}`)
        await edit(draft, command, moves)
      }
      return
    }
    default: throw new Error('未知创作操作')
  }
}

export class CreationWorkspace {
  private readonly projects: CreationProjects
  private readonly grantsFile: string

  constructor(userData: string, private readonly agentDir: string) {
    this.projects = new CreationProjects(userData)
    this.grantsFile = join(userData, 'creation', 'grants.json')
  }

  async collect(entry: ProjectEntry, job: GenerationJob, guard: CreationGuard) {
    const { collectVisual } = await import('./generation')
    return collectVisual(this.projects, entry, job, guard)
  }

  private async permissions(): Promise<Grants> {
    try { return JSON.parse(await readFile(this.grantsFile, 'utf8')) }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
      return {}
    }
  }

  async run(command: CreationCommand, guard: CreationGuard, actor?: CreationActor, progress?: ItemProgress) {
    const { op, args } = command
    const projects = this.projects
    if (op === 'home' && !actor) return libraryHome(projects)
    if (op === 'hover' && !actor) return { hover: await hoverPreview(projects, args) }
    if (op === 'providers') {
      const { providerCapabilities } = await import('./providers')
      return { providers: await providerCapabilities() }
    }
    const grants = await this.permissions()
    const permission = (id: string) => actor && grants[id]?.find(item => matches(item, actor))
    const present = async (open: OpenProject, notice?: string) => {
      const { id } = open.entry
      const history = projects.history(id)
      const project = { ...open.project, sequences: open.project.sequences.map(lanes) }
      if (actor) return { project, ...history, notice }
      project.nodeCanvases ??= [defaultCanvas]
      const savePosition = args.position && (op === 'save' || op === 'timeline.edit' || op === 'sequences.save')
      const videoPosition = await (savePosition ? projects.savePosition(project, args.position, guard)
        : projects.position(project)).catch(error => {
        // The edit already committed. A local viewing preference has its own outcome.
        notice = [notice, `剪辑位置：${error.message}`].filter(Boolean).join(' · ')
      })
      // GPUI merges partial replies. Explicitly clear the other project's editor credit on a fresh project.
      const layout = assetLayout(project)
      const folders = [...layout.folders].map(([id, name]) => ({ id, name }))
      return { ...projectView({ ...open, project }), assetFolders: folders, assetTree: layout.tree, assetDirectories: Object.fromEntries(layout.directories), nodeOutputs: nodeOutputs(project), videoPosition, entries: await projects.list(), grants: grants[id] ?? [],
        ...history, lastEdit: history.lastEdit ?? null, notice }
    }
    guard()
    switch (op) {
      case 'create': return present(await projects.create(String(args.directory ?? ''), String(args.name ?? '')))
      case 'relocate': case 'import': return present(await projects.register(String(args.file), op === 'relocate' ? String(args.projectId) : undefined))
      case 'unpack': {
        const { unpackProject } = await import('./archive')
        const file = await unpackProject(String(args.file), String(args.directory), progress)
        return present(await projects.register(file))
      }
      case 'forgetRecent':
        await projects.forgetRecent(String(args.projectId))
        return libraryHome(projects)
    }

    const entries = (await projects.list()).filter(entry => !actor || permission(entry.id))
    if (op === 'home') return { entries: entries.map(({ id, name }) => ({ id, name })) }
    const entry = resolveEntry(entries, args.projectId)
    const { id } = entry
    const caller = permission(id)
    const origin = caller ? `${caller.kind === 'bot' ? '智能体' : '会话'} · ${caller.name}` : 'window'
    guard()
    if (!actor && op === 'deletePreview') {
      const { project } = await projects.readEntry(entry)
      return { deletion: { projectId: id, file: entry.file, revision: project.revision,
        videos: project.sequences.length, assets: project.assets.length } }
    }
    if (op === 'open') return present(await projects.open(id, !actor))
    if (op === 'grants.set') {
      const updated = { ...grants, [id]: args.grants as CreationActor[] }
      await writeAtomicJson(this.grantsFile, updated, guard)
      return { grants: updated[id] }
    }
    const revision = args.revision as number
    if (op === 'preview' && !actor && args.poster === true) {
      return { poster: await sequencePoster(projects, entry, revision, String(args.sequenceId)) }
    }
    if ((op === 'assets.copy' || op === 'assets.move') && !actor) {
      return present(await projects.edit(id, revision, origin, project => applyAssetEdit({ entry, project }, op, args, progress), guard))
    }
    if (op === 'assets.createFolder' && !actor) {
      let createdFolder = ''
      const result = await projects.edit(id, revision, origin, project => {
        createdFolder = createAssetFolder(project, String(args.name ?? ''), args.parent as string | undefined)
      }, guard)
      return { ...await present(result), createdFolder }
    }
    if (op === 'folders.edit' && !actor) {
      return present(await projects.edit(id, revision, origin, project => editFolder(project, args), guard))
    }
    if (op === 'sequences.remove' && !actor) {
      const updated = await projects.edit(id, revision, origin, project => {
        const index = project.sequences.findIndex(s => s.id === args.sequenceId)
        if (index < 0) throw new Error('找不到要删除的视频')
        const parent = project.sequences.find(s => s.compositions?.some(part =>
          part.angles.some(angle => angle.sequenceId === args.sequenceId)))
        if (parent) throw new Error(`请先在「${parent.name}」中移除此视频的机位引用`)
        project.sequences.splice(index, 1)
      }, guard)
      return { ...await present(updated), ...await libraryHome(projects) }
    }
    if (op === 'nodes.edit' && !actor) {
      return present(await projects.edit(id, revision, origin, project => editNodes(project, args.edits), guard))
    }
    if (op === 'undo' || op === 'redo') return present(await projects[op](id, revision, guard))
    const merge = localEdits.includes(op) || op === 'batch'
    if (merge || op === 'rename' || op === 'assets.import' || op === 'assets.relink') {
      const open = await projects.edit(id, revision, origin, (project, moves) => edit({ entry, project }, command, moves, progress), guard, merge)
      return present(open)
    }
    if (op === 'nodes.audio' && !actor) {
      const { renderNodeAudio } = await import('./nodes-audio')
      return present(await projects.edit(id, revision, origin, project =>
        renderNodeAudio({ entry, project }, args.nodeId, args.join === true, guard), guard), '音频已加入素材库')
    }
    const snapshot = !actor && (op === 'generate.preview' || op === 'providers.models')
    const open = snapshot ? await projects.readEntry(entry) : await projects.open(id)
    // Background delivery can publish between a window read and its turn in the queue.
    // The account catalog has no timeline input. Other reads must use a matching snapshot.
    if (open.project.revision !== revision && !(op === 'providers.models' && !actor)) {
      const staleProject = { id, revision: open.project.revision }
      if (!actor && (op === 'playback.live' || op === 'generate.preview')) return { staleProject }
      throw Object.assign(new Error('工程版本已更新，请刷新后再操作'), { staleProject })
    }
    guard()
    switch (op) {
      case 'deleteProject': {
        if (actor || args.projectId !== id || args.file !== entry.file) throw new Error('请在创作窗口重新确认工程路径')
        await projects.deleteProject(open)
        delete grants[id]
        await writeAtomicJson(this.grantsFile, grants)
        return { ...await libraryHome(projects), deletedProject: id, deletion: null }
      }
      case 'folders.delete': {
        if (actor) throw new Error('请在创作窗口删除文件夹')
        const { branch } = folderBranch(open.project, String(args.id))
        const ids = open.project.assets.filter(a => branch.has(primary(a))).map(a => a.id)
        const notice = ids.length ? await deleteAssets(open, ids) : undefined
        if (!notice) forgetFolders(open.project, branch)
        return present(await projects.checkpoint(open), notice)
      }
      case 'history.delete': {
        if (actor) throw new Error('请在创作窗口删除历史')
        const { project } = open
        const job = project.jobs.find(j => j.id === args.id)
        const node = project.nodes?.find(n => n.id === (job?.nodeId ?? args.nodeId))
        if (job ? !['done', 'failed'].includes(job.status) :
          !node?.audioOutputs?.some(t => t.assetId === args.assetId)) throw new Error('请选择已结束的历史记录')
        const ids = new Set<string>()
        if (job?.nodeId) {
          for (const a of project.assets) {
            if (a.jobId === job.id || job.outputIds?.includes(a.id) || job.outputId === a.id) ids.add(a.id)
          }
        } else if (!job) ids.add(String(args.assetId))
        const remaining: string[] = []
        if (job && args.assetId !== undefined) {
          if (typeof args.assetId !== 'string' || !ids.has(args.assetId)) throw new Error('请重新选择节点结果')
          for (const key of job.outputIds ?? ids) if (key !== args.assetId && ids.has(key)) remaining.push(key)
          ids.clear()
          ids.add(args.assetId)
        }
        const files = project.assets.filter(a => ids.has(a.id)).map(a => a.id)
        const notice = files.length ? await deleteAssets(open, files) : undefined
        if (node?.assetId && ids.has(node.assetId) && !project.assets.some(a => a.id === node.assetId)) delete node.assetId
        if (!notice) {
          if (job && remaining.length) {
            job.outputIds = remaining
            job.outputId = remaining[0]
          } else if (job) {
            project.jobs = project.jobs.filter(j => j !== job)
            for (const asset of project.assets) if (asset.jobId === job.id) delete asset.jobId
          } else if (node) node.audioOutputs = node.audioOutputs?.filter(t => t.assetId !== args.assetId)
        }
        return present(await projects.checkpoint(open), notice)
      }
      case 'assets.delete': {
        if (actor) throw new Error('请在创作窗口删除素材')
        const notice = await deleteAssets(open, args.ids)
        return present(await projects.checkpoint(open), notice)
      }
      case 'save':
        await writeAtomicJson(entry.file, open.project, guard)
        return present(open, `已保存「${open.project.name}」· 修订 ${revision}`)
      case 'copy': return present(await projects.copy(id, String(args.directory ?? ''), String(args.name ?? '')))
      case 'pack': {
        const { packProject } = await import('./archive')
        await packProject(open, String(args.file), progress)
        return present(open, `已打包到 ${args.file}`)
      }
      case 'transfer': {
        const target = resolveEntry(entries, args.targetId)
        if (id === target.id) throw new Error('请选择其他工程')
        const dest = await projects.open(target.id)
        const source = args.trackId === undefined ? open : trackSelection(open, args)
        const selection = args.trackId === undefined ? args : { sequenceIds: [source.project.sequences[0].id] }
        const transferred = await projects.edit(target.id, dest.project.revision, origin,
          project => transferAssets(source, { entry: target, project }, selection, progress), guard)
        return present(actor ? transferred : open, `已复制到「${target.name}」`)
      }
      case 'exchange.import': case 'exchange.export': {
        const { exchange } = await import('./exchange')
        if (op === 'exchange.export') return present(open, await exchange(open, op, args))
        let notice = ''
        const updated = await projects.edit(id, revision, origin, async project => {
          notice = await exchange({ entry, project }, op, args)
        }, guard)
        return present(updated, notice)
      }
      case 'proxies.list': case 'proxies.build': case 'proxies.clear': case 'proxies.relink': {
        const { proxyAction } = await import('./proxies')
        if (op !== 'proxies.relink') return { proxies: await proxyAction(open, op, args, progress) }
        const updated = await projects.edit(id, revision, origin, async project => {
          await proxyAction({ entry, project }, op, args, progress)
        }, guard)
        return { ...await present(updated, '已重连素材'), proxies: await proxyAction(updated, 'proxies.list', {}) }
      }
      case 'captions.import': case 'captions.export': {
        const { captionFile } = await import('./captions')
        const sequence = open.project.sequences.find(item => item.id === args.sequenceId)
        if (!sequence) throw new Error('请选择视频')
        await captionFile(sequence, op, String(args.file))
        if (op === 'captions.export') return present(open, `已导出字幕到 ${args.file}`)
        return present(await projects.edit(id, revision, origin, project => {
          applyTimelineEdit(project, 'sequences.save', { sequence })
        }, guard))
      }
      case 'generate.preview': {
        if (actor) throw new Error('请在创作窗口预览')
        const { previewGeneration } = await import('./generation')
        return { generationPreview: await previewGeneration(open, args) }
      }
      case 'generate.prepare': case 'generate.confirm': case 'generate.cancel': case 'generate.status': case 'generate.attach': {
        const { runGeneration } = await import('./generation')
        const result = await runGeneration(projects, open, op, args, origin, this.agentDir, guard)
        const job = op === 'generate.confirm' && result.project.jobs.length > open.project.jobs.length ? result.project.jobs.at(-1) : undefined
        const kind = job?.input.kind === 'image' ? '图像' : '视频'
        const notice = job && (job.error ?? (job.status === 'done' ? `已生成${kind}并加入素材库`
          : job.input.kind === 'image' ? undefined : '已提交视频生成，可在「生成任务」查看进度。'))
        const view = await present(result, notice)
        return args.image && job?.outputId ? { ...view, imageOutputId: job.outputId } : view
      }
      case 'previews.rebuild': {
        const { rebuildPreviews } = await import('./media')
        await rebuildPreviews(open, args.ids as string[] | undefined, progress)
        return present(open, '已补齐可用素材的预览')
      }
      case 'recording.take': {
        const { recordTake } = await import('./recording')
        return present(await projects.edit(id, revision, origin,
          project => recordTake({ entry, project }, args, guard), guard), '录音已保存到新音轨')
      }
      case 'providers.models': {
        const { providerModels } = await import('./providers')
        return { modelCatalog: await providerModels(args.provider, args.kind, guard, args.model) }
      }
      case 'compare': {
        const { compareFrames } = await import('./compare')
        return { comparison: await compareFrames(open, args) }
      }
      case 'frames.analyze': {
        const { analyzeFrames } = await import('./analysis')
        return { analysisFrames: await analyzeFrames(open, args, progress) }
      }
      case 'frames.capture': {
        const { renderPreview } = await import('./render')
        const sequenceId = String(args.sequenceId)
        const frame = Number(args.frame)
        const sequence = open.project.sequences.find(s => s.id === sequenceId)
        if (!sequence) throw new Error('请选择视频')
        const track = subject(sequence, args.trackId)
        if (args.trackId && (!track || track.kind !== 'aiVideo' || frame < track.start || frame >= track.start + track.duration)) {
          throw new Error('请选择播放头所在的视频生成片段')
        }
        if (track) editable(owner(sequence, track.id)!)
        const file = await renderPreview(open, sequenceId, frame)
        guard()
        const next = await projects.edit(id, revision, origin, async project => {
          const still = await importRendered({ entry, project }, file, videoFolder(sequenceId), `${sequence.name} · 第 ${frame} 帧`)
          if (track) {
            applyTimelineEdit(project, 'timeline.edit', { sequenceId, edits: [{ op: 'frame.set',
              args: { trackId: track.id, at: frame - track.start, assetId: still.id } }] })
          }
        }, guard)
        return present(next, '已将当前帧保存到素材库')
      }
      case 'mix.analyze': {
        const { renderPlayback } = await import('./render')
        const { analyzeBus } = await import('./mix')
        const sequenceId = String(args.sequenceId)
        const { file, hasAudio } = await renderPlayback(open, sequenceId)
        if (!hasAudio) throw new Error('当前视频没有可分析的音轨')
        return { analysis: { projectId: id, revision, sequenceId, ...await analyzeBus(file) } }
      }
      case 'render': case 'preview': case 'playback': case 'playback.live': {
        const { renderSequence, renderPreview, renderPlayback, livePlan } = await import('./render')
        const sequenceId = String(args.sequenceId)
        guard()
        if (op === 'playback' || op === 'playback.live') {
          const useProxies = args.useProxies === true
          const source = useProxies ? await (await import('./proxies')).withProxies(open) : open
          const owner = { projectId: id, revision, sequenceId, useProxies }
          if (op === 'playback.live') {
            const compositionId = args.compositionId as string | undefined
            const live = livePlan(source, sequenceId, compositionId, Number(args.start ?? 0))
            return { playback: { ...owner, compositionId, live, hasAudio: !!live.audio } }
          }
          return { playback: { ...owner, ...await renderPlayback(source, sequenceId, progress) } }
        }
        if (op === 'preview') {
          const frame = Number(args.frame)
          const file = await renderPreview(open, sequenceId, frame)
          return { preview: { projectId: id, revision, sequenceId, frame, file } }
        }
        await renderSequence(open, sequenceId, String(args.file), args, progress)
        return present(open, `已导出到 ${args.file}`)
      }
      default: throw new Error('未知创作操作')
    }
  }
}
