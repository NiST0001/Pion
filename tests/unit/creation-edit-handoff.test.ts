import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { duplexPair } from 'node:stream'
import { promisify } from 'node:util'
import type { ExtensionToolContext } from '@earendil-works/pi-coding-agent'
import { expect, it, onTestFinished, vi } from 'vitest'
import { createCreationDomain } from '../../src/host/native/business/creation'
import { createCreationPeople } from '../../src/host/native/business/creation-people'
import { createNativeBusinessService } from '../../src/host/native/business/registry'
import { attachPolicyOwnerPipe, connectPermissionRuntimeChannel } from '../../src/host/policy-pipe'
import { createCreationTool } from '../../src/main/agent/creation-tool'
import { compileTrack } from '../../src/main/creation/storyboard'
import { permissionExecutionCategories, ToolPermissionStore } from '../../src/main/tool-permissions'
import type { CREATION_TOOL_OPERATIONS } from '../../src/shared/capabilities'
import type { CreationActor, CreationCommand, CreationProject, OpenProject } from '../../src/shared/creation'
import type { CreationProjectChange, CreationRenderProgress } from '../../src/shared/desktop-protocol/agent'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const format = { width: 64, height: 32, fps: 10, fpsDen: 1, sampleRate: 48000 }
type Cut = Pick<CreationProject, 'id' | 'revision' | 'sequences' | 'assets' | 'jobs'>
const target = ({ id, revision }: Cut) => ({ projectId: id, revision })

async function editor(cwd: string) {
  const userData = join(cwd, 'profile'), agentDir = join(cwd, 'sdk')
  const sources = {
    session: { cwd, sessionPath: join(agentDir, 'chat.jsonl'), sessionId: 'chat' },
    bot: { cwd, sessionPath: join(agentDir, 'bot.jsonl'), sessionId: 'bot-chat' }
  }
  const directory = createCreationPeople({
    destinations: async () => [{ cwd, title: '片场' }],
    sessions: async () => [{ path: sources.session.sessionPath, id: 'chat', preview: '剪辑' }],
    bots: { list: async () => [{ botId: 'director', name: '导演', status: 'active', mode: 'direct' }],
      botIdForSession: path => path === sources.bot.sessionPath ? 'director' : undefined }
  })
  const changes: CreationProjectChange[] = [], progress: CreationRenderProgress[] = []
  const domain = createCreationDomain({ userData, agentDir, ...directory, changed() {},
    committed: change => changes.push(change), progress: event => progress.push(event) })
  const service = createNativeBusinessService({ domains: [domain], ownerId: 1, assertCurrent() {}, assertTarget() {} })
  const store = new ToolPermissionStore(() => userData)
  onTestFinished(async () => { await service.shutdown(); await store.shutdown() })
  let ticket = 100
  async function send<T = OpenProject>(operation: string, args: CreationCommand['args'] = {}) {
    const { payload } = await service.request(JSON.stringify({ domain: 'creation', target: null, operation, args, intentRevision: ++ticket }))
    const { error } = payload as { error?: string }
    if (error) throw new Error(`${operation}: ${error}`)
    return payload as T
  }
  async function connect(kind: CreationActor['kind']) {
    const [server, client] = duplexPair()
    const owner = attachPolicyOwnerPipe(server, { cwd, store, assertCurrent() {}, questions: async () => ({ timeoutMinutes: null }),
      authorize: async () => () => {}, creation: { enabled: domain.enabled, call: command => domain.call(sources[kind], command) } })
    const { channel, ready } = connectPermissionRuntimeChannel(client)
    onTestFinished(async () => { await channel.shutdown(); await owner.confirmProcessExit(); client.destroy() })
    await Promise.all([owner.ready, ready])
    const tool = createCreationTool(channel.creation!.call)
    let serial = 0
    return async (op: typeof CREATION_TOOL_OPERATIONS[number], args: CreationCommand['args']) => {
      const id = `${kind}-${++serial}`, input = { op, args }
      const { leaseId } = await channel.beginExecution({ cwd, toolCallId: id, toolName: tool.name,
        categories: permissionExecutionCategories(tool.name, input, cwd) })
      try {
        const { content } = await tool.execute(id, input, undefined, undefined, {} as ExtensionToolContext)
        if (content[0].type !== 'text') throw new Error('缺少工程快照')
        return JSON.parse(content[0].text) as Cut
      } finally { await channel.endExecution(leaseId) }
    }
  }
  const [session, bot] = await Promise.all([connect('session'), connect('bot')])
  return { send, session, bot, changes, progress, get ticket() { return ticket } }
}

async function media(...args: string[]) {
  return (await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer', env: { LC_ALL: 'C' } })).stdout
}
const rgb = (file: string) => media('-i', file, '-map', '0:v', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('会话、智能体和人工接力剪辑：源帧 9、时间线第 7 帧、分镜和台词第 4 帧同一拍', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-edit-handoff-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const host = await editor(root), { send, session, bot, changes, progress } = host
  const source = join(root, '同期声.mkv')
  await media('-f', 'lavfi', '-i', "color=red:s=64x32:r=10:d=1.6,drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(n,9)'",
    '-f', 'lavfi', '-i', "sine=f=440:r=48000:d=1.6,aeval='val(0)*gte(n,43200)',pan=stereo|c0=c0|c1=c0",
    '-c:v', 'ffv1', '-c:a', 'pcm_s16le', source)
  const { project } = await send('create', { directory: root, name: '车站' })
  const projectId = project.id, sequenceId = 'arrival'
  await expect(bot('open', { projectId })).rejects.toThrow('授权')
  const { people } = await send<{ people: CreationActor[] }>('people')
  await send('grants.set', { ...target(project), grants: people })
  const { project: imported } = await send('assets.import', { ...target(project), paths: [source] })
  const assetId = imported.assets[0].id
  const sessionName = '会话 · 片场 · 剪辑', botName = '智能体 · 导演'
  async function compare(cut: Cut, origin: string, action = 'edit') {
    const [view, chat, agent] = await Promise.all([send('open', { projectId }), session('open', { projectId }), bot('open', { projectId })])
    expect(chat).toEqual(agent)
    expect(chat).toMatchObject({ id: projectId, revision: cut.revision, canRedo: action === 'undo' })
    expect(chat.sequences).toEqual(cut.sequences)
    expect(view.project.sequences).toEqual(cut.sequences)
    expect(view).toMatchObject({ project: { id: projectId, revision: cut.revision }, lastEdit: { origin, action, revision: cut.revision } })
    return view
  }

  const rough = await session('sequences.save', { ...target(imported), sequence: { ...format, id: sequenceId, name: '进站', tracks: [
    { id: 'picture', kind: 'video', clips: [{ id: 'take', assetId, start: 0, duration: 12, offset: 1 }] },
    { id: 'board', kind: 'aiVideo', start: 3, duration: 8, hidden: true },
    { id: 'lines', kind: 'aiAudio', start: 3, duration: 8, mode: 'tts' }
  ] } })
  await compare(rough, sessionName)
  const sound = rough.sequences[0].tracks[1]
  const timed = await bot('timeline.edit', { ...target(rough), sequenceId, edits: [
    { op: 'clip.trim', args: { trackId: sound.id, id: sound.clips[0].id, start: 2, duration: 9 } },
    { op: 'shot.set', args: { trackId: 'board', start: 4, prompt: '车门打开' } },
    { op: 'cue.set', args: { trackId: 'lines', id: 'call', at: 4, duration: 3, text: '请上车。', voice: '广播' } }
  ] })
  await compare(timed, botName)
  const { project: aligned } = await send('timeline.edit', { ...target(timed), sequenceId, edits: [
    { op: 'clip.slip', args: { trackId: 'picture', clipId: 'take', delta: 1 } },
    { op: 'shot.set', args: { trackId: 'board', start: 0, prompt: '等车' } }
  ] })
  await compare(aligned, 'window')
  const sequence = structuredClone(aligned.sequences[0])
  const [picture, audio] = sequence.tracks
  const range = { assetId, start: 2, duration: 9, offset: 4, link: sound.clips[0].link }
  expect(range.link).toBeTruthy()
  expect(picture.clips).toMatchObject([range])
  expect(audio.clips).toMatchObject([{ ...range, stream: 0 }])

  const clip = picture.clips[0]
  clip.grade = { gain: 0.5 }
  clip.animation = { opacity: [{ at: 4, value: 0.5 }, { at: 8, value: 1 }] }
  audio.clips[0].animation = { volume: [{ at: 9, value: 1, ease: 'hold' }, { at: 11, value: 0.25 }] }
  const finished = await session('batch', { ...target(aligned), edits: [
    { op: 'sequences.save', args: { sequence } },
    { op: 'timeline.edit', args: { sequenceId, edits: [{ op: 'cue.set', args: { trackId: 'lines', id: 'call', fields: { 语速: '慢' } } }] } }
  ] })
  expect(finished.revision).toBe(aligned.revision + 1)
  const back = await bot('undo', target(finished))
  expect(back.sequences).toEqual(aligned.sequences)
  await compare(back, sessionName, 'undo')
  const { project: restored } = await send('redo', target(back))
  expect(restored.sequences).toEqual(finished.sequences)
  await compare(restored, sessionName, 'redo')

  const captured = await bot('frames.capture', { ...target(restored), sequenceId, trackId: 'board', frame: 7 })
  const view = await compare(captured, botName)
  const still = captured.assets.at(-1)!
  expect(still).toMatchObject({ kind: 'image', width: format.width, height: format.height })
  expect(captured.sequences[0].tracks[2].frames).toMatchObject([{ at: 4, assetId: still.id }])
  const board = compileTrack(view.project, sequenceId, 'board')
  expect(board.assetIds).toEqual([still.id])
  expect(board.prompt).toContain('镜头 2 [0.4s–0.8s]：车门打开')
  expect(compileTrack(view.project, sequenceId, 'lines')).toMatchObject({ mode: 'tts', voice: '广播', prompt: '请上车。',
    cueSheet: expect.stringContaining('台词 [0.4s–0.7s]：请上车。；语速：慢') })
  expect(view.project.jobs).toEqual([])

  // Tool exports own no window ticket. Only the window's export drives its progress display.
  const render = { ...target(captured), sequenceId }
  const excerpt = join(root, '单帧.mp4'), file = join(root, '成片.mp4')
  await session('render', { ...render, file: excerpt, start: 7, end: 8 })
  expect(progress).toEqual([])
  await send('render', { ...render, file })
  const total = 11, ticket = host.ticket
  expect(progress[0]).toEqual({ ticket, frame: 0, total })
  expect(progress.at(-1)).toEqual({ ticket, frame: total, total })
  progress.forEach(({ frame }, i) => {
    expect(progress[i]).toEqual({ ticket, frame, total })
    if (i) expect(frame).toBeGreaterThan(progress[i - 1].frame)
  })
  expect(changes).toEqual([rough, timed, finished, back, captured].map(target))
  const movie = await rgb(file), bytes = format.width * format.height * 3
  expect(movie.length).toBe(total * bytes)
  const pixel = (data: Buffer, frame = 0) => [...data.subarray(frame * bytes, frame * bytes + 3)]
  for (const [frame, red] of [0, 0, 64, 80, 95, 111, 127, 0, 0, 0, 0].entries()) {
    const [r, , b] = pixel(movie, frame)
    expect(Math.abs(r - red)).toBeLessThan(8)
    expect(Math.abs(b - (frame >= 7 ? 127 : 0))).toBeLessThan(8)
  }
  for (const path of [excerpt, join(dirname(view.entry.file), still.path)]) {
    const image = await rgb(path)
    expect(image.length).toBe(bytes)
    pixel(image).forEach((v, i) => expect(Math.abs(v - pixel(movie, 7)[i])).toBeLessThan(8))
  }
  const pcm = await media('-i', file, '-map', '0:a', '-ar', '8000', '-ac', '1', '-f', 's16le', '-')
  const peak = (frame: number) => Math.max(...Array.from({ length: 400 }, (_, i) => Math.abs(pcm.readInt16LE((frame * 800 + 200 + i) * 2))))
  expect(peak(6)).toBeLessThan(100)
  expect(peak(7)).toBeGreaterThan(3000)
  expect(peak(9) / peak(8)).toBeCloseTo(0.25, 1)
})

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('智能体排三镜六帧及三条音轨，人工改第二镜，会话接续微调并提交同一版草案', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-story-handoff-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const { send, session, bot } = await editor(root)
  const sequenceId = 'bridge'
  const { project } = await send('create', { directory: root, name: '雨停了' })
  const { people } = await send<{ people: CreationActor[] }>('people')
  await send('grants.set', { ...target(project), grants: people })
  const times = [0, 40, 60, 80, 100, 140]
  await media('-f', 'lavfi', '-i', 'testsrc2=s=64x32:r=10', '-frames:v', '6', join(root, '%d.png'))
  const { project: imported } = await send('assets.import', { ...target(project), paths: times.map((_, i) => join(root, `${i + 1}.png`)) })
  const ids = imported.assets.map(a => a.id)
  const board = await bot('sequences.save', { ...target(imported), sequence: { ...format, id: sequenceId, name: '过桥', tracks: [
    { id: 'video', kind: 'aiVideo', start: 0, duration: 150, shots: [0, 40, 100].map((start, i) =>
      ({ id: `shot${i}`, start, prompt: ['推门', '撑伞', '天晴'][i] })),
      frames: times.map((at, i) => ({ id: `frame${i}`, at, assetId: ids[i], submit: true, prompt: '' })) },
    { id: 'voice', kind: 'aiAudio', mode: 'tts', start: 0, duration: 150,
      cues: [{ id: 'line', at: 60, text: '到了。', voice: '低语' }] },
    { id: 'fx', kind: 'aiAudio', mode: 'sfx', start: 0, duration: 150,
      cues: [{ id: 'step', at: 60, text: '脚步' }, { id: 'wind', at: 80, duration: 20, text: '风声' }] },
    { id: 'bed', kind: 'aiAudio', mode: 'music', start: 0, duration: 150,
      cues: [{ id: 'change', at: 100, text: '弦乐' }] }
  ] } })
  const { project: human } = await send('timeline.edit', { ...target(board), sequenceId, edits: [
    { op: 'shot.set', args: { trackId: 'video', id: 'shot1', prompt: '在桥上回头' } },
    { op: 'frame.set', args: { trackId: 'video', id: 'frame2', at: 62 } },
    { op: 'cue.set', args: { trackId: 'voice', id: 'line', at: 62 } }
  ] })
  const read = await session('open', { projectId: project.id })
  expect(read.sequences).toEqual(human.sequences)
  const tuned = await session('timeline.edit', { ...target(read), sequenceId, edits: [
    { op: 'frame.set', args: { trackId: 'video', id: 'frame3', submit: false, fields: { 运镜: '跟随' } } },
    { op: 'cue.set', args: { trackId: 'fx', id: 'step', at: 62, fields: { 强度: '轻' } } },
    { op: 'cue.set', args: { trackId: 'bed', id: 'change', at: 98 } }
  ] })
  const undone = await bot('undo', target(tuned))
  expect(undone.sequences).toEqual(human.sequences)
  const { project: restored } = await send('redo', target(undone))
  expect(restored.sequences).toEqual(tuned.sequences)
  const inputs = restored.sequences[0].tracks.map(t => ({ trackId: t.id, sequenceId, provider: 'dreamina',
    kind: t.kind === 'aiVideo' ? 'video' : 'audio', prompt: '', assetIds: [] }))
  const review = await session('generate.prepare', { ...target(restored), inputs })
  const [video, voice, fx, bed] = review.jobs.map(j => j.input)
  expect(review.jobs.map(j => j.status)).toEqual(['draft', 'draft', 'draft', 'draft'])
  expect(video.assetIds).toEqual(ids.filter((_, i) => i !== 3))
  expect(video.prompt).toContain('镜头 2 [4s–10s]：在桥上回头')
  expect(video.prompt).toContain('关键帧 [6.2s]：参考图 3')
  expect(video.prompt).toContain('关键帧 [8s]：运镜：跟随')
  expect(voice).toMatchObject({ prompt: '到了。', voice: '低语', cueSheet: expect.stringContaining('台词 [6.2s]') })
  expect(fx.prompt).toContain('音效 [6.2s]：脚步；强度：轻')
  expect(bed.prompt).toContain('音乐 [9.8s]：弦乐')
  expect((await bot('open', { projectId: project.id })).jobs).toEqual(review.jobs)
})
