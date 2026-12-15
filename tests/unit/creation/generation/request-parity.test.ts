import { expect, it, vi } from 'vitest'
import * as dreamina from '../../../../src/main/creation/dreamina'
import { runGeneration } from '../../../../src/main/creation/generation'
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
      tracks: [{ id: 't', kind: 'aiVideo', name: '镜头', start: 600, duration: 450, clips: [], ...props }] }]
  }
}

async function prepare(project: CreationProject, confirm = false) {
  const projects = new CreationProjects('/fixture')
  projects.checkpoint = async open => open
  const entry = { id: project.id, name: project.name, file: '/fixture/test.oneironproj', openedAt: 0 }
  const kind = project.sequences[0].tracks[0].kind === 'aiVideo' ? 'video' : 'audio'
  const input = { kind, provider: 'dreamina', sequenceId: 's', trackId: 't', prompt: '', assetIds: [] }
  const call = (open: OpenProject, op: string, args: Record<string, unknown>) =>
    runGeneration(projects, open, op, args, 'window', '/fixture', () => {})
  let result = await call({ entry, project }, 'generate.prepare', { inputs: [input] })
  if (confirm) for (const status of ['quoted', 'submitted']) {
    result = await call(result, 'generate.confirm', { ids: [result.project.jobs[0].id] })
    expect(result.project.jobs[0].status, result.project.jobs[0].error).toBe(status)
  }
  return result.project.jobs[0]
}

// Capture the real adapter's CLI arguments; only its process boundary returns synthetic receipts.
async function submit(project: CreationProject) {
  const cmd = (name: string, flags: string, modes?: string) => ({ name, flags: flags.split(' ').map(name => ({
    name, constraints: name === 'mode' ? modes : undefined
  })) })
  const node = 'project-id node-id', base = `${node} update-id title mode prompt`
  const schema = { command: 'dreamina-canvas', subcommands: [
    { name: 'auth', subcommands: [{ name: 'status' }] }, { name: 'canvas', subcommands: [cmd('create', 'project-id')] },
    { name: 'model', subcommands: [cmd('list', 'type')] }, { name: 'voice', subcommands: [cmd('list', 'offset count model')] },
    { name: 'node', subcommands: [
      { name: 'create', subcommands: [cmd('video', `${base} model ratio duration ref`, 'm2v'), cmd('audio', `${base} voice-name`, 'tts')] },
      cmd('quote', node), cmd('confirm', `${node} credit-ceiling`), cmd('run', `${node} submit-id credit-token`)
    ] },
    { name: 'operation', subcommands: [cmd('status', 'project-id')] },
    { name: 'resource', subcommands: [cmd('get', 'project-id'), cmd('upload', 'project-id file resource-id type')] }
  ] }
  const calls: string[][] = []
  const ok = (data: unknown) => ({ exitCode: 0, stdout: JSON.stringify({ schemaVersion: '1', ok: true, data }) })
  const value = (args: string[], name: string) => args[args.indexOf(`--${name}`) + 1]
  const runner: dreamina.DreaminaRunner = async args => {
    calls.push(args)
    const nodeId = value(args, 'node-id')
    if (args[0] === 'version') return ok({ version: 'fixture' })
    if (args[0] === 'schema') return ok(schema)
    switch (args.slice(0, 2).join(' ')) {
      case 'auth status': return ok({ loggedIn: true })
      case 'voice list': return ok({ models: { actor: { items: ['低语', '明亮'].map(voiceName => ({ voiceName })) } } })
      case 'model list': return ok({ items: [{ model: 'fixture', modes: [{ name: 'm2v', flags: [{ flag: 'ratio' }, { flag: 'duration' }],
        references: { min: 1, max: 3, types: ['image', 'video'].map(mediaType => ({ mediaType, min: 0, max: 3 })) } }] }] })
      case 'canvas create': return ok({ project: { projectId: project.id } })
      case 'resource upload': return ok({ resourceId: value(args, 'resource-id'), mediaType: value(args, 'type') })
      case 'node create': return ok({ node: { nodeId }, mutation: { savedDraftVersion: 1 } })
      case 'node quote': return ok({ items: [{ nodeId, maxCredits: 5 }], totalMaxCredits: 5, draftVersion: 1 })
      case 'node confirm': return ok({ creditConfirmationToken: 'fixture', creditCeiling: 5, draftVersion: 1 })
      case 'node run': return ok({ items: [{ nodeId, submitId: value(args, 'submit-id'), state: 'accepted' }] })
      default: throw new Error(args.join(' '))
    }
  }
  const actual = dreamina.runDreamina
  const spy = vi.spyOn(dreamina, 'runDreamina').mockImplementation((open, job, action, _, guard) => actual(open, job, action, runner, guard))
  const job = await prepare(project, true).finally(() => spy.mockRestore())
  const uploads = calls.filter(args => args[1] === 'upload')
  const [save] = calls.filter(args => args[0] === 'node' && args[1] === 'create')
  expect(calls.filter(args => args[1] === 'run').map(args => value(args, 'node-id'))).toEqual([value(save, 'node-id')])
  expect(value(save, 'prompt')).toBe(job.input.prompt)
  expect(save.flatMap((flag, i) => flag === '--ref' ? [save[i + 1]] : [])).toEqual(uploads.map(args => `res:${value(args, 'resource-id')}`))
  return { job, save, files: uploads.map(args => value(args, 'file')) }
}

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
  expect(job.input.prompt).toMatch(/站位：小满·雨衣靠右\n镜头 2 .*小满·雨衣回头\n小满·雨衣：绿衣\n小满·雨衣：红衣$/)
  expect(files).toEqual(['/fixture/assets/sun.png', '/fixture/assets/rain.png'])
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
  expect(files).toEqual(['/fixture/assets/rain.png', '/fixture/assets/sun.png'])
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
  expect(files).toEqual(['/fixture/assets/sun.png'])
  const track = project.sequences[0].tracks[0]
  expect(previewFrame(track, 150)?.assetId).toBe('rain')
  track.director = { prompt: '', assetIds: ['rain'], entities: [{ entityId: 'actor' }] }
  expect((await submit(project)).files).toEqual(['/fixture/assets/rain.png', '/fixture/assets/sun.png'])
  track.mode = 'animatic'
  track.frames!.push({ id: 'b', at: 300, assetId: 'base', submit: true, prompt: '' })
  expect(storyboardFrames(track).filter(frame => frame.assetId)).toEqual([{ start: 300, duration: 150, assetId: 'base' }])
  expect((await submit(project)).files).toEqual(['/fixture/animatic.mp4'])
})

it('仅预演的主图与同帧辅助图、实体封面重合时，自动补图保留其他原件，手选仍优先', async () => {
  const project = scene({ frames: [
    { id: 'a', at: 0, assetId: 'base', submit: false, prompt: '@小满出门', assetIds: ['base'] },
    { id: 'b', at: 450, assetId: 'sun', submit: false, prompt: '' }
  ] })
  project.entities[0].coverId = 'base'
  project.entities[0].assetIds.push('sun')
  const { job, files } = await submit(project)
  expect(job.input.prompt).toContain('小满：常服')
  expect(files).toEqual(['/fixture/assets/sun.png'])
  project.sequences[0].tracks[0].director = { prompt: '', assetIds: ['base'] }
  expect((await submit(project)).files).toEqual(['/fixture/assets/base.png'])
})

it('配音逐条优先指定音色，空音色回退到整轨角色，提交只含按序台词和有效音色', async () => {
  const project = scene({ kind: 'aiAudio', mode: 'tts', director: { prompt: '场记', entities: [rain] }, cues: [
    { id: 'c', at: 200, text: '下雨了。', entity: { entityId: 'actor' }, voice: '  ' },
    { id: 'b', at: 100, text: '@小满 走吧。' },
    { id: 'a', at: 0, text: '@小满·夏装 快！', entity: sun, voice: ' 低语 ', fields: { 配音者: '@小满·夏装', 情绪: '急促' } },
    { id: 'pause', at: 50, text: '', voice: '明亮', fields: { 停顿: '一拍' } }
  ] })
  project.entities[0].voice = ''
  const { job, save, files } = await submit(project)
  expect(job.input.cueSheet?.match(/音色：低语/g)).toHaveLength(3)
  expect(job.input.cueSheet).toContain('停顿：一拍')
  expect(save.slice(save.indexOf('--mode'), save.indexOf('--format'))).toEqual([
    '--mode', 'tts', '--prompt', '快！\n走吧。\n下雨了。', '--voice-name', '低语'
  ])
  expect(files).toEqual([])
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
