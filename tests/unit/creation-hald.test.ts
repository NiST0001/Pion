import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, onTestFinished, vi } from 'vitest'
import { applyAssetEdit, importAssets, transferAssets } from '../../src/main/creation/assets'
import { hoverMovie } from '../../src/main/creation/media'
import { CreationProjects } from '../../src/main/creation/projects'
import { renderPlayback, renderPreview, renderSequence } from '../../src/main/creation/render'
import type { Clip, Sequence } from '../../src/shared/creation'

const exec = promisify(execFile)
const ffmpeg = '/usr/bin/ffmpeg', ffprobe = '/usr/bin/ffprobe'
const local = it.runIf(existsSync(ffmpeg) && existsSync(ffprobe))
const width = 64, height = 32, bytes = width * height * 3
const media = (...args: string[]) => exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { encoding: 'buffer' })
const rgb = async (file: string) => (await media('-i', file, '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')).stdout
function pixel(data: Buffer, frame = 0, x = 8) {
  const i = frame * bytes + (8 * width + x) * 3
  return [...data.subarray(i, i + 3)]
}

async function setup(kind: 'image' | 'video') {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-hald-'))
  onTestFinished(async () => { vi.unstubAllEnvs(); await rm(root, { recursive: true, force: true }) })
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  vi.stubEnv('PION_CREATION_FFPROBE', ffprobe)
  const projects = new CreationProjects(join(root, 'profile'))
  const open = await projects.create(root, '源')
  const path = join(root, kind === 'image' ? 'source.png' : 'source.mkv'), swap = join(root, '红绿互换.PNG')
  await media('-f', 'lavfi', '-i', 'haldclutsrc=level=2,colorchannelmixer=rr=0:rg=1:gr=1:gg=0', '-frames:v', '1', swap)
  const color = `color=red@0.5:s=${width}x${height}:r=24000/1001:d=0.5`
  if (kind === 'image') await media('-f', 'lavfi', '-i', `${color},format=rgba`, '-frames:v', '1', path)
  else await media('-f', 'lavfi', '-i', `${color},drawbox=w=iw:h=ih:t=fill:c=lime:enable='gte(n,3)'`, '-c:v', 'ffv1', path)
  const [source, table] = await importAssets(open, [path, swap])
  const clip: Clip = { id: 'c', assetId: source.id, start: 2, duration: 6, offset: 0, grade: { lutId: table.id } }
  const seq: Sequence = { id: 's', name: '', width, height, updatedAt: 1, fps: 24000, fpsDen: 1001, sampleRate: 48000,
    tracks: [{ id: 'v', name: '', kind, start: 2, duration: 6, clips: [clip] }] }
  open.project.sequences.push(seq)
  return { open, projects, root, seq, clip, table, swap }
}

local('Hald 使用原图、保留透明度和蒙版；重连更新监视器与悬停，旁路跳过离线表', async () => {
  const { open, root, seq, clip, table } = await setup('image')
  clip.mask = { shape: 'box', x: 0, y: 0, width: 0.5, height: 1 }
  const still = () => renderPreview(open, seq.id, 4)
  const preview = await still(), hover = await hoverMovie(open, seq)
  expect(hover).toBeTruthy()
  const colors = await rgb(preview)
  expect(pixel(colors)).toEqual([0, 127, 0])
  expect(pixel(colors, 0, 48)).toEqual([0, 0, 0])
  expect(await still()).toBe(preview)
  expect(await hoverMovie(open, seq)).toBe(hover)
  const path = join(root, 'identity.png')
  await media('-f', 'lavfi', '-i', 'haldclutsrc=level=3', '-frames:v', '1', path)
  await applyAssetEdit(open, 'assets.relink', { id: table.id, path })
  expect(await hoverMovie(open, seq)).not.toBe(hover)
  expect(pixel(await rgb(await still()))).toEqual([127, 0, 0])
  clip.grade = { lutId: clip.assetId }
  await expect(still()).rejects.toThrow('Hald CLUT')
  await rm(join(dirname(open.entry.file), open.project.assets[1].path))
  clip.grade = { lutId: table.id, enabled: false }
  expect(pixel(await rgb(await still()))).toEqual([127, 0, 0])
  expect(await hoverMovie(open, seq)).toBeTruthy()
})

local('变速、效果曲线和 LUT 共用片段时钟，预览、播放和区间导出保持同帧', async () => {
  const { open, root, seq, clip } = await setup('video')
  clip.speed = 2
  clip.speedKeys = [{ at: 3, speed: -2 }]
  clip.effects = [{ kind: 'brightness', value: 0, keys: [{ at: 0, value: 0 }, { at: 5, value: -0.2 }] }]
  const output = join(root, 'cut.mp4')
  await renderSequence(open, seq.id, output, { start: 3, end: 8 })
  const cut = await rgb(output), playback = await rgb((await renderPlayback(open, seq.id)).file)
  const hues = (data: Buffer) => Array.from({ length: data.length / bytes }, (_, i) => pixel(data, i).findIndex(n => n > 150))
  expect(hues(playback)).toEqual([-1, -1, 1, 1, 0, 0, 0, 1])
  expect(hues(cut)).toEqual(hues(playback).slice(3))
  expect(pixel(cut, 0)[1] - pixel(cut, 4)[1]).toBeGreaterThan(25)
  expect(Math.abs(pixel(await rgb(await renderPreview(open, seq.id, 7)))[1] - pixel(cut, 4)[1])).toBeLessThan(8)
})

local('生成原件替换和跨工程复制同步改写调色表引用，含旁路片段', async () => {
  const { open, projects, root, seq, clip, table, swap } = await setup('image')
  table.jobId = 'generated'
  seq.tracks[0].clips.push({ ...clip, id: 'second', start: 8, grade: { lutId: table.id, enabled: false } })
  await applyAssetEdit(open, 'assets.relink', { id: table.id, path: swap })
  const replacement = open.project.assets[2]
  expect(replacement.id).not.toBe(table.id)
  expect(seq.tracks[0].clips.every(c => c.grade?.lutId === replacement.id)).toBe(true)
  const target = await projects.create(root, '新工程')
  await transferAssets(open, target, { sequenceIds: [seq.id] })
  expect(target.project.assets).toHaveLength(2)
  const copied = target.project.sequences[0], lutId = target.project.assets[1].id
  expect(lutId).not.toBe(replacement.id)
  expect(copied.tracks[0].clips.map(c => c.grade)).toEqual([{ lutId }, { lutId, enabled: false }])
  await rm(dirname(open.entry.file), { recursive: true })
  expect(pixel(await rgb(await renderPreview(target, copied.id, 2)))).toEqual([0, 127, 0])
})
