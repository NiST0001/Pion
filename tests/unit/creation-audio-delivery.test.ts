import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import * as dreamina from '../../src/main/creation/dreamina'
import { CreationWorkspace } from '../../src/main/creation/workspace'
import type { OpenProject } from '../../src/shared/creation'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const media = async (...args: string[]) => (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer' })).stdout

// Keep the real adapter, including capability discovery and the query-only path after a lost receipt.
function canvas() {
  const command = (name: string, flags: string) => ({ name, flags: flags.split(' ').map(name => ({
    name, constraints: name === 'mode' ? 'tts|music' : undefined
  })) })
  const node = 'project-id node-id'
  const schema = { command: 'dreamina-canvas', subcommands: [
    { name: 'auth', subcommands: [{ name: 'status' }] },
    { name: 'canvas', subcommands: [command('create', 'project-id')] },
    { name: 'voice', subcommands: [command('list', 'model offset count')] },
    { name: 'model', subcommands: [command('list', 'type')] },
    { name: 'node', subcommands: [
      { name: 'create', subcommands: [command('audio', `${node} update-id title mode prompt model duration voice-name`)] },
      command('quote', node), command('confirm', `${node} credit-ceiling`), command('run', `${node} submit-id credit-token`)
    ] },
    { name: 'operation', subcommands: [command('status', 'project-id')] },
    { name: 'resource', subcommands: [command('get', 'project-id')] }
  ] }
  const ok = (data: unknown) => ({ exitCode: 0, stdout: JSON.stringify({ schemaVersion: '1', ok: true, data }) })
  const plans: string[][] = [], submissions: string[][] = [], queries: string[] = []
  let musicNode: string
  const runner: dreamina.DreaminaRunner = async args => {
    const value = (key: string) => args[args.indexOf(`--${key}`) + 1]
    const nodeId = value('node-id')
    if (args[0] === 'version') return ok({ version: 'fixture' })
    if (args[0] === 'schema') return ok(schema)
    switch (args.slice(0, 2).join(' ')) {
      case 'auth status': return ok({ loggedIn: true })
      case 'voice list': return ok({ models: { actor: { items: [{ voiceName: '低语' }] } } })
      case 'model list': return ok({ items: [{ model: 'score', modes: [{ name: 'music', flags: [{ flag: 'duration', values: [15] }] }] }] })
      case 'canvas create': return ok({ project: { projectId: value('project-id'), webUrl: 'https://example.invalid/fixture' } })
      case 'node create': {
        if (value('mode') === 'music') musicNode = nodeId
        plans.push([nodeId, value('mode'), value('prompt'), value(value('mode') === 'music' ? 'duration' : 'voice-name')])
        return ok({ node: { nodeId }, mutation: { savedDraftVersion: 1 } })
      }
      case 'node quote': return ok({ items: [{ nodeId, maxCredits: 5 }], totalMaxCredits: 5, draftVersion: 1 })
      case 'node confirm': return ok({ creditConfirmationToken: 'fixture', creditCeiling: 5, draftVersion: 1 })
      case 'node run': {
        const submitId = value('submit-id')
        submissions.push([nodeId, submitId])
        if (nodeId === musicNode) throw new Error('模拟配乐提交回执丢失')
        return ok({ items: [{ nodeId, submitId, state: 'accepted' }] })
      }
      case 'operation status':
        queries.push(args[2])
        return ok({ operationRef: args[2], state: 'succeeded', resources: [{ resourceId: `audio-${args[2]}`, state: 'succeeded' }] })
      case 'resource get': return ok({ resourceId: args[2], type: 'audio', status: 'success' })
      default: throw new Error(args.join(' '))
    }
  }
  const actual = dreamina.runDreamina
  vi.spyOn(dreamina, 'runDreamina').mockImplementation((open, job, action, _, guard) => actual(open, job, action, runner, guard))
  return { plans, submissions, queries }
}

// The WAVs stand in for manually timed local takes. TTS receives only the two lines, never the pause instructions.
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

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('三镜配音和配乐每轨提交一次，重开找回配乐后换版，原声、停顿、转折与本地音效逐帧对齐', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-audio-delivery-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const { plans, submissions, queries } = canvas()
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
  const [picture, original, voice, fx, bed] = cut.sequences[0].tracks
  expect(original).toMatchObject({ kind: 'audio', linkedTrackId: picture.id, clips: [{ assetId: video.id, duration: 360, stream: 0 }] })
  const inputs = [voice, fx, bed].map(track => ({ provider: 'dreamina', kind: 'audio', sequenceId, trackId: track.id, prompt: '', assetIds: [] }))
  const { jobs } = await run('generate.prepare', { inputs })
  const [tts, sfx, music] = jobs
  expect(jobs.map(j => [j.input.trackId, j.status])).toEqual([['voice', 'draft'], ['fx', 'draft'], ['bed', 'draft']])
  expect(plans).toEqual([])
  expect(tts.input.cueSheet).toContain('备注 [1s–6s]：停顿：等过桥后再说')
  expect(sfx.input.prompt.split('\n').slice(1)).toEqual(['音效 [0s–0.125s]：踏上桥板', '音效 [5s–5.125s]：开门声'])
  expect(music.input.prompt.split('\n').slice(1)).toEqual(['音乐 [0s]：钢琴', '音乐 [5s]：转为弦乐', '音乐 [10s]：加入木管'])
  const ids = jobs.map(j => j.id)
  const quoted = await run('generate.confirm', { ids: [...ids, tts.id] })
  expect(quoted.jobs.map(j => j.status)).toEqual(['quoted', 'draft', 'quoted'])
  expect(quoted.jobs[1].error).toContain('sfx')
  expect(plans).toEqual([[tts.remote!.nodeId, 'tts', '听。\n到家了。', '低语'], [music.remote!.nodeId, 'music', music.input.prompt, '15']])
  expect(submissions).toEqual([])
  const approved = { ids: [tts.id, music.id, music.id] }
  expect((await run('generate.confirm', approved)).jobs.map(j => j.status)).toEqual(['submitted', 'draft', 'unknown'])
  await run('generate.status', { ids: [tts.id] })
  const partial = await run('generate.attach', { id: tts.id, path: speech })
  expect(partial.jobs.map(j => j.status)).toEqual(['done', 'draft', 'unknown'])
  const spoken = partial.assets.at(-1)!
  await run('timeline.edit', { sequenceId, edits: [select(fx.id, effect.id), select(bed.id, scratch.id)] })
  const checkpoint = await run('save')
  workspace = start()
  expect(await run('open')).toEqual(checkpoint)
  await run('generate.confirm', approved)
  await run('generate.status', { ids })
  const attached = await run('generate.attach', { id: music.id, path: score })
  const scoreTake = attached.assets.at(-1)!
  expect(attached.sequences[0].tracks[4]).toMatchObject({ selectedId: scratch.id, versions: [scratch.id, scoreTake.id] })
  await run('timeline.edit', { sequenceId, edits: [select(bed.id, scoreTake.id)] })
  const saved = await run('save')
  workspace = start()
  const restored = await run('open')
  expect(restored).toEqual(saved)
  expect(restored.sequences[0].tracks).toEqual([picture, original,
    { ...voice, versions: [spoken.id], selectedId: spoken.id, preview: false },
    { ...fx, versions: [effect.id], selectedId: effect.id, preview: false },
    { ...bed, versions: [scratch.id, scoreTake.id], selectedId: scoreTake.id, preview: false }])
  expect(restored.assets.map(a => a.jobId)).toEqual([undefined, undefined, undefined, tts.id, music.id])
  expect(restored.jobs[1]).toEqual(quoted.jobs[1])
  expect(restored.jobs[1].outputId).toBeUndefined()
  for (const [job, asset] of [[tts, spoken], [music, scoreTake]] as const) {
    expect(restored.jobs.find(j => j.id === job.id)).toMatchObject({ status: 'done', outputId: asset.id,
      remote: { ...job.remote, resourceId: `audio-${job.remote!.submitId}`, delivery: 'manual' } })
  }
  const file = join(root, '成片.mp4')
  await run('render', { file, sequenceId })
  await inspect(file)
  expect(submissions).toEqual([tts, music].map(j => [j.remote!.nodeId, j.remote!.submitId]))
  expect(queries).toEqual([tts.remote!.submitId, music.remote!.submitId])
})
