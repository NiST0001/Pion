import { join } from 'node:path'
import { expect, it } from 'vitest'
import { hasMediaTools, mediaRoot, media } from '../fixtures'
import { CreationWorkspace } from '../../../../src/main/creation/workspace'
import type { OpenProject } from '../../../../src/shared/creation'

// Each local take is timed to the original cut and associated with its own draft.
async function samples(root: string) {
  const [film, speech, score, temp, foley] = ['三镜.mkv', '台词.wav', '配乐.wav', '临时音乐.wav', '本地音效.wav'].map(name => join(root, name))
  const tone = (hz: string, duration: number, gate = '1') => `aevalsrc='0.125*sin(2*PI*(${hz})*t)*(${gate})':s=48000:d=${duration}`
  await media('-f', 'lavfi', '-i', "color=red:s=64x36:r=24:d=15,drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(n,120)',drawbox=w=iw:h=ih:c=lime:t=fill:enable='gte(n,240)'",
    ...[tone('200', 15), tone('1200', 7, 'lt(t,1)+gte(t,6)'), tone('if(lt(t,5),400,if(lt(t,10),600,800))', 15),
      tone('1000', 15), tone('1400', 6, 'lt(mod(t,5),0.125)')].flatMap(filter => ['-f', 'lavfi', '-i', filter]),
    '-map', '0:v', '-map', '1:a', '-c:v', 'ffv1', '-c:a', 'pcm_s16le', film,
    '-map', '2:a', speech, '-map', '3:a', score, '-map', '4:a', temp, '-map', '5:a', foley)
  return { film, speech, score, temp, foley }
}

// Project onto each tone over the central 20 ms of every frame. All frequencies have an integer
// number of cycles here, so even four simultaneous sources remain distinguishable after AAC encoding.
async function inspect(file: string) {
  const rgb = await media('-i', file, '-map', '0:v', '-vf', 'scale=1:1', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
  const pcm = await media('-i', file, '-map', '0:a', '-ac', '1', '-ar', '12000', '-f', 'f32le', '-')
  const frames = Array.from({ length: 360 }, (_, i) => i)
  expect(rgb).toHaveLength(frames.length * 3)
  const colors = frames.map(i => 'RGB'[rgb.subarray(i * 3, i * 3 + 3).findIndex(v => v > 200)]).join('')
  expect(colors).toBe('R'.repeat(120) + 'B'.repeat(120) + 'G'.repeat(120))
  const samplesPerFrame = 12000 / 24, window = 240
  const active = (hz: number) => frames.filter(frame => {
    const first = frame * samplesPerFrame + (samplesPerFrame - window) / 2
    let re = 0, im = 0
    for (let i = 0; i < window; i++) {
      const sample = pcm.readFloatLE((first + i) * 4)
      const phase = 2 * Math.PI * hz * i / 12000
      re += sample * Math.cos(phase)
      im += sample * Math.sin(phase)
    }
    return 2 * Math.hypot(re, im) / window > 0.04
  })
  expect(active(200)).toEqual(frames) // Original production sound, including both cuts.
  for (const [i, hz] of [400, 600, 800].entries()) expect(active(hz)).toEqual(frames.slice(i * 120, (i + 1) * 120))
  expect(active(1000)).toEqual([])
  expect(active(1200)).toEqual([...frames.slice(96, 120), ...frames.slice(240, 264)])
  expect(active(1400)).toEqual([120, 121, 122, 240, 241, 242])
}

it.runIf(hasMediaTools)('三镜配音和配乐按轨编排，重开后关联配乐并换版，原声、停顿、转折与本地音效逐帧对齐', async () => {
  const root = await mediaRoot('oneiron-audio-delivery-')
  const start = () => new CreationWorkspace(join(root, 'profile'), join(root, 'sdk'))
  let workspace = start(), target = {}
  async function run(op: string, args = {}) {
    const { project } = await workspace.run({ op, args: { ...target, ...args } }, () => {}) as OpenProject
    target = { projectId: project.id, revision: project.revision }
    return project
  }
  const sequenceId = 'cut'
  const select = (trackId: string, assetId: string) => ({ op: 'version.select', args: { trackId, assetId } })
  const { film, speech, score, temp, foley } = await samples(root)
  await run('create', { directory: root, name: '过桥' })
  const [video, scratch, effect] = (await run('assets.import', { paths: [film, temp, foley] })).assets
  const cut = await run('sequences.save', { sequence: { id: sequenceId, width: 64, height: 36, fps: 24, sampleRate: 48000, tracks: [
    { id: 'picture', kind: 'aiVideo', duration: 360, selectedId: video.id,
      shots: ['出门', '过桥', '到家'].map((prompt, i) => ({ id: `shot-${i}`, start: i * 120, prompt })) },
    { id: 'voice', kind: 'aiAudio', mode: 'tts', start: 96, duration: 168, cues: [
      { id: 'a', at: 0, duration: 24, text: '听。', voice: '低语' },
      { id: 'pause', at: 24, duration: 120, text: '', fields: { 停顿: '等过桥后再说' } },
      { id: 'b', at: 144, duration: 24, text: '到家了。', voice: '低语' }
    ] },
    { id: 'fx', kind: 'aiAudio', mode: 'sfx', start: 120, duration: 144, cues: [
      { id: 'step', at: 0, duration: 3, text: '踏上桥板' }, { id: 'door', at: 120, duration: 3, text: '开门声' }
    ] },
    { id: 'bed', kind: 'aiAudio', mode: 'music', model: 'score', duration: 360,
      cues: ['钢琴', '转为弦乐', '加入木管'].map((text, i) => ({ id: `cue-${i}`, at: i * 120, text })) }
  ] } })
  const [picture, original, ...lanes] = cut.sequences[0].tracks
  const [voice, fx, bed] = lanes.map(t => t.generations![0])
  expect(original).toMatchObject({ kind: 'audio', clips: [{ link: picture.generations![0].id, assetId: video.id, duration: 360, stream: 0 }] })
  const inputs = [voice, fx, bed].map(track => ({ provider: 'local', kind: 'audio', sequenceId, trackId: track.id, prompt: '', assetIds: [] }))
  const { jobs } = await run('generate.prepare', { inputs })
  const [tts, sfx, music] = jobs
  expect(jobs.map(j => [j.input.trackId, j.status])).toEqual([['voice', 'draft'], ['fx', 'draft'], ['bed', 'draft']])
  expect(tts.input.cueSheet).toContain('备注 [1s–6s]：停顿：等过桥后再说')
  expect(sfx.input.prompt.split('\n').slice(1)).toEqual(['音效 [0s–0.125s]：踏上桥板', '音效 [5s–5.125s]：开门声'])
  expect(music.input.prompt.split('\n').slice(1)).toEqual(['音乐 [0s]：钢琴', '音乐 [5s]：转为弦乐', '音乐 [10s]：加入木管'])
  const ids = jobs.map(j => j.id)
  const drafts = await run('generate.confirm', { ids: [...ids, tts.id] })
  expect(drafts.jobs).toEqual(jobs)
  const partial = await run('generate.attach', { id: tts.id, path: speech })
  expect(partial.jobs.map(j => j.status)).toEqual(['done', 'draft', 'draft'])
  const spoken = partial.assets.at(-1)!
  await run('timeline.edit', { sequenceId, edits: [select(fx.id, effect.id), select(bed.id, scratch.id)] })
  const checkpoint = await run('save')
  workspace = start()
  expect(await run('open')).toEqual(checkpoint)
  expect((await run('generate.status', { ids })).jobs).toEqual(checkpoint.jobs)
  const attached = await run('generate.attach', { id: music.id, path: score })
  const scoreTake = attached.assets.at(-1)!
  expect(attached.sequences[0].tracks[4].generations![0]).toMatchObject({ selectedId: scratch.id, versions: [scratch.id, scoreTake.id] })
  await run('timeline.edit', { sequenceId, edits: [select(bed.id, scoreTake.id)] })
  const saved = await run('save')
  workspace = start()
  const restored = await run('open')
  expect(restored).toEqual(saved)
  const takes = [
    { ...voice, versions: [spoken.id], selectedId: spoken.id, preview: false },
    { ...fx, versions: [effect.id], selectedId: effect.id, preview: false },
    { ...bed, versions: [scratch.id, scoreTake.id], selectedId: scoreTake.id, preview: false }]
  expect(restored.sequences[0].tracks).toEqual([picture, original, ...lanes.map((t, i) => ({ ...t, generations: [takes[i]] }))])
  expect(restored.assets.map(a => a.jobId)).toEqual([undefined, undefined, undefined, tts.id, music.id])
  expect(restored.jobs[1]).toEqual(drafts.jobs[1])
  expect(restored.jobs[1].outputId).toBeUndefined()
  for (const [job, asset] of [[tts, spoken], [music, scoreTake]] as const) {
    expect(restored.jobs.find(j => j.id === job.id)).toMatchObject({ status: 'done', outputId: asset.id,
      remote: { delivery: 'manual' } })
  }
  const file = join(root, '成片.mp4')
  await run('render', { file, sequenceId })
  await inspect(file)
})
