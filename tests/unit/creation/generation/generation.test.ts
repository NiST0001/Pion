import { mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { beforeEach, expect, it, onTestFinished, vi } from 'vitest'
import { importAssets } from '../../../../src/main/creation/assets'
import { runCodex } from '../../../../src/main/creation/codex'
import { runDreamina } from '../../../../src/main/creation/dreamina'
import { runGeneration } from '../../../../src/main/creation/generation'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { renderAnimatic } from '../../../../src/main/creation/render'
import { selectVersion } from '../../../../src/main/creation/timeline'
import type { OpenProject } from '../../../../src/shared/creation'

vi.mock('../../../../src/main/creation/codex', () => ({ runCodex: vi.fn() }))
vi.mock('../../../../src/main/creation/dreamina', async original => ({
  ...await original<typeof import('../../../../src/main/creation/dreamina')>(), runDreamina: vi.fn()
}))
vi.mock('../../../../src/main/creation/render', () => ({ renderAnimatic: vi.fn() }))
vi.mock('../../../../src/main/creation/media', () => ({
  async describeMedia(root: string, path: string) {
    await stat(join(root, path))
    if (path.endsWith('.wav')) return { kind: 'audio', duration: 9, audioStreams: 1 }
    return path.endsWith('.mp4') ? { kind: 'video', duration: 15, audioStreams: 1 } : { kind: 'image', width: 120, height: 80 }
  }
}))

const codex = vi.mocked(runCodex), dreamina = vi.mocked(runDreamina)
const image = { provider: 'codex', kind: 'image', prompt: '白鹤', assetIds: [] }
const dream = { ...image, provider: 'dreamina' }
let root: string, profile: string, work: string, open: OpenProject, projects: CreationProjects
const call = async (op: string, args: Record<string, unknown>, origin = 'window') => {
  open = await runGeneration(projects, open, `generate.${op}`, args, origin, join(root, 'sdk'), () => {})
  return open.project
}
const persisted = () => new CreationProjects(profile).open(open.project.id)
const saveImage = async (_view: OpenProject, job: { id: string }) => {
  const path = join(work, 'assets', `${job.id}.png`)
  await writeFile(path, 'fixture')
  return path
}

beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'creation-generation-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  profile = join(root, 'profile')
  projects = new CreationProjects(profile)
  open = await projects.create(root, '短片')
  work = dirname(open.entry.file)
  await mkdir(join(work, 'assets'))
  codex.mockReset().mockImplementation(saveImage)
  dreamina.mockReset().mockImplementation(async (_view, job) => ({ status: 'quoted', quote: '10 积分',
    remote: { ...job.remote, ceiling: '10', draftVersion: '1' } }))
})

it('本地固定实体、请求参数和原件；批量确认逐项收口，重开、撤销及重复 ID 均保留结果', async () => {
  const source = { id: 'cover', kind: 'image' as const, path: 'assets/old.png', name: '原图', updatedAt: 1, tags: [], folder: '' }
  await writeFile(join(work, source.path), 'first')
  open = await projects.edit(open.entry.id, 1, 'window', project => {
    project.assets.push(source)
    project.entities.push({ id: 'actor', typeId: 'character', name: '鹤', values: {}, description: '白色', updatedAt: 1,
      assetIds: [], variants: [{ id: 'night', name: '夜', description: '银色', assetIds: ['cover'] }] })
  })
  const { jobs } = await call('prepare', { inputs: [{ ...image, prompt: '@鹤·夜飞起' }, image, image] }, 'session:one')
  const [first, second, third] = jobs.map(job => job.id)
  const args = { ids: [first, first, second] }
  expect(jobs[0]).toMatchObject({ origin: 'session:one', status: 'draft', input: { assetIds: ['cover'], model: 'gpt-image-2',
    size: 'auto', quality: 'auto', entities: [{ entityId: 'actor', variantId: 'night' }] } })
  expect(jobs[0].input.prompt).toContain('银色')
  await call('status', args, 'bot:two')
  await expect(call('confirm', args, 'session:one')).rejects.toThrow('窗口')
  await expect(call('cancel', args, 'bot:two')).rejects.toThrow('窗口')
  expect(codex).not.toHaveBeenCalled()
  expect(dreamina).not.toHaveBeenCalled()
  open = await projects.edit(open.entry.id, open.project.revision, 'window', project => {
    project.assets[0].path = 'assets/relinked.png'
    project.entities[0].variants[0].description = '红色'
  })
  codex.mockRejectedValueOnce(new Error('额度不足'))
  const result = await call('confirm', args)
  expect(codex).toHaveBeenCalledTimes(2)
  expect(codex.mock.calls[0][0].project.assets[0].path).toBe(source.path)
  expect(codex.mock.calls[0][1].input.prompt).toContain('银色')
  expect(result.jobs[0]).toMatchObject({ status: 'failed', error: '额度不足' })
  expect(result.jobs[1]).toMatchObject({ status: 'done', outputId: result.assets[1].id })
  expect(result.assets[1]).toMatchObject({ path: `assets/${second}.png`, jobId: second, width: 120, height: 80 })
  const cancelled = await call('cancel', { ids: [first, second, third] })
  expect(cancelled.jobs.map(job => job.id)).toEqual([first, second])
  open = await projects.undo(open.entry.id, cancelled.revision)
  open = await persisted()
  expect(open.project.jobs).toEqual(cancelled.jobs)
  await call('confirm', args)
  expect(codex).toHaveBeenCalledTimes(2)
})

it('报价和支付分步，丢失提交回执后只查已落盘的原提交；确认取回一次', async () => {
  const { jobs: [draft] } = await call('prepare', { inputs: [dream] })
  const args = { ids: [draft.id] }
  const submitId = draft.remote?.submitId
  expect(submitId).toBeTruthy()
  expect(dreamina).not.toHaveBeenCalled()
  const { jobs: [priced] } = await call('confirm', args)
  expect(priced.status).toBe('quoted')
  expect(dreamina).toHaveBeenCalledOnce()
  await call('status', args, 'session:a')
  expect(dreamina).toHaveBeenCalledOnce()
  const checkpoint = projects.checkpoint.bind(projects)
  vi.spyOn(projects, 'checkpoint').mockImplementationOnce(checkpoint).mockRejectedValueOnce(new Error('终态写入中断'))
  let atPayment: OpenProject | undefined
  dreamina.mockImplementationOnce(async (_view, job) => {
    atPayment = await persisted()
    return { status: 'submitted', remote: job.remote }
  })
  await expect(call('confirm', args)).rejects.toThrow('终态写入中断')
  expect(atPayment?.project.jobs[0]).toMatchObject({ status: 'unknown', quote: '10 积分', remote: { submitId } })
  open = await persisted()
  await call('confirm', args)
  await call('cancel', args)
  expect(dreamina).toHaveBeenCalledTimes(2)
  dreamina.mockImplementationOnce(async (_view, job) => ({ status: 'submitted', remote: { ...job.remote, resourceId: 'original' } }))
  await call('status', args, 'bot:one')
  expect(dreamina.mock.calls[2][1].remote?.submitId).toBe(submitId)
  expect(dreamina.mock.calls[2][2]).toBe('status')
  expect(open.project.assets).toEqual([])
  const file = join(work, 'result.png')
  await writeFile(file, 'original')
  dreamina.mockImplementationOnce(async (_view, job) => ({ status: 'done', remote: job.remote, file }))
  const { jobs: [done], assets } = await call('confirm', args)
  expect(done).toMatchObject({ status: 'done', outputId: assets[0].id, remote: { submitId, resourceId: 'original' } })
  expect(await readFile(join(work, assets[0].path), 'utf8')).toBe('original')
  await call('confirm', args)
  expect(dreamina).toHaveBeenCalledTimes(4)
})

it('提交前写入失败时保留草案，Codex 已保存原图可按原路径恢复入库', async () => {
  const { jobs: [draft] } = await call('prepare', { inputs: [image] })
  const args = { ids: [draft.id] }
  const checkpoint = projects.checkpoint.bind(projects)
  const save = vi.spyOn(projects, 'checkpoint').mockRejectedValueOnce(new Error('未写入'))
  await expect(call('confirm', args)).rejects.toThrow('未写入')
  expect(codex).not.toHaveBeenCalled()
  open = await persisted()
  expect(open.project.jobs[0].status).toBe('draft')
  save.mockImplementationOnce(checkpoint).mockRejectedValueOnce(new Error('中断'))
  await expect(call('confirm', args)).rejects.toThrow('中断')
  open = await persisted()
  const { jobs, assets } = await call('status', args)
  expect(jobs[0]).toMatchObject({ status: 'done', outputId: assets[0].id })
  expect(codex).toHaveBeenCalledOnce()
})

it('批量提交在第二项派发前取消，保留首项结果和未发草案，副本只带已完成配方', async () => {
  const { jobs } = await call('prepare', { inputs: [image, image, image] })
  const ids = jobs.map(job => job.id)
  const checkpoint = projects.checkpoint.bind(projects)
  let active = true
  vi.spyOn(projects, 'checkpoint').mockImplementation(async next => {
    const saved = await checkpoint(next)
    if (saved.project.jobs[1].status === 'unknown') active = false
    return saved
  })
  await expect(runGeneration(projects, open, 'generate.confirm', { ids }, 'window', join(root, 'sdk'), () => {
    if (!active) throw new Error('已取消')
  })).rejects.toThrow('已取消')
  projects = new CreationProjects(profile)
  open = await projects.open(open.entry.id)
  expect(open.project.jobs.map(job => job.status)).toEqual(['done', 'draft', 'draft'])
  expect(codex).toHaveBeenCalledOnce()
  const { project: copy } = await projects.copy(open.entry.id, root, '副本')
  expect(copy.jobs).toHaveLength(1)
  expect(copy.jobs[0].id).not.toBe(ids[0])
  expect(copy.assets[0]).toMatchObject({ jobId: copy.jobs[0].id, id: copy.jobs[0].outputId })
  await call('cancel', { ids })
  expect((await persisted()).project.jobs.map(j => j.id)).toEqual([ids[0]])
})

it('迟到的同轨结果只追加版本，保留人工选片、原声和分镜预览；选择未变时采用新版', async () => {
  const paths = ['旧版.mp4', '选片.mp4', '新片.mp4'].map(name => join(root, name))
  for (const path of paths) await writeFile(path, path)
  const [old, chosen] = await importAssets(open, paths.slice(0, 2))
  for (const id of ['other', 's']) open.project.sequences.push({ id, name: id, fps: 24, fpsDen: 1, width: 1920, height: 1080,
    sampleRate: 48000, updatedAt: 1, tracks: [{ id: 't', name: '镜头', kind: 'aiVideo', clips: [], start: 0, duration: 360 }] })
  selectVersion(open.project, 's', 't', old.id)
  const input = { ...dream, kind: 'video', sequenceId: 's', trackId: 't' }
  await call('prepare', { inputs: [input] })
  open = await projects.edit(open.entry.id, open.project.revision, 'window', project => {
    selectVersion(project, 's', 't', chosen.id)
    project.sequences[1].tracks[1].clips[0].volume = 0.3
  })
  const { jobs } = await call('prepare', { inputs: [input, input] })
  const args = { ids: jobs.map(job => job.id) }
  await call('confirm', args)
  dreamina.mockImplementation(async (_view, job, action) => ({ status: 'submitted',
    remote: { ...job.remote, ...(action === 'status' && { resourceId: `film-${job.id}` }) } }))
  await call('confirm', args)
  await call('status', args)
  open = await persisted()
  const [other, { tracks: [before, soundtrack] }] = open.project.sequences
  const attach = (i: number) => call('attach', { id: jobs[i].id, path: paths[2] })
  const late = await attach(0)
  const result = late.jobs[0].outputId
  expect(late.sequences[0]).toEqual(other)
  expect(late.sequences[1].tracks).toEqual([{ ...before, versions: [old.id, chosen.id, result] }, soundtrack])
  expect(late.assets[2]).toMatchObject({ id: result, jobId: jobs[0].id })
  const next = await attach(1)
  const current = next.jobs[1].outputId
  expect(next.sequences[1].tracks[0].selectedId).toBe(current)
  expect(next.sequences[1].tracks[1].clips[0].assetId).toBe(current)
  open = await projects.edit(open.entry.id, next.revision, 'window', project => {
    selectVersion(project, 's', 't', chosen.id)
    project.sequences[1].tracks[0].preview = true
  })
  await attach(2)
  const { project } = await persisted()
  expect(project.sequences[1].tracks[0]).toMatchObject({ selectedId: chosen.id, preview: true,
    versions: [old.id, chosen.id, result, current, project.jobs[2].outputId] })
  expect(project.sequences[1].tracks[1].clips[0].assetId).toBe(chosen.id)
})

it('本地预演只做一次，一条多镜轨使用一个请求；原任务查询后由本人关联视频、选版并保留分镜和原声', async () => {
  const file = join(work, 'animatic.mp4')
  await writeFile(file, 'first cut')
  vi.mocked(renderAnimatic).mockResolvedValueOnce(file)
  open.project.sequences.push({ id: 's', name: '雨', fps: 24, fpsDen: 1, width: 1920, height: 1080, sampleRate: 48000,
    updatedAt: 1, tracks: [{ id: 't', name: '第一轨', kind: 'aiVideo', mode: 'animatic', clips: [], start: 120,
      duration: 360, shots: [{ id: 'a', start: 0, prompt: '日出' }, { id: 'b', start: 120, prompt: '日落' }] }] })
  const { jobs: [draft], assets } = await call('prepare', { inputs: [{ ...dream, kind: 'video', sequenceId: 's', trackId: 't' }] })
  expect(draft.input).toMatchObject({ duration: 15, ratio: '16:9', mode: 'animatic', assetIds: [assets[0].id] })
  expect(draft.input.prompt).toContain('日落')
  expect(dreamina).not.toHaveBeenCalled()
  await writeFile(file, 'new cut')
  open.project.sequences[0].tracks[0].shots![1].prompt = '月升'
  const args = { ids: [draft.id] }
  await call('confirm', args)
  const [view, job] = dreamina.mock.calls[0]
  expect(job.input.prompt).toContain('日落')
  expect(await readFile(join(work, view.project.assets[0].path), 'utf8')).toBe('first cut')
  expect(renderAnimatic).toHaveBeenCalledOnce()
  const path = join(root, '从画布导出.mp4')
  await writeFile(path, 'manual export')
  const attach = { id: draft.id, path }
  dreamina.mockResolvedValueOnce({ status: 'submitted', remote: draft.remote })
  await call('confirm', args)
  await expect(call('attach', attach)).rejects.toThrow('先查询')
  dreamina.mockResolvedValueOnce({ status: 'submitted', remote: { ...draft.remote, resourceId: 'film' } })
  await call('status', args, 'session:one')
  open = await persisted()
  await expect(call('attach', attach, 'bot:one')).rejects.toThrow('窗口')
  await call('confirm', args)
  const wrong = join(root, 'wrong.wav')
  await writeFile(wrong, 'other task')
  await expect(call('attach', { ...attach, path: wrong })).rejects.toThrow('类型')
  expect((await persisted()).project.assets).toHaveLength(1)
  const result = await call('attach', attach)
  const [track, audio] = result.sequences[0].tracks
  expect(result.jobs).toHaveLength(1)
  expect(result.jobs[0]).toMatchObject({ status: 'done', outputId: result.assets[1].id,
    remote: { delivery: 'manual', resourceId: 'film', submitId: draft.remote?.submitId } })
  expect(result.assets[1]).toMatchObject({ kind: 'video', jobId: draft.id })
  expect(await readFile(join(work, result.assets[1].path), 'utf8')).toBe('manual export')
  await expect(call('attach', attach)).rejects.toThrow()
  expect(dreamina).toHaveBeenCalledTimes(3)
  expect(track).toMatchObject({ selectedId: result.jobs[0].outputId, versions: [result.jobs[0].outputId] })
  expect(track.shots?.[1].prompt).toBe('月升')
  expect(audio).toMatchObject({ kind: 'audio', linkedTrackId: 't' })
  expect(audio.clips[0].assetId).toBe(track.selectedId)
})

it('配音只关联对应的已确认音频，原件上轨后保留本地编排及人工来源', async () => {
  open.project.sequences.push({ id: 'movie', name: '诗', fps: 24, fpsDen: 1, width: 1920, height: 1080, sampleRate: 48000,
    updatedAt: 1, tracks: [{ id: 'voice', name: '独白', kind: 'aiAudio', mode: 'tts', clips: [], start: 24, duration: 240,
      cues: [{ id: 'line', at: 0, text: '远山', voice: '音色甲' }] }] })
  const { jobs: [speech, picture] } = await call('prepare', { inputs: [
    { ...dream, kind: 'audio', sequenceId: 'movie', trackId: 'voice' }, dream
  ] }, 'session:one')
  expect(speech.input).toMatchObject({ prompt: '远山', voice: '音色甲', cueSheet: expect.stringContaining('台词') })
  const path = join(root, 'voice.wav')
  await writeFile(path, 'audio')
  const args = { ids: [speech.id] }
  const attach = { id: speech.id, path }
  await expect(call('attach', { ...attach, id: picture.id })).rejects.toThrow('视频或音频')
  await call('confirm', args)
  const remote = { ...speech.remote, resourceId: 'recording' }
  dreamina.mockResolvedValueOnce({ status: 'unknown', remote })
  await call('confirm', args)
  await expect(call('attach', attach)).rejects.toThrow('先查询')
  dreamina.mockResolvedValueOnce({ status: 'done', remote })
  const ready = await call('status', args)
  expect(ready.jobs[0].status).toBe('submitted')
  expect(ready.jobs[0].outputId).toBeUndefined()
  await expect(call('attach', attach, 'session:one')).rejects.toThrow('窗口')
  await call('attach', attach)
  const { project } = await persisted()
  expect(project.jobs[0]).toMatchObject({ origin: 'session:one', status: 'done', outputId: project.assets[0].id,
    remote: { mode: 'tts', resourceId: 'recording', delivery: 'manual' } })
  expect(project.sequences[0].tracks[0]).toMatchObject({ selectedId: project.assets[0].id, duration: 240,
    versions: [project.assets[0].id], cues: [{ text: '远山' }] })
  expect(project.assets[0]).toMatchObject({ kind: 'audio', jobId: speech.id, duration: 9 })
  expect(dreamina).toHaveBeenCalledTimes(3)
})
