import { resolve } from 'node:path'
import { expect, it, vi } from 'vitest'
import { jimengArgs } from '../../../../src/main/creation/providers/jimeng'
import { previewGeneration, runGeneration } from '../../../../src/main/creation/generation'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { storyboardFrames } from '../../../../src/main/creation/storyboard'
import { applyTimelineEdit, previewFrame } from '../../../../src/main/creation/timeline'
import type { CreationProject, OpenProject, Track } from '../../../../src/shared/creation'

vi.mock('../../../../src/main/creation/render', () => ({ renderAnimatic: async () => '/fixture/animatic.mp4' }))
vi.mock('../../../../src/main/creation/assets', async original => ({
  ...await original<typeof import('../../../../src/main/creation/assets')>(),
  importAssets: async (open: OpenProject, [file]: string[]) => {
    const video = { id: 'cut', kind: 'video' as const, path: file, name: '预演', folder: '', tags: [], updatedAt: 1 }
    open.project.assets.push(video)
    return [video]
  }
}))

const picture = (id: string) => resolve('/fixture/assets', `${id}.png`)
const rain = { entityId: 'actor', variantId: 'rain' }
const sun = { entityId: 'actor', variantId: 'sun' }

// Same saved-track payload as the inspector; the only checkpoint stays in memory.
function scene(props: Partial<Track>): CreationProject {
  return {
    version: 1, id: 'p', name: '片场', revision: 1, updatedAt: 0, jobs: [],
    assets: ['base', 'rain', 'sun'].map(id => ({ id, name: id, path: `assets/${id}.png`, kind: 'image',
      tags: [], folder: '', updatedAt: 1 })),
    types: [{ id: 'role', name: '角色', fields: [] }],
    entities: [{ id: 'actor', name: '小满', typeId: 'role', updatedAt: 0, values: {}, description: '常服', assetIds: ['base'],
      variants: [{ id: 'rain', name: '雨衣', assetIds: ['rain'], voice: '低语' },
        { id: 'sun', name: '夏装', assetIds: ['sun'], voice: '明亮' }] }],
    sequences: [{ id: 's', name: '雨后', updatedAt: 0, width: 1920, height: 1080, fps: 30000, fpsDen: 1001, sampleRate: 48000,
      tracks: [{ id: 't', kind: 'aiVideo', model: 'fixture', name: '镜头', start: 600, duration: 450, clips: [], ...props }] }]
  }
}

async function prepare(project: CreationProject) {
  const projects = new CreationProjects('/fixture')
  projects.checkpoint = async open => open
  const entry = { id: project.id, name: project.name, file: '/fixture/test.oneironproj', openedAt: 0 }
  const kind = project.sequences[0].tracks[0].kind === 'aiVideo' ? 'video' : 'audio'
  const input = { kind, provider: kind === 'video' ? 'jimeng-novel' : 'local', sequenceId: 's', trackId: 't', prompt: '', assetIds: [] }
  const result = await runGeneration(projects, { entry, project }, 'generate.prepare', { inputs: [input] }, 'window', '/fixture', () => {})
  return result.project.jobs[0]
}

async function submit(project: CreationProject) {
  const job = await prepare(project)
  const args = jimengArgs({ project: { ...project, assets: job.references ?? [] },
    entry: { id: project.id, name: project.name, file: '/fixture/test.oneironproj', openedAt: 0 } }, job)
  expect(args[args.indexOf('--prompt') + 1]).toBe(job.input.prompt)
  const files = args.flatMap((arg, i) => ['--image', '--video', '--audio'].includes(arg) ? [args[i + 1]] : [])
  return { job, files }
}

it('即梦的 --prompt 将角色设定与分镜分开，年龄和原图按角色归组', async () => {
  const project = scene({ director: { prompt: '@〔千早爱音#actor〕 在赛博朋克城市里走路。' } })
  project.types[0].fields.push({ name: '年龄', kind: 'number' })
  Object.assign(project.entities[0], { name: '千早爱音', description: '', values: { 年龄: 16 }, coverId: 'base' })
  const { job, files } = await submit(project)
  expect(files).toEqual([picture('base')])
  expect(job.input.prompt.split('\n\n')).toEqual([
    '【角色】千早爱音\n年龄：16\n主图：参考图 1',
    expect.stringContaining('千早爱音 在赛博朋克城市里走路。')
  ])
})

it('角色的普通音频参考在实际提交时标明音色用途', async () => {
  const project = scene({ director: { prompt: '@小满说话' } })
  project.assets.push({ ...project.assets[0], id: 'voice', kind: 'audio', path: 'assets/sample.wav' })
  project.entities[0].assetIds.push('voice')
  const { job, files } = await submit(project)
  expect(files).toEqual([picture('base'), resolve('/fixture/assets/sample.wav')])
  expect(job.input.prompt).toContain('【角色】小满\n描述：常服\n外观参考：参考图 1；音色参考：参考音频 1')
})

it('实体的声音和形象沿同一角色绑定到实际上传文件，预演视频占第一个视频编号', async () => {
  const project = scene({ mode: 'animatic', director: { prompt: '@〔旧名#actor/rain〕回头', animaticAssetIds: ['sun'] } })
  const [original] = project.assets
  project.assets.push({ ...original, id: 'voice', kind: 'audio', path: 'assets/speech.wav' },
    { ...original, id: 'motion', kind: 'video', path: 'assets/motion.mp4' })
  project.types[0].fields.push({ name: '声音样本', kind: 'audio' })
  project.entities[0].values = { 声音样本: 'voice' }
  project.entities[0].variants[0].assetIds = ['rain', 'motion', 'voice']
  const { job, files } = await submit(project)
  expect(files).toEqual([resolve('/fixture/animatic.mp4'), picture('sun'), picture('rain'),
    resolve('/fixture/assets/motion.mp4'), resolve('/fixture/assets/speech.wav')])
  expect(job.input.prompt).toContain('小满·雨衣回头')
  expect(job.input.prompt).toContain('音色：低语\n外观参考：参考图 2；动态参考：参考视频 2；声音样本：参考音频 1')
})

it('视频预览按实际服务改写参考标记，保留选角与原件顺序，锁轨后停止提交', async () => {
  const project = scene({ provider: 'evolink', model: 'wan2.7-reference-video',
    director: { prompt: '@小满站在桥头', entities: [rain], assetIds: ['rain', 'base'] } })
  const open = { project, entry: { id: project.id, name: project.name, file: '/fixture/test.oneironproj', openedAt: 0 } }
  const args = { provider: 'evolink', sequenceId: 's', trackId: 't' }
  const plan = await previewGeneration(open, args)
  expect(plan.issue).toBeUndefined()
  expect(plan.references?.map(a => a.id)).toEqual(['rain', 'base'])
  expect(plan.input.prompt).toContain('@image1')
  expect(plan.submissionPrompt).toContain('Image 1；Image 2')
  expect(plan.submissionPrompt).toContain('小满·雨衣')
  project.sequences[0].tracks[0].locked = true
  await expect(runGeneration(new CreationProjects('/fixture'), open, 'generate.confirm', args, 'window', '/fixture', () => {}))
    .rejects.toThrow('解锁')
  expect(project.jobs).toEqual([])
})

it('三镜各自选定变体后，镜内裸名沿用本镜变体，自动参考原件仅含这两套造型', async () => {
  const job = await prepare(scene({ shots: [
    { id: 'a', start: 0, prompt: '@小满出门', entities: [rain] },
    { id: 'b', start: 150, prompt: '天晴' },
    { id: 'c', start: 300, prompt: '@小满回家', entities: [sun] }
  ] }))
  expect(job.references?.map(a => a.id)).toEqual(['rain', 'sun'])
  expect(job.input.entities).toEqual([rain, sun])
})

it('不同镜头用 ID 指定同名角色的同名变体，提交保留两套造型和首次出现顺序', async () => {
  const other = { entityId: 'double', variantId: 'rain' }
  const project = scene({ shots: [
    { id: 'b', start: 150, prompt: '@小满·雨衣回头', entities: [rain] },
    { id: 'a', start: 0, prompt: '出门', entities: [other], fields: { 站位: '@小满靠右' } }
  ] })
  project.entities.push({ ...project.entities[0], id: 'double', variants: [{ id: 'rain', name: '雨衣', description: '绿衣', assetIds: ['sun'] }] })
  project.entities[0].variants[0].description = '红衣'
  const { job, files } = await submit(project)
  expect(job.input.entities).toEqual([other, rain])
  expect(job.input.prompt).toMatch(/^【角色】小满·雨衣\n描述：绿衣\n外观参考：参考图 1\n\n【角色】小满·雨衣\n描述：红衣\n外观参考：参考图 2\n\n[\s\S]*站位：小满·雨衣靠右\n镜头 2 .*小满·雨衣回头/)
  expect(files).toEqual([picture('sun'), picture('rain')])
  delete project.sequences[0].tracks[0].shots![0].entities
  await expect(prepare(project)).rejects.toThrow('重名')
})

it('关键帧按本镜选角解释裸名，显式变体优先；镜内引用沿切点切换', async () => {
  const project = scene({ director: { prompt: '', entities: [rain] }, shots: [
    { id: 'a', start: 0, prompt: '开场' }, { id: 'b', start: 150, prompt: '放晴', entities: [sun] }
  ], frames: [
    { id: 'a', at: 149, assetId: 'base', submit: false, prompt: '@小满出门' },
    { id: 'b', at: 150, assetId: 'base', submit: false, prompt: '@小满回头', fields: { 回忆: '@小满·雨衣' } }
  ] })
  const { job, files } = await submit(project)
  expect(job.input.prompt).toContain('小满·雨衣出门')
  expect(job.input.prompt).toContain('小满·夏装回头；回忆：小满·雨衣')
  expect(files).toEqual([picture('rain'), picture('sun')])
})

it('切点处换主图后取消勾选，同一帧原有的辅助引用只保留其他素材', async () => {
  const project = scene({ shots: [{ id: 'b', start: 150, prompt: '雨停' }],
    frames: [{ id: 'f', at: 150, prompt: '回头', assetId: 'base', submit: true, assetIds: ['rain', 'sun'] }] })
  applyTimelineEdit(project, 'timeline.edit', { sequenceId: 's', edits: [
    { op: 'frame.set', args: { trackId: 't', id: 'f', assetId: 'rain' } },
    { op: 'frame.set', args: { trackId: 't', id: 'f', submit: false } }
  ] })
  const { job, files } = await submit(project)
  expect(job.input.prompt).toMatch(/镜头 2 .*雨停\n  关键帧 .*回头/)
  expect(job.input.assetIds).toEqual(['sun'])
  expect(files).toEqual([picture('sun')])
  const track = project.sequences[0].tracks[0]
  expect(previewFrame(track, 150)?.assetId).toBe('rain')
  track.director = { prompt: '', assetIds: ['rain'], entities: [{ entityId: 'actor' }] }
  expect((await submit(project)).files).toEqual([picture('rain'), picture('sun'), picture('base')])
  track.mode = 'animatic'
  track.frames!.push({ id: 'b', at: 300, assetId: 'base', submit: true, prompt: '' })
  expect(storyboardFrames(track).filter(frame => frame.assetId)).toEqual([{ start: 300, duration: 150, assetId: 'base' }])
  expect((await submit(project)).files).toEqual([resolve('/fixture/animatic.mp4'), picture('base')])
})

it('仅预演的主图与同帧辅助图、实体封面重合时，自动补图保留其他原件，手选仍优先', async () => {
  const project = scene({ frames: [
    { id: 'a', at: 0, assetId: 'base', submit: false, prompt: '@小满出门', assetIds: ['base'] },
    { id: 'b', at: 450, assetId: 'sun', submit: false, prompt: '' }
  ] })
  project.entities[0].coverId = 'base'
  project.entities[0].assetIds.push('sun')
  const { job, files } = await submit(project)
  expect(job.input.prompt).toContain('【角色】小满\n描述：常服')
  expect(files).toEqual([picture('sun')])
  project.sequences[0].tracks[0].director = { prompt: '', assetIds: ['base'] }
  expect((await submit(project)).files).toEqual([picture('base'), picture('sun')])
})

it('配音逐条优先指定音色，空音色回退到整轨角色，本地草案保留按序台词和有效音色', async () => {
  const project = scene({ kind: 'aiAudio', mode: 'tts', director: { prompt: '场记', entities: [rain] }, cues: [
    { id: 'c', at: 200, text: '下雨了。', entity: { entityId: 'actor' }, voice: '  ' },
    { id: 'b', at: 100, text: '@小满 走吧。' },
    { id: 'a', at: 0, text: '@小满·夏装 快！', entity: sun, voice: ' 低语 ', fields: { 配音者: '@小满·夏装', 情绪: '急促' } },
    { id: 'pause', at: 50, text: '', voice: '明亮', fields: { 停顿: '一拍' } }
  ] })
  project.entities[0].voice = ''
  const job = await prepare(project)
  expect(job.input.cueSheet?.match(/音色：低语/g)).toHaveLength(3)
  expect(job.input.cueSheet).toContain('停顿：一拍')
  expect(job.input).toMatchObject({ provider: 'local', voice: '低语', prompt: '快！\n走吧。\n下雨了。', assetIds: [] })
})

it('配音条显式提到两种音色时，整轨默认角色也参与多音色判定', async () => {
  const project = scene({ kind: 'aiAudio', mode: 'tts', director: { prompt: '', entities: [rain] },
    cues: [{ id: 'a', at: 0, text: '@小满·雨衣 下雨了。\n@小满·夏装 放晴了。' }] })
  await expect(prepare(project)).rejects.toThrow('一种音色')
})

it('配乐切回配音后，本地时间表和确认卡均采用实际帧长，停用配乐档位', async () => {
  const project = scene({ kind: 'aiAudio', mode: 'music', model: 'm', modelSpec: { model: 'm', mode: 'music', durations: [15] },
    cues: [{ id: 'a', at: 0, text: '出发。', voice: '低语' }] })
  expect((await prepare(project)).input.duration).toBe(15)
  applyTimelineEdit(project, 'timeline.edit', { sequenceId: 's', edits: [{ op: 'track.set', args: { trackId: 't', mode: 'tts' } }] })
  const { input } = await prepare(project)
  expect(input.cueSheet).toContain('15.015s')
  expect(input.duration).toBeCloseTo(15.015, 6)
})
