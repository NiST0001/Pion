import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { copyFile, mkdtemp, readFile, readdir, rename, rm, stat, utimes } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { packProject, unpackProject } from '../../src/main/creation/archive'
import { CreationProjects } from '../../src/main/creation/projects'
import { proxyAction, withProxies } from '../../src/main/creation/proxies'
import { renderPlayback, renderSequence } from '../../src/main/creation/render'
import type { Asset, OpenProject } from '../../src/shared/creation'

const exec = promisify(execFile)
const local = it.runIf(existsSync('/usr/bin/ffmpeg') && existsSync('/usr/bin/ffprobe'))
let root: string
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'oneiron-proxies-'))
  vi.stubEnv('PION_CREATION_FFMPEG', undefined)
  vi.stubEnv('PION_CREATION_FFPROBE', undefined)
})
afterEach(async () => {
  vi.unstubAllEnvs()
  await rm(root, { recursive: true, force: true })
})

function asset(id: string, kind: Asset['kind'], path: string): Asset {
  return { id, kind, path, name: id, updatedAt: 1, tags: ['原声'], folder: '开场' }
}

local('视频代理保留帧数和多声流，只替换播放副本，原件离线可预演，工程包只带原件', async () => {
  const open = await new CreationProjects(join(root, 'profile')).create(root, '短片')
  const cwd = dirname(open.entry.file)
  const source = join(cwd, '长镜头 ; 01.mov')
  await exec('/usr/bin/ffmpeg', ['-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'testsrc2=size=1280x720:rate=24000/1001:duration=0.5',
    '-f', 'lavfi', '-i', 'sine=duration=0.5', '-map', '0:v', '-map', '1:a', '-map', '1:a', '-c:v', 'mpeg4', '-c:a', 'pcm_s16le', source])
  await copyFile(source, join(cwd, '另一段.mov'))
  const original = await readFile(source)
  open.project.assets.push(asset('a', 'video', '长镜头 ; 01.mov'), asset('b', 'video', '另一段.mov'))
  const clip = { assetId: 'a', offset: 0, start: 0, duration: 12 }
  open.project.sequences.push({ id: 'seq', name: '母版', updatedAt: 1, width: 320, height: 180, fps: 24000, fpsDen: 1001, sampleRate: 48000,
    tracks: [
      { id: 'v', name: '画面', kind: 'video', start: 0, duration: 12, clips: [{ id: 'picture', ...clip }] },
      { id: 's', name: '声音', kind: 'audio', start: 0, duration: 12, clips: [{ id: 'sound', stream: 1, ...clip }] }
    ] })
  const before = structuredClone(open)
  const list = () => proxyAction(open, 'proxies.list', {})
  expect(await list()).toMatchObject({ bytes: 0, items: [{ id: 'a', offline: false, ready: false }, { id: 'b', ready: false }] })
  const result = await proxyAction(open, 'proxies.build', { ids: ['a'] })
  const playback = await withProxies(open)
  const [video, other] = playback.project.assets
  expect(other).toBe(open.project.assets[1])
  expect(video.path).toMatch(/^Cache\/Proxies\/.+\.mp4$/)
  const file = join(cwd, video.path)
  const { size: bytes, mtimeMs } = await stat(file)
  expect(result).toMatchObject({ projectId: open.entry.id, revision: 1, bytes,
    items: [{ id: 'a', ready: true, offline: false, bytes }, { id: 'b', ready: false, bytes: 0 }] })
  const { stdout } = await exec('/usr/bin/ffprobe', ['-v', 'error', '-of', 'json', '-count_frames', '-show_entries',
    'stream=codec_name,width,height,nb_read_frames,avg_frame_rate', file])
  expect(JSON.parse(stdout).streams).toMatchObject([
    { codec_name: 'h264', width: 960, height: 540, nb_read_frames: '12', avg_frame_rate: '24000/1001' },
    { codec_name: 'aac' }, { codec_name: 'aac' }
  ])
  const pack = join(root, '短片.oneironpack')
  await packProject(open, pack)
  const unpacked = await unpackProject(pack, root)
  expect(await readdir(dirname(unpacked))).not.toContain('Cache')
  expect(await readFile(join(dirname(unpacked), 'assets', 'a.mov'))).toEqual(original)
  expect(await proxyAction(open, 'proxies.build', { ids: ['a'] })).toEqual(result)
  expect((await stat(file)).mtimeMs).toBe(mtimeMs)
  await rename(source, join(root, 'moved.mov'))
  expect(await list()).toMatchObject({ items: [{ offline: true, ready: true }, { offline: false }] })
  const offline = await withProxies(open)
  expect(offline.project.assets[0]).toEqual(video)
  expect(await renderPlayback(offline, 'seq')).toMatchObject({ hasAudio: true })
  await expect(renderSequence(open, 'seq', join(root, 'master.mp4'))).rejects.toThrow('FFmpeg')
  await rename(join(root, 'moved.mov'), source)
  await utimes(source, 10, 10)
  expect(await list()).toMatchObject({ bytes, items: [{ ready: false }, { ready: false }] })
  expect(await withProxies(open)).toEqual(open)
  vi.stubEnv('PION_CREATION_FFMPEG', join(root, 'absent'))
  await expect(proxyAction(open, 'proxies.build', { ids: ['a'] })).rejects.toThrow('FFmpeg')
  expect(await proxyAction(open, 'proxies.clear', { ids: ['b'] })).toMatchObject({ bytes })
  expect(await proxyAction(open, 'proxies.clear', {})).toMatchObject({ bytes: 0 })
  expect(await readdir(dirname(file))).toEqual([])
  expect(await readFile(source)).toEqual(original)
  expect(open).toEqual(before)
})

local('按 ID 重连离线图像和声音，同批失败撤去副本，成功沿原编辑历史一次撤销', async () => {
  const projects = new CreationProjects(join(root, 'profile'))
  const { entry } = await projects.create(root, '交接')
  const image = join(root, '封面.png'), sound = join(root, '旁白.wav')
  await exec('/usr/bin/ffmpeg', ['-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=size=80x60', '-frames:v', '1', image])
  await exec('/usr/bin/ffmpeg', ['-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'sine=duration=0.1', sound])
  const open = await projects.edit(entry.id, 1, 'window', draft => {
    draft.assets.push(asset('a', 'image', 'assets/lost.png'), asset('b', 'audio', 'assets/lost.wav'))
  })
  const relink = (open: OpenProject, path: string) => proxyAction(open, 'proxies.relink', {
    links: [{ id: 'a', path: image }, { id: 'b', path }]
  })
  const before = structuredClone(open)
  await expect(relink(open, image)).rejects.toThrow('类型')
  expect(await readdir(join(dirname(entry.file), 'assets'))).toEqual([])
  expect(open).toEqual(before)
  expect(await proxyAction(open, 'proxies.list', {})).toMatchObject({ items: [{ offline: true }, { offline: true }] })
  const updated = await projects.edit(entry.id, 2, 'window', async project => { await relink({ entry, project }, sound) })
  expect(updated.project.assets).toMatchObject([
    { id: 'a', kind: 'image', width: 80, height: 60, folder: '开场' }, { id: 'b', kind: 'audio', audioStreams: 1, tags: ['原声'] }
  ])
  expect(await proxyAction(updated, 'proxies.build', { ids: ['a', 'b'] })).toMatchObject({ bytes: 0,
    items: [{ offline: false, ready: false }, { offline: false, ready: false }] })
  expect((await projects.undo(entry.id, 3)).project.assets).toEqual(before.project.assets)
  expect(await readFile(image)).toEqual(await readFile(join(dirname(entry.file), updated.project.assets[0].path)))
})
