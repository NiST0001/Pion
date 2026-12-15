import { execFileSync } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rename, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { duplexPair } from 'node:stream'
import type { ExtensionToolContext } from '@earendil-works/pi-coding-agent'
import { expect, it, onTestFinished, vi } from 'vitest'
import { createCreationDomain } from '../../src/host/native/business/creation'
import { createCreationPeople } from '../../src/host/native/business/creation-people'
import { createNativeBusinessService } from '../../src/host/native/business/registry'
import { attachPolicyOwnerPipe, connectPermissionRuntimeChannel } from '../../src/host/policy-pipe'
import { createCreationTool } from '../../src/main/agent/creation-tool'
import type { compareFrames } from '../../src/main/creation/compare'
import { permissionExecutionCategories, ToolPermissionStore } from '../../src/main/tool-permissions'
import { CREATION_BATCH_OPERATIONS, CREATION_TOOL_OPERATIONS } from '../../src/shared/capabilities'
import type { CreationActor, CreationCommand, CreationProject, OpenProject } from '../../src/shared/creation'

const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const format = { width: 64, height: 48, fps: 10, fpsDen: 1, sampleRate: 48000 }
type Cut = Pick<CreationProject, 'id' | 'revision' | 'sequences'>
type Comparison = { comparison: Awaited<ReturnType<typeof compareFrames>> }
const target = ({ id, revision }: Cut) => ({ projectId: id, revision })
const save = (sequence: unknown) => ({ op: 'sequences.save', args: { sequence } })

async function fixture() {
  const cwd = await mkdtemp(join(tmpdir(), 'oneiron-finishing-handoff-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(cwd, { recursive: true, force: true }) })
  const userData = join(cwd, 'profile'), agentDir = join(cwd, 'sdk')
  const sources = {
    session: { cwd, sessionPath: join(agentDir, 'chat.jsonl'), sessionId: 'chat' },
    bot: { cwd, sessionPath: join(agentDir, 'bot.jsonl'), sessionId: 'bot-chat' }
  }
  const directory = createCreationPeople({
    destinations: async () => [{ cwd, title: '片场' }],
    sessions: async () => [{ path: sources.session.sessionPath, id: 'chat', preview: '剪辑' }],
    bots: { list: async () => [{ botId: 'colorist', name: '调色师', status: 'active', mode: 'direct' }],
      botIdForSession: path => path === sources.bot.sessionPath ? 'colorist' : undefined }
  })
  const committed = vi.fn()
  const domain = createCreationDomain({ userData, agentDir, ...directory, committed, changed() {} })
  const service = createNativeBusinessService({ domains: [domain], ownerId: 1, assertCurrent() {}, assertTarget() {} })
  const store = new ToolPermissionStore(() => userData)
  onTestFinished(async () => { await service.shutdown(); await store.shutdown() })
  let ticket = 0
  async function send<T = OpenProject>(operation: string, args: CreationCommand['args'] = {}) {
    const { payload } = await service.request(JSON.stringify({ domain: 'creation', operation, args, target: null, intentRevision: ++ticket }))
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
    return async <T = Cut>(op: typeof CREATION_TOOL_OPERATIONS[number], args: CreationCommand['args']) => {
      const id = `${kind}-${++serial}`, input = { op, args }
      const { leaseId } = await channel.beginExecution({ cwd, toolCallId: id, toolName: tool.name,
        categories: permissionExecutionCategories(tool.name, input, cwd) })
      try {
        const { content } = await tool.execute(id, input, undefined, undefined, {} as ExtensionToolContext)
        if (content[0].type !== 'text') throw new Error('缺少创作结果')
        return JSON.parse(content[0].text) as T
      } finally { await channel.endExecution(leaseId) }
    }
  }
  return { cwd, send, connect, committed, operations: domain.operations }
}

it('录音与实时播放仅登记在窗口，工具与批量编辑均无这两个操作', async () => {
  const { operations } = await fixture()
  for (const op of ['recording.take', 'playback.live']) {
    expect(operations).toContain(op)
    expect(CREATION_TOOL_OPERATIONS).not.toContain(op)
    expect(CREATION_BATCH_OPERATIONS).not.toContain(op)
  }
})

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('代理、精剪、示波、调色、混音与 OTIO 跨两条工具管道交接，导回仍是一个撤销步骤', async () => {
  const { cwd, send, connect, committed } = await fixture()
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const [chat, bot] = await Promise.all([connect('session'), connect('bot')])
  const source = join(cwd, '试片.mkv')
  execFileSync(ffmpeg, ['-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'testsrc2=s=64x48:r=10:d=3',
    '-f', 'lavfi', '-i', 'sine=f=440:r=48000:d=3', '-c:v', 'ffv1', '-c:a', 'pcm_s16le', source], { env: { LC_ALL: 'C' } })
  const { project, entry } = await send('create', { directory: cwd, name: '短片精剪' })
  const projectId = project.id, sequenceId = 'cut', trackId = 'v'
  const { people } = await send<{ people: CreationActor[] }>('people')
  await send('grants.set', { projectId, grants: people })
  const library = await chat<CreationProject>('assets.import', { ...target(project), paths: [source] })
  const asset = library.assets[0]
  const ids = [asset.id]
  const proxy = await bot('proxies.build', { ...target(library), ids })
  expect(proxy).toMatchObject({ proxies: { ...target(library), items: [{ id: asset.id, ready: true, offline: false }] } })
  expect(await send('proxies.list', target(library))).toEqual(proxy)
  await rename(join(dirname(entry.file), asset.path), join(cwd, '迁出.mkv'))
  expect(await chat('proxies.list', target(library))).toMatchObject({ proxies: { items: [{ ready: true, offline: true }] } })
  const online = await bot('proxies.relink', { ...target(library), links: [{ id: asset.id, path: join(cwd, '迁出.mkv') }] })
  expect(online).toMatchObject({ proxies: { items: [{ id: asset.id, offline: false }] } })
  await chat('proxies.clear', { ...target(online), ids })

  const clips = ['a', 'b', 'c'].map((id, i) => ({ id, assetId: asset.id, start: 6 * i, offset: 6 * i, duration: 6 }))
  const { project: rough } = await send('sequences.save', { ...target(online),
    sequence: { id: sequenceId, name: '剪辑', ...format, tracks: [{ id: trackId, kind: 'video', clips }] } })
  const edits = ['roll', 'slip', 'slide', 'ripple'].map((tool, i) => ({
    op: 'clip.' + tool, args: { trackId, clipId: i ? 'b' : 'a', delta: 1 }
  }))
  const trimmed = await chat('timeline.edit', { ...target(rough), sequenceId, edits })
  const [cut] = (await bot('open', { projectId })).sequences
  const middle = cut.tracks[0].clips[1]
  expect(middle).toMatchObject({ start: 8, offset: 8, duration: 6 })
  const sound = cut.tracks.flatMap(t => t.kind === 'audio' ? t.clips : []).find(c => c.link === middle.link)!
  expect(sound).toMatchObject({ start: 8, offset: 8, duration: 6 })
  const visual = {
    speed: -1, speedKeys: [{ at: 3, speed: 0.5 }], transition: { kind: 'pushLeft', duration: 2 },
    animation: { scale: [{ at: 8, value: 0.75, ease: 'smooth' }, { at: 13, value: 1 }],
      rotation: [{ at: 8, value: -5 }, { at: 13, value: 5 }] },
    mask: { shape: 'ellipse', x: 0, y: 0, width: 1, height: 1, feather: 0.05 },
    grade: { curve: '0/0 0.5/0.6 1/1', shadows: [0, 0, 0.1] }
  }
  const mix = { pan: 0.25, bass: 1, treble: -1, denoise: true,
    animation: { volume: [{ at: 8, value: 0.4 }, { at: 13, value: 1 }] } }
  Object.assign(middle, visual)
  Object.assign(sound, mix)
  cut.bus = { volume: 0.8, limit: 0.9 }
  const graded = await bot('sequences.save', { ...target(trimmed), sequence: cut })
  const view = await send('open', { projectId })
  expect(view).toMatchObject({ lastEdit: { origin: '智能体 · 调色师', revision: graded.revision } })
  expect(view.project.sequences).toEqual(graded.sequences)
  const current = { ...target(graded), sequenceId }
  const measure = { ...current, frame: 11, scopes: true }
  const analysis = await chat('frames.analyze', measure)
  expect(analysis).toMatchObject({ analysisFrames: { ...current, frame: 11, scopes: { waveform: { columns: 64 } } } })
  expect(await send('frames.analyze', measure)).toEqual(analysis)
  const levels = await bot('mix.analyze', current)
  expect(levels).toMatchObject({ analysis: { ...current, integratedLufs: expect.any(Number) } })
  expect(await send('mix.analyze', current)).toEqual(levels)
  const args = { ...current, file: join(cwd, '交接.otio') }
  expect(await chat('exchange.export', args)).toMatchObject({ notice: expect.stringContaining('入场转场') })
  const result = await bot('exchange.import', args)
  const copy = result.sequences.at(-1)!
  expect(copy.bus).toEqual(cut.bus)
  expect(copy.tracks[0].clips[1]).toMatchObject(visual)
  expect(copy.tracks.slice(1).flatMap(t => t.clips).find(c => c.start === 8)).toMatchObject({ ...mix, speed: -1 })
  const undone = await send('undo', target(result))
  expect(undone.project.sequences).toEqual(graded.sequences)
  const redone = await chat('redo', target(undone.project))
  expect(redone.sequences).toEqual(result.sequences)
  expect(committed.mock.calls).toEqual([library, online, trimmed, graded, result, redone].map(c => [target(c)]))
})

it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))('会话做动画，智能体成组调色和切换机位，人工撤销、加字幕后按同一修订逐帧对比', async () => {
  const { cwd, send, connect, committed } = await fixture()
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const [session, bot] = await Promise.all([connect('session'), connect('bot')])
  const media = (...args: string[]) => execFileSync(ffmpeg, ['-nostdin', '-v', 'error', ...args], { cwd, env: { LC_ALL: 'C' } })
  const source = join(cwd, '闪光.mkv')
  media('-f', 'lavfi', '-i', "color=red:s=64x48:r=10:d=1.2,drawbox=w=iw:h=ih:c=white:t=fill:enable='eq(n,5)'", '-c:v', 'ffv1', source)
  const { project } = await send('create', { directory: cwd, name: '谢幕' })
  const projectId = project.id, sequenceId = 'master', compositionId = 'stage'
  const { people } = await send<{ people: CreationActor[] }>('people')
  await send('grants.set', { projectId, grants: people })
  const { project: imported } = await send('assets.import', { ...target(project), paths: [source] })
  const opacity = [{ at: 2, value: 0.5, ease: 'smooth' }, { at: 8, value: 1 }]
  const clip = { id: 'take', assetId: imported.assets[0].id, start: 0, duration: 10, offset: 0 }
  const angles = [{ id: 'A', sequenceId: 'wide', offset: 1 }, { id: 'B', sequenceId: 'close', offset: 0 }]
  const rough = await session('batch', { ...target(imported), edits: [
    save({ ...format, id: 'wide', name: '全景', tracks: [{ id: 'v', kind: 'video', clips: [{ ...clip, offset: 1, animation: { opacity } }] }] }),
    save({ ...format, id: 'close', name: '近景', tracks: [{ id: 'v', kind: 'video', clips: [clip] }] }),
    save({ ...format, id: sequenceId, name: '正片', tracks: [], compositions: [{ id: compositionId, name: '舞台', start: 2, duration: 8, angles, cuts: [] }] })
  ] })
  const draft = await bot('open', { projectId })
  expect(draft.sequences).toEqual(rough.sequences)
  const [wide, , master] = draft.sequences
  const grade = { gain: 0.5 }, cuts = [{ at: 3, angleId: 'B' }]
  const effects = [{ kind: 'brightness' as const, value: 0, keys: [{ at: 2, value: -0.1 }, { at: 8, value: 0.3 }] }]
  Object.assign(wide.tracks[0].clips[0], { grade, effects })
  master.compositions![0].cuts = cuts
  const graded = await bot('batch', { ...target(draft), edits: [save(wide), save(master)] })
  expect(graded.revision).toBe(rough.revision + 1)
  const view = await send('open', { projectId })
  expect(view).toMatchObject({ lastEdit: { origin: '智能体 · 调色师', action: 'edit', revision: graded.revision } })
  expect(view.project.sequences[0].tracks[0].clips[0]).toMatchObject({ animation: { opacity }, grade, effects })
  expect(view.project.sequences[2].compositions).toMatchObject([{ angles, cuts }])
  const back = await send('undo', target(view.project))
  expect(back.project.sequences).toEqual(rough.sequences)
  expect(await bot('open', { projectId })).toMatchObject({ canRedo: true, sequences: rough.sequences })
  const restored = await session('redo', target(back.project))
  expect(restored.sequences).toEqual(graded.sequences)

  const captions = [{ id: 'line', start: 5, duration: 3, text: '再见，舞台', color: '#FFCC88', size: 14 }]
  const { project: final } = await send('sequences.save', { ...target(restored), sequence: { ...restored.sequences[2], captions } })
  const [chat, agent] = await Promise.all([session('open', { projectId }), bot('open', { projectId })])
  expect(chat).toEqual(agent)
  expect(chat).toMatchObject({ id: projectId, revision: final.revision, sequences: final.sequences })
  expect(chat.sequences[2].captions).toEqual(captions)
  const file = join(cwd, '谢幕.vtt')
  await bot('captions.export', { ...target(agent), sequenceId, file })
  expect(await readFile(file, 'utf8')).toBe('WEBVTT\n\n00:00:00.500 --> 00:00:00.800\n再见，舞台\n')

  const frame = { sequenceId, compositionId, frame: 5 }, request = { ...target(chat), ...frame }
  await expect(session('compare', { ...target(restored), ...frame })).rejects.toThrow('版本已更新')
  const report = await session<Comparison>('compare', request)
  expect(report).toEqual({ comparison: { ...request, items: [
    { id: 'A', name: '全景', file: expect.stringMatching(/\.png$/) }, { id: 'B', name: '近景', file: expect.stringMatching(/\.png$/) }
  ] } })
  expect(await send<Comparison>('compare', request)).toEqual(report)
  const [a, b] = report.comparison.items.map(item => media('-i', item.file!, '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-'))
  for (const image of [a, b]) expect(image).toHaveLength(format.width * format.height * 3)
  // A 命中源帧 5（5 − 2 + 1 + 1），白帧经半增益、+0.1 亮度和 75% 不透明度；B 命中红色源帧 3。
  for (const channel of a.subarray(0, 3)) expect(Math.abs(channel - 118)).toBeLessThan(6)
  expect(b[0]).toBeGreaterThan(245)
  expect(Math.max(b[1], b[2])).toBeLessThan(8)

  await send('grants.set', { projectId, grants: people.filter(person => person.kind === 'session') })
  await expect(bot('compare', request)).rejects.toThrow('授权')
  await expect(bot('undo', target(agent))).rejects.toThrow('授权')
  expect(await session('open', { projectId })).toEqual(chat)
  await send('grants.set', { projectId, grants: [] })
  await expect(session('open', { projectId })).rejects.toThrow('授权')
  await expect(session('sequences.save', { ...target(chat), sequence: master })).rejects.toThrow('授权')
  expect((await send('open', { projectId })).project).toEqual(final)
  expect(committed.mock.calls).toEqual([rough, graded, restored].map(cut => [target(cut)]))
})
