import { describe, expect, it } from 'vitest'
import type { CreationProject, Keyframe, Track } from '../../../../src/shared/creation'
import { resolveGenerationInput } from '../../../../src/main/creation/entities'
import { runGeneration } from '../../../../src/main/creation/generation'
import { CreationProjects } from '../../../../src/main/creation/projects'
import { compileTrack, storyboardFrames } from '../../../../src/main/creation/storyboard'
import { applyTimelineEdit } from '../../../../src/main/creation/timeline'

const actor = { entityId: 'actor' }
const variant = { ...actor, variantId: 'coat' }

function project(track: Track, fps = 24, fpsDen = 1): CreationProject {
  return {
    id: 'project', version: 1, revision: 1, name: '雨夜', updatedAt: 0, jobs: [],
    types: [{ id: 'role', name: '角色', fields: [] }],
    assets: [...new Set(track.frames?.map(frame => frame.assetId))].map(id => ({
      id, name: id, path: `${id}.png`, kind: 'image', updatedAt: 0, tags: [], folder: ''
    })),
    entities: [{ id: actor.entityId, typeId: 'role', name: '小满', description: '', values: {}, updatedAt: 0,
      assetIds: [], voice: '清亮', variants: [{ id: 'coat', name: '雨衣', voice: '低语' }] }],
    sequences: [{ id: 'seq', name: '序章', width: 1920, height: 1080, fps, fpsDen, sampleRate: 48000, tracks: [track], updatedAt: 0 }]
  }
}

it('素材引用按编号绑定总库原件，改名、同名和重复引用保持一致', () => {
  const track: Track = { id: 'v', name: '视频', kind: 'aiVideo', start: 0, duration: 120, clips: [],
    provider: 'evolink', director: { prompt: '@【海#one】 和 @小满', fields: { 背景: '@【海#two】' } },
    shots: [{ id: 's', start: 0, prompt: '@【海#one】' }], frames: [picture(0, 'one', false), picture(24, 'two', false)] }
  const p = project(track)
  p.assets[0].name = '日出'
  const input = resolveGenerationInput(p, compileTrack(p, 'seq', 'v'))
  expect(input.assetIds).toEqual(['one', 'two'])
  expect(input.prompt).toContain('@image1 和 小满')
  expect(input.prompt).toContain('背景：@image2')
  expect(input.prompt).not.toContain('@【')
  const image = resolveGenerationInput(p, { provider: 'codex', kind: 'image', prompt: '@【海#one】', assetIds: ['two'] })
  expect(image.assetIds).toEqual(['two', 'one'])
  expect(image.prompt).toBe('参考图 2')
  expect(() => resolveGenerationInput(p, { ...image, prompt: '@【海#gone】' })).toThrow('重新选择素材')
  const speech = resolveGenerationInput(p, { provider: 'local', kind: 'audio', mode: 'tts', prompt: '@【海#one】 早安', assetIds: [] })
  expect(speech.prompt).toBe('早安')
  expect(speech.assetIds).toEqual(['one'])
})

function picture(at: number, assetId: string, submit = true): Keyframe {
  return { id: `f${at}`, at, assetId, submit, prompt: '' }
}

// Use the same prepare payload as the inspector. Keep the project and its only checkpoint in memory.
async function prepare(project: CreationProject, kind: 'video' | 'audio') {
  const projects = new CreationProjects('/fixture')
  projects.checkpoint = async open => open
  const entry = { id: project.id, name: project.name, file: '/fixture/project.oneironproj', openedAt: 0 }
  const input = { kind, provider: kind === 'video' ? 'jimeng-novel' : 'local', sequenceId: 'seq', trackId: project.sequences[0].tracks[0].id, prompt: '', assetIds: [] }
  const result = await runGeneration(projects, { project, entry }, 'generate.prepare', { inputs: [input] }, 'window', '/fixture/sdk', () => {})
  expect(result.project.jobs).toHaveLength(1)
  expect(result.project.jobs[0].status).toBe('draft')
  expect(result.project.jobs[0].clipName).toBe(project.sequences[0].tracks[0].name)
  return result.project.jobs[0].input
}

describe('生成片段编排', () => {
  it('视频提示词按整秒标注相邻镜头和关键帧，保留实际切镜帧', () => {
    const track: Track = {
      id: 'v', name: '测试', kind: 'aiVideo', start: 0, duration: 390, clips: [],
      shots: [{ id: 'second', start: 148, prompt: '推进' }], frames: [picture(148, 'a')]
    }
    const { prompt } = compileTrack(project(track, 30), 'seq', 'v')
    expect(prompt).toContain('镜头 1 [0s–5s]')
    expect(prompt).toContain('镜头 2 [5s–13s]：推进')
    expect(prompt).toContain('关键帧 [5s]：参考图 1')
    expect(storyboardFrames(track)[1].start).toBe(148)
  })

  it('15 秒三镜六帧只编排一项，按片段内时间关联素材、镜头和实体', async () => {
    const track: Track = {
      id: 'v', kind: 'aiVideo', name: '夜路', start: 720, duration: 360, clips: [], model: 'video-model', resolution: '1080p',
      director: { prompt: '雨夜', fields: { 色调: '偏冷' }, entities: [actor] },
      shots: [
        { id: 'c', start: 240, prompt: '收伞' }, { id: 'a', start: 0, prompt: '出门', fields: { 运镜: '跟拍' } },
        { id: 'b', start: 120, prompt: '过桥', entities: [variant] }
      ],
      frames: [picture(336, 'f'), picture(240, 'e'), picture(72, 'b'), picture(0, 'a'), picture(204, 'd'),
        { ...picture(144, 'c'), prompt: '回头', fields: { 景别: '特写' }, entities: [variant] }]
    }
    const input = project(track)
    const before = structuredClone(input)
    const request = compileTrack(input, 'seq', 'v')
    expect(request).toMatchObject({ provider: 'jimeng-novel', kind: 'video', mode: 'references', sequenceId: 'seq', trackId: 'v',
      model: 'video-model', ratio: '16:9', resolution: '1080p', duration: 15, assetIds: ['a', 'b', 'c', 'd', 'e', 'f'], entities: [actor, variant] })
    expect(request.prompt.match(/镜头 \d/g)).toHaveLength(3)
    expect(request.prompt.match(/关键帧/g)).toHaveLength(6)
    expect(request.prompt).toContain('雨夜；色调：偏冷；@小满')
    expect(request.prompt).toContain('[0s–5s]：出门；运镜：跟拍')
    expect(request.prompt).toContain('[5s–10s]：过桥；@小满·雨衣')
    expect(request.prompt).toContain('[6s]：参考图 3；回头；景别：特写；@小满·雨衣')
    expect(request.prompt).toContain('[10s–15s]：收伞')
    expect(storyboardFrames(track)).toEqual([
      { start: 0, duration: 72, assetId: 'a' }, { start: 72, duration: 48, assetId: 'b' },
      { start: 120, duration: 24 }, { start: 144, duration: 60, assetId: 'c' }, { start: 204, duration: 36, assetId: 'd' },
      { start: 240, duration: 96, assetId: 'e' }, { start: 336, duration: 24, assetId: 'f' }
    ])
    expect(input).toEqual(before)
    const prepared = await prepare(input, 'video')
    expect(prepared).toEqual(resolveGenerationInput(input, request))
    expect(prepared.prompt.match(/镜头 \d/g)).toHaveLength(3)
    expect(prepared.prompt.match(/关键帧/g)).toHaveLength(6)
  })

  it('30000/1001 fps 的 450 帧按模型原档位请求 15 秒，裁掉的镜头、图片和实体留在本地', async () => {
    const track: Track = {
      id: 'v', kind: 'aiVideo', name: '夜路', start: 48, duration: 600, clips: [], model: 'fixture',
      modelSpec: { model: 'fixture', mode: 'm2v', durations: [5, 10, 15] },
      shots: [{ id: 'a', start: 0, prompt: '出门', entities: [variant] }, { id: 'b', start: 150, prompt: '过桥' }],
      frames: [picture(0, 'before'), picture(150, 'bridge'), picture(600, 'after')]
    }
    const input = project(track, 30000, 1001)
    applyTimelineEdit(input, 'timeline.edit', { sequenceId: 'seq', edits: [
      { op: 'track.resize', args: { trackId: 'v', duration: 420, head: true } }
    ] })
    const trimmed = input.sequences[0].tracks[0]
    expect(trimmed.duration).toBe(450)
    expect(storyboardFrames(trimmed)).toEqual([{ start: 0, duration: 450, assetId: 'bridge' }])
    const request = await prepare(input, 'video')
    expect(request).toMatchObject({ model: 'fixture', duration: 15, assetIds: ['bridge'], entities: [] })
    expect(request.prompt).toContain('过桥')
    expect(request.prompt).not.toContain('出门')
    trimmed.model = 'other'
    expect(compileTrack(input, 'seq', 'v').duration).toBeCloseTo(15.015)
    trimmed.model = 'fixture'
    trimmed.duration = 449
    expect(compileTrack(input, 'seq', 'v').duration).toBeCloseTo(449 * 1001 / 30000, 6)
  })

  it('参考视频保留镜头空段，跳过未选图片与轨外帧，重复用图复用同一素材', () => {
    const track: Track = {
      id: 'v', name: '转场', kind: 'aiVideo', clips: [], start: 200, duration: 80, mode: 'animatic',
      director: { prompt: '@小满·雨衣举伞' },
      frames: [picture(8, 'a'), picture(26, 'private', false), picture(56, 'a'), picture(80, 'past-end')],
      shots: [{ id: 'empty', start: 20, prompt: '' }, { id: 'end', start: 40, prompt: '' }]
    }
    expect(storyboardFrames(track)).toEqual([
      { start: 0, duration: 8 }, { start: 8, duration: 12, assetId: 'a' }, { start: 20, duration: 20 },
      { start: 40, duration: 16 }, { start: 56, duration: 24, assetId: 'a' }
    ])
    const input = project(track)
    const request = resolveGenerationInput(input, compileTrack(input, 'seq', 'v'))
    expect(request).toMatchObject({ mode: 'animatic', assetIds: ['a'], entities: [variant] })
    expect(request.prompt).toContain('小满·雨衣举伞')
  })

  it('逐层合并手选素材和 @变体，统一编号并只展开一次；预演只使用已勾选的关键帧', () => {
    const director = { prompt: '@小满·雨衣出门', fields: { '天气/光线': '雨后微光' }, assetIds: ['a'] }
    const shot = { id: 's', start: 0, prompt: '侧面', fields: { 站位: '@小满·雨衣靠右' }, entities: [variant], assetIds: ['c', 'a'] }
    const key = { ...picture(24, 'b'), fields: { 动作: '@小满·雨衣回头' }, entities: [variant], assetIds: ['b', 'd'] }
    const track: Track = {
      id: 'v', kind: 'aiVideo', name: '夜路', start: 180, duration: 360, clips: [], director, shots: [shot],
      frames: [key, picture(48, 'private', false), ...['a', 'c', 'd', 'auto'].map((id, i) => picture(360 + i, id))]
    }
    const input = project(track)
    input.entities[0].variants[0].description = '红色防水外套'
    input.entities[0].assetIds = ['auto']
    const draft = compileTrack(input, 'seq', 'v')
    const request = resolveGenerationInput(input, draft)
    expect(request).toMatchObject({ assetIds: ['a', 'c', 'b', 'd', 'auto'], entities: [variant] })
    expect(request.prompt).toContain('参考图 1；小满·雨衣出门；天气/光线：雨后微光')
    expect(request.prompt).toContain('参考图 2；参考图 1；侧面；站位：小满·雨衣靠右')
    expect(request.prompt).toContain('关键帧 [1s]：参考图 3；参考图 4；动作：小满·雨衣回头')
    expect(request.prompt.match(/红色防水外套/g)).toHaveLength(1)
    expect(request.prompt.match(/小满·雨衣/g)).toHaveLength(4)
    track.mode = 'animatic'
    expect(compileTrack(input, 'seq', 'v')).toMatchObject({ mode: 'animatic', assetIds: ['b'] })
    expect(storyboardFrames(track)).toEqual([{ start: 0, duration: 24 }, { start: 24, duration: 336, assetId: 'b' }])
  })

  it.each([['music', '音乐'], ['sfx', '音效']] as const)('%s 按有理帧率保留音轨总长和提示位置', async (mode, label) => {
    const track: Track = {
      id: 'a', name: '雨声', kind: 'aiAudio', start: 200, duration: 300, clips: [], mode,
      director: { prompt: '港口' }, cues: [
        { id: 'b', at: 150, duration: 60, text: '雨停了', fields: { 强度: '轻' } },
        { id: 'c', at: 240, text: '@小满 哼唱' },
        { id: 'a', at: 0, text: '下雨了', entity: variant }, { id: 'out', at: 300, text: '已裁去' }
      ]
    }
    const input = project(track, 30000, 1001)
    const request = compileTrack(input, 'seq', 'a')
    expect(request).toMatchObject({ kind: 'audio', mode, provider: 'local', duration: 10.01, assetIds: [], entities: [variant, actor] })
    expect(request.prompt).toContain(`${label} [0s]：下雨了；@小满·雨衣`)
    expect(request.prompt).toContain(`${label} [5.005s–7.007s]：雨停了；强度：轻`)
    expect(request.prompt.indexOf('下雨了')).toBeLessThan(request.prompt.indexOf('雨停了'))
    expect(request.prompt).not.toContain('已裁去')
    expect(request.prompt).toContain('音色：低语')
    expect(request.prompt).toContain(`${label} [8.008s]：@小满 哼唱；音色：清亮`)
    const prepared = await prepare(input, 'audio')
    expect(prepared).toMatchObject({ kind: 'audio', mode, duration: 10.01, assetIds: [] })
    expect(prepared.prompt).toContain(`${label} [8.008s]：小满 哼唱；音色：清亮`)
    expect(prepared.voice).toBeUndefined()
  })

  it('配乐把曲风、乐器、节奏和转折写进提示；切到音效仅编排本地描述和区间', async () => {
    const track: Track = {
      id: 'a', name: '雷雨', kind: 'aiAudio', start: 720, duration: 240, clips: [], mode: 'music', model: '配乐模型',
      cues: [{ id: 'm', at: 48, duration: 72, text: '雨中行进', fields: {
        曲风: '室内乐', 乐器: '弦乐与钢琴', 节奏: '每分钟 90 拍', 转折: '由弱到强', 备注: '  '
      } }]
    }
    const score = await prepare(project(track), 'audio')
    expect(score).toMatchObject({ mode: 'music', model: '配乐模型', duration: 10,
      prompt: '片段 [10s，240 帧]：\n音乐 [2s–5s]：雨中行进；曲风：室内乐；乐器：弦乐与钢琴；节奏：每分钟 90 拍；转折：由弱到强' })
    expect(score.cueSheet).toBeUndefined()
    track.mode = 'sfx'
    track.cues = [{ id: 's', at: 216, duration: 48, text: '一声闷雷', fields: { 位置: '右后方', 强度: '逐渐减弱' } }]
    const effect = await prepare(project(track), 'audio')
    expect(effect).toMatchObject({ mode: 'sfx', duration: 10, prompt: expect.stringContaining('音效 [9s–10s]：一声闷雷；位置：右后方；强度：逐渐减弱') })
    expect(effect.model).toBeUndefined()
    expect(track.model).toBe('配乐模型')
  })

  it('配音者可引用变体，语速、情绪和停顿只在本地时间表；静默标记独立于选声', async () => {
    const track: Track = {
      id: 'a', name: '对白', kind: 'aiAudio', start: 100, duration: 120, clips: [], mode: 'tts', cues: [
        { id: 'a', at: 0, text: '等一下。', fields: { 配音者: '@小满·雨衣', 语速: '放慢', 情绪: '对 @小满 轻声说', 停顿: '句尾两拍' } },
        { id: 'b', at: 24, duration: 12, text: '', fields: { 停顿: '等 @场外提示' } },
        { id: 'c', at: 36, text: '走吧。' }
      ]
    }
    const input = await prepare(project(track), 'audio')
    expect(input).toMatchObject({ prompt: '等一下。\n走吧。', voice: '低语', entities: [variant], assetIds: [] })
    expect(input.cueSheet).toContain('台词 [0s]：等一下。；配音者：@小满·雨衣；语速：放慢；情绪：对 @小满 轻声说；停顿：句尾两拍；音色：低语')
    expect(input.cueSheet).toContain('备注 [1s–1.5s]：停顿：等 @场外提示')
    track.cues = [{ id: 'b', at: 24, text: '', entity: actor, fields: { 停顿: '等待' } }, { id: 'c', at: 36, text: '走吧。' }]
    const uncast = await prepare(project(track), 'audio')
    expect(uncast.prompt).toBe('走吧。')
    expect(uncast.voice).toBeUndefined()
  })

  it('配音按轨内时序合为纯台词；音色、时点、截尾、同帧顺序和表演备注分开保留', async () => {
    const track: Track = {
      id: 'a', kind: 'aiAudio', name: '对白', start: 720, duration: 360, clips: [], mode: 'tts', model: '音乐模型',
      director: { prompt: '悬疑片', fields: { 口音: '南方' } }, cues: [
        { id: 'c', at: 336, duration: 80, text: '快跑！', voice: '低语', entity: actor },
        { id: 'a', at: 24, duration: 48, text: '@小满·雨衣 雨停了。', fields: { 表情: '紧张' } },
        { id: 'b', at: 24, text: '听！', fields: { 角色: '@小满·雨衣' } },
        { id: 'out', at: 360, text: '轨外', voice: '另一人' }
      ]
    }
    const input = project(track)
    input.entities[0].description = '这段设定保留在实体中'
    const draft = compileTrack(input, 'seq', 'a')
    expect(draft.cueSheet).toContain('口音：南方')
    expect(draft.cueSheet).toContain('台词 [1s–3s]：@小满·雨衣 雨停了。；表情：紧张；音色：低语')
    expect(draft.cueSheet).toContain('台词 [1s]：听！；角色：@小满·雨衣；音色：低语')
    expect(draft.cueSheet).toContain('台词 [14s–15s]：快跑！；@小满；音色：低语')
    expect(draft.cueSheet).not.toContain('轨外')
    const request = await prepare(input, 'audio')
    expect(request).toMatchObject({ cueSheet: draft.cueSheet, kind: 'audio', mode: 'tts', prompt: '雨停了。\n听！\n快跑！',
      voice: '低语', duration: 15, assetIds: [], entities: [variant, actor] })
    expect(request.model).toBeUndefined()
  })

  it('配音沿片段实体继承音色；多音色明确提示拆段，保留未修改的编排', () => {
    const track: Track = {
      id: 'a', kind: 'aiAudio', name: '声音', start: 0, duration: 300, clips: [], mode: 'tts',
      director: { prompt: '@小满·雨衣 雨停了。' }
    }
    const input = project(track, 30000, 1001)
    expect(compileTrack(input, 'seq', 'a')).toMatchObject({ prompt: '雨停了。', voice: '低语', duration: 10.01 })
    track.cues = [{ id: 'a', at: 0, text: '走吧。' }, { id: 'b', at: 150, duration: 60, text: '@小满 等等。' }]
    const before = structuredClone(track)
    expect(() => compileTrack(input, 'seq', 'a')).toThrow('一种音色')
    expect(track).toEqual(before)
    track.cues[1].voice = '低语'
    const draft = compileTrack(input, 'seq', 'a')
    expect(draft).toMatchObject({ prompt: '走吧。\n等等。', voice: '低语' })
    expect(draft.cueSheet).toContain('台词 [5.005s–7.007s]')
    track.director = { prompt: '雨夜', entities: [variant] }
    delete track.cues[1].voice
    expect(compileTrack(input, 'seq', 'a')).toMatchObject({ prompt: '走吧。\n等等。', voice: '低语', entities: [variant] })
  })
})
