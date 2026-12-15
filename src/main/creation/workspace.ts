import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { CREATION_BATCH_OPERATIONS } from '../../shared/capabilities'
import type { CreationActor, CreationCommand, CreationGuard, OpenProject, ProjectEntry } from '../../shared/creation'
import { writeAtomicJson } from '../atomic-json-file'
import { applyAssetEdit, importAssets, transferAssets } from './assets'
import { trackSelection } from './assets-track'
import { applyEntityEdit } from './entities'
import { hoverPreview, libraryHome, projectView } from './library'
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

async function edit(draft: OpenProject, { op, args }: CreationCommand) {
  switch (op) {
    case 'rename': draft.project.name = String(args.name ?? ''); return
    case 'types.save': case 'entities.save': case 'entities.remove': return applyEntityEdit(draft.project, op, args)
    case 'sequences.save': case 'timeline.edit': return applyTimelineEdit(draft.project, op, args)
    case 'assets.import': case 'assets.relink': case 'assets.update': return applyAssetEdit(draft, op, args)
    case 'batch': {
      if (!Array.isArray(args.edits) || !args.edits.length) throw new Error('请指定一组编辑')
      for (const command of args.edits) {
        if (!localEdits.includes(command.op)) throw new Error(`此操作需单独执行：${command.op}`)
        await edit(draft, command)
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

  private async permissions(): Promise<Grants> {
    try { return JSON.parse(await readFile(this.grantsFile, 'utf8')) }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
      return {}
    }
  }

  async run(command: CreationCommand, guard: CreationGuard, actor?: CreationActor, progress?: (frame: number, total: number) => void) {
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
      if (actor) return { project: open.project, ...history, notice }
      const savePosition = args.position && (op === 'save' || op === 'timeline.edit' || op === 'sequences.save')
      const videoPosition = await (savePosition ? projects.savePosition(open.project, args.position, guard)
        : projects.position(open.project)).catch(error => {
        // The edit already committed. A local viewing preference has its own outcome.
        notice = [notice, `剪辑位置：${error.message}`].filter(Boolean).join(' · ')
      })
      // GPUI merges partial replies. Explicitly clear the other project's editor credit on a fresh project.
      return { ...projectView(open), videoPosition, entries: await projects.list(), grants: grants[id] ?? [],
        ...history, lastEdit: history.lastEdit ?? null, notice }
    }
    guard()
    switch (op) {
      case 'create': return present(await projects.create(String(args.directory ?? ''), String(args.name ?? '')))
      case 'relocate': case 'import': return present(await projects.register(String(args.file), op === 'relocate' ? String(args.projectId) : undefined))
      case 'unpack': {
        const { unpackProject } = await import('./archive')
        const file = await unpackProject(String(args.file), String(args.directory))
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
    if (op === 'open') return present(await projects.open(id, !actor))
    if (op === 'grants.set') {
      const updated = { ...grants, [id]: args.grants as CreationActor[] }
      await writeAtomicJson(this.grantsFile, updated, guard)
      return { grants: updated[id] }
    }
    const revision = args.revision as number
    if (op === 'undo' || op === 'redo') return present(await projects[op](id, revision, guard))
    const merge = localEdits.includes(op) || op === 'batch'
    if (merge || op === 'rename' || op === 'assets.import' || op === 'assets.relink') {
      const open = await projects.edit(id, revision, origin, project => edit({ entry, project }, command), guard, merge)
      return present(open)
    }
    const open = await projects.open(id)
    if (open.project.revision !== revision) throw new Error('工程版本已更新，请刷新后再操作')
    guard()
    switch (op) {
      case 'save':
        await writeAtomicJson(entry.file, open.project, guard)
        return present(open, `已保存「${open.project.name}」· 修订 ${revision}`)
      case 'copy': return present(await projects.copy(id, String(args.directory ?? ''), String(args.name ?? '')))
      case 'pack': {
        const { packProject } = await import('./archive')
        await packProject(open, String(args.file))
        return present(open, `已打包到 ${args.file}`)
      }
      case 'transfer': {
        const target = resolveEntry(entries, args.targetId)
        if (id === target.id) throw new Error('请选择其他工程')
        const dest = await projects.open(target.id)
        const source = args.trackId === undefined ? open : trackSelection(open, args)
        const selection = args.trackId === undefined ? args : { sequenceIds: [source.project.sequences[0].id] }
        const transferred = await projects.edit(target.id, dest.project.revision, origin,
          project => transferAssets(source, { entry: target, project }, selection), guard)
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
        if (op !== 'proxies.relink') return { proxies: await proxyAction(open, op, args) }
        const updated = await projects.edit(id, revision, origin, async project => {
          await proxyAction({ entry, project }, op, args)
        }, guard)
        return { ...await present(updated, '已重连素材'), proxies: await proxyAction(updated, 'proxies.list', {}) }
      }
      case 'captions.import': case 'captions.export': {
        const { captionFile } = await import('./captions')
        const sequence = open.project.sequences.find(item => item.id === args.sequenceId)
        if (!sequence) throw new Error('请选择短片')
        await captionFile(sequence, op, String(args.file))
        if (op === 'captions.export') return present(open, `已导出字幕到 ${args.file}`)
        return present(await projects.edit(id, revision, origin, project => {
          applyTimelineEdit(project, 'sequences.save', { sequence })
        }, guard))
      }
      case 'generate.prepare': case 'generate.confirm': case 'generate.cancel': case 'generate.status': case 'generate.attach': {
        const { runGeneration } = await import('./generation')
        return present(await runGeneration(projects, open, op, args, origin, this.agentDir, guard))
      }
      case 'previews.rebuild': {
        const { rebuildPreviews } = await import('./media')
        await rebuildPreviews(open, args.ids as string[] | undefined)
        return present(open, '已补齐可用素材的预览')
      }
      case 'recording.take': {
        const { recordTake } = await import('./recording')
        return present(await projects.edit(id, revision, origin,
          project => recordTake({ entry, project }, args, guard), guard), '录音已保存到新音轨')
      }
      case 'providers.models': {
        const { dreaminaModels } = await import('./dreamina')
        return { modelCatalog: await dreaminaModels(args.kind as 'image' | 'video' | 'audio', undefined, guard) }
      }
      case 'compare': {
        const { compareFrames } = await import('./compare')
        return { comparison: await compareFrames(open, args) }
      }
      case 'frames.analyze': {
        const { analyzeFrames } = await import('./analysis')
        return { analysisFrames: await analyzeFrames(open, args) }
      }
      case 'frames.capture': {
        const { renderPreview } = await import('./render')
        const sequenceId = String(args.sequenceId)
        const frame = Number(args.frame)
        const sequence = open.project.sequences.find(s => s.id === sequenceId)
        if (!sequence) throw new Error('请选择短片')
        const track = sequence.tracks.find(t => t.id === args.trackId)
        if (args.trackId && (!track || track.kind !== 'aiVideo' || frame < track.start || frame >= track.start + track.duration)) {
          throw new Error('请选择播放头所在的 AI 视频轨道')
        }
        if (track) editable(track)
        const file = await renderPreview(open, sequenceId, frame)
        guard()
        const next = await projects.edit(id, revision, origin, async project => {
          const [still] = await importAssets({ entry, project }, [file])
          still.name = `${sequence.name} · 第 ${frame} 帧.png`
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
        if (!hasAudio) throw new Error('当前短片没有可分析的音轨')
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
            const live = livePlan(source, sequenceId, compositionId)
            return { playback: { ...owner, compositionId, live, hasAudio: !!live.audio } }
          }
          return { playback: { ...owner, ...await renderPlayback(source, sequenceId) } }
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
