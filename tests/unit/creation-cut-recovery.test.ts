import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import { CreationWorkspace } from '../../src/main/creation/workspace'
import type { CreationCommand, OpenProject } from '../../src/shared/creation'

const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const local = it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))
const format = { width: 32, height: 16, fps: 30000, fpsDen: 1001, sampleRate: 44100 }
const sample = (n: number) => Math.round(n * format.sampleRate * format.fpsDen / format.fps)
const cmd = (op: string, args: CreationCommand['args']) => ({ op, args })
async function media(...args: string[]) {
  return (await promisify(execFile)(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer' })).stdout
}

async function fixture(start: number) {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-cut-recovery-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const file = join(root, '原片.mov'), movie = join(root, '剪辑.mp4')
  // Two source frames per edit frame. Stream 0 marks the head and split; stream 1 marks the last frame.
  await media('-f', 'lavfi', '-i', 'color=red:s=32x16:r=60000/1001:d=1.001,'
    + "drawbox=w=iw:h=ih:t=fill:c=lime:enable='gte(n,22)',drawbox=w=iw:h=ih:t=fill:c=blue:enable='gte(n,58)'",
    '-f', 'lavfi', '-i', `sine=f=440:r=44100:d=1.001,aeval='val(0)*(lt(n,${sample(1)})+between(n,${sample(11)},${sample(12) - 1}))',pan=stereo|c0=c0|c1=0*c0`,
    '-f', 'lavfi', '-i', `sine=f=880:r=44100:d=1.001,aeval='val(0)*gte(n,${sample(29)})',pan=stereo|c0=0*c0|c1=c0`,
    '-map', '0:v', '-map', '1:a', '-map', '2:a', '-c:v', 'libx264', '-c:a', 'pcm_s16le', file)
  const workspace = new CreationWorkspace(join(root, 'profile'), join(root, 'sdk'))
  const sequenceId = 'cut'
  let target: { projectId: string; revision: number } | undefined
  async function run(op: string, args: CreationCommand['args'] = {}) {
    const { project } = await workspace.run(cmd(op, { ...target, ...args }), () => {}) as OpenProject
    target = { projectId: project.id, revision: project.revision }
    return project
  }
  const edit = (...edits: CreationCommand[]) => run('timeline.edit', { sequenceId, edits })
  await run('create', { directory: root, name: '剪辑' })
  const [asset] = (await run('assets.import', { paths: [file] })).assets
  expect(asset).toMatchObject({ kind: 'video', fps: 60000 / 1001, audioStreams: 2 })
  await run('sequences.save', { sequence: { id: sequenceId, ...format, tracks: [] } })
  const before = await edit(cmd('track.add', { id: 'v', kind: 'video' }), cmd('track.add', { id: 'upper', kind: 'video' }),
    cmd('clip.add', { id: 'take', trackId: 'v', assetId: asset.id, start }))
  const [picture, , second] = before.sequences[0].tracks
  expect(picture.clips[0].duration).toBe(30)
  async function render() {
    await run('render', { sequenceId, file: movie })
    const rgb = await media('-i', movie, '-map', '0:v', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
    const stride = format.width * format.height * 3
    return Array.from({ length: rgb.length / stride }, (_, i) =>
      'RGB'[rgb.subarray(i * stride, i * stride + 3).findIndex(v => v > 220)] ?? '-').join('')
  }
  return { before, second, run, edit, render, movie, sequenceId }
}

local('双原声切分后跨轨裁首尾，拉回完整源区间，跨轨复制与单流移位整组撤销', async () => {
  const { second, run, edit, render, movie } = await fixture(3)
  const split = await edit(cmd('clip.split', { trackId: second.id, id: second.clips[0].id, at: 14 }))
  const [v, a, b] = split.sequences[0].tracks
  const [left, right] = v.clips
  expect(left.link).not.toBe(right.link)
  for (const t of [v, a, b]) expect(t.clips).toMatchObject([
    { start: 3, duration: 11, offset: 0, link: left.link }, { start: 14, duration: 19, offset: 11, link: right.link }
  ])
  const sound = { trackId: b.id, id: b.clips[1].id }
  const upper = { trackId: 'upper', id: right.id }
  const short = await edit(cmd('clip.trim', { ...sound, start: 17 }),
    cmd('clips.move', { trackId: 'upper', ids: [right.id, a.clips[1].id, sound.id], delta: 14 }),
    cmd('clip.trim', { ...upper, duration: 14 }))
  const tracks = short.sequences[0].tracks
  expect(tracks[0].clips).toEqual([left])
  for (const t of tracks.slice(1)) expect(t.clips.at(-1)).toMatchObject({ start: 31, duration: 14, offset: 14, link: right.link })
  const recovered = await edit(cmd('clip.trim', { ...upper, start: 17 }), cmd('clip.trim', { ...sound, duration: 30 }))
  for (const t of recovered.sequences[0].tracks.slice(1)) {
    expect(t.clips.at(-1)).toMatchObject({ start: 17, duration: 30, offset: 0, link: right.link })
  }
  await expect(edit(cmd('clip.trim', { ...sound, start: 16 }))).rejects.toThrow('源入点')
  await expect(edit(cmd('clip.trim', { ...upper, duration: 31 }))).rejects.toThrow('可用源范围 0–29 帧，当前需要到第 30 帧')
  const result = await edit(cmd('clips.copy', { ids: [left.id, right.id, sound.id], trackId: 'v', delta: 48 }),
    cmd('clip.unlink', sound), cmd('track.add', { id: 'dub', kind: 'audio' }),
    cmd('clips.move', { ids: [sound.id], trackId: 'dub', delta: 1 }))
  expect(result.revision).toBe(recovered.revision + 1)
  const [main, one, two, top, dub] = result.sequences[0].tracks
  expect([top.clips[0], one.clips[1], dub.clips[0]].map(c => c.link)).toEqual([undefined, undefined, undefined])
  expect(dub.clips).toMatchObject([{ id: sound.id, stream: 1, start: 18, duration: 30, offset: 0 }])
  const copies = main.clips.slice(1)
  expect(new Set([left.link, right.link, ...copies.map(c => c.link)]).size).toBe(4)
  for (const t of [main, one, two]) expect(t.clips.slice(-2)).toMatchObject([
    { start: 51, duration: 11, offset: 0, link: copies[0].link }, { start: 65, duration: 30, offset: 0, link: copies[1].link }
  ])
  expect((await run('undo')).sequences).toEqual(recovered.sequences)
  await expect(edit(cmd('track.set', { trackId: a.id, locked: true }), cmd('clip.unlink', upper))).rejects.toThrow('解锁')
  expect((await run('redo')).sequences).toEqual(result.sequences)
  const block = 'R'.repeat(11) + '---' + 'R'.repeat(11) + 'G'.repeat(18) + 'B'
  expect(await render()).toBe(`---${block}----${block}`)
  const pcm = await media('-i', movie, '-map', '0:a', '-f', 's16le', '-')
  const pulses = (ch: number) => Array.from({ length: 95 }, (_, n) => n).filter(n => {
    const mid = sample(n + 0.5)
    for (let i = mid - 200; i < mid + 200; i++) if (Math.abs(pcm.readInt16LE(4 * i + 2 * ch)) > 2000) return true
    return false
  })
  expect(pulses(0)).toEqual([3, 17, 28, 51, 65, 76])
  expect(pulses(1)).toEqual([47, 94])
})

local('仅有的音画组跨轨移到零帧后，移空的画面轨不延长成片', async () => {
  const { edit, render } = await fixture(37)
  await edit(cmd('clips.move', { trackId: 'upper', ids: ['take'], delta: -37 }))
  expect(await render()).toHaveLength(30)
})

local('锁定第二路原声后，旧修订的跨轨移动也应整组拒绝', async () => {
  const { before, second, run, edit, sequenceId } = await fixture(3)
  const locked = await edit(cmd('track.set', { trackId: second.id, locked: true }))
  const move = cmd('clips.move', { trackId: 'upper', ids: ['take'], delta: 1 })
  await expect(edit(move)).rejects.toThrow('解锁')
  await expect(run('timeline.edit', { sequenceId, revision: before.revision, edits: [move] })).rejects.toThrow(/解锁|冲突/)
  const sequence = structuredClone(locked.sequences[0])
  sequence.tracks[2].clips[0].volume = 0.4
  await expect(run('sequences.save', { sequence })).rejects.toThrow('解锁')
  expect(await run('open')).toEqual(locked)
  const muted = await edit(cmd('track.set', { trackId: second.id, muted: true }))
  expect(muted.sequences[0].tracks[2]).toMatchObject({ locked: true, muted: true })
})
