import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { promisify } from 'node:util'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { importAssets } from '../../src/main/creation/assets'
import { describeMedia, extractFrame, hoverMovie, rebuildPreviews } from '../../src/main/creation/media'
import { renderPlayback, renderPreview, renderSequence } from '../../src/main/creation/render'
import { hoverPreview, projectView, readPreviews } from '../../src/main/creation/library'
import { CreationProjects } from '../../src/main/creation/projects'
import type { Asset, OpenProject } from '../../src/shared/creation'

const exec = promisify(execFile)
const local = it.runIf(existsSync('/usr/bin/ffmpeg') && existsSync('/usr/bin/ffprobe'))
let root: string
beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'oneiron-media-'))
  vi.stubEnv('PION_CREATION_FFMPEG', undefined)
  vi.stubEnv('PION_CREATION_FFPROBE', undefined)
})
afterEach(async () => {
  vi.unstubAllEnvs()
  await rm(root, { recursive: true, force: true })
})

function sample(...args: string[]) {
  return exec('/usr/bin/ffmpeg', ['-nostdin', '-v', 'error', '-f', 'lavfi', ...args], { cwd: root })
}

async function pngSize(file: string) {
  const png = await readFile(file)
  expect(png.toString('ascii', 1, 4)).toBe('PNG')
  return [png.readUInt32BE(16), png.readUInt32BE(20)]
}

local('导入视频读取实际帧率和多声流，缩略图可重建，按时刻提取原尺寸画面', async () => {
  const path = '片段 ; 01.mkv'
  await sample('-i', 'testsrc2=size=640x360:rate=24000/1001:duration=1', '-f', 'lavfi', '-i', 'sine=duration=1',
    '-f', 'lavfi', '-i', 'aevalsrc=0.0625|0.5:s=32000:d=1', '-map', '0:v', '-map', '1:a', '-map', '2:a',
    '-c:v', 'mpeg4', '-c:a', 'pcm_s16le', path)
  const media = await describeMedia(root, path)
  expect(media).toMatchObject({ kind: 'video', width: 640, height: 360, audioStreams: 2 })
  expect(media.fps).toBeCloseTo(24000 / 1001)
  expect(media.duration).toBeCloseTo(1.001)
  expect(media.waveform!.length).toBeLessThanOrEqual(256)
  expect(Math.max(...media.waveform!)).toBeCloseTo(0.125)
  expect(media.waveforms).toHaveLength(2)
  expect(media.waveforms![0]).toEqual(media.waveform)
  expect(Math.max(...media.waveforms![1]!)).toBeCloseTo(0.5)
  expect(media.thumbnail).toMatch(/^Cache\/.+\.png$/)
  const thumbnail = join(root, media.thumbnail!)
  expect(await pngSize(thumbnail)).toEqual([384, 216])
  await rm(thumbnail)
  expect((await describeMedia(root, path)).thumbnail).toBe(media.thumbnail)
  expect(await pngSize(thumbnail)).toEqual([384, 216])

  const asset: Asset = { id: 'clip', name: path, path, tags: [], folder: '', updatedAt: 0, ...media }
  const open: OpenProject = {
    entry: { id: 'p', name: 'p', file: join(root, 'p.oneironproj'), openedAt: 0 },
    project: { id: 'p', name: 'p', version: 1, revision: 0, updatedAt: 0, assets: [asset], types: [], entities: [], sequences: [], jobs: [] }
  }
  const first = await extractFrame(open, asset.id, 0)
  const second = await extractFrame(open, asset.id, 0.5)
  expect(first.startsWith(join(root, 'Cache') + '/')).toBe(true)
  expect(await pngSize(first)).toEqual([640, 360])
  expect(await readFile(first)).not.toEqual(await readFile(second))
  await expect(extractFrame(open, asset.id, 2)).rejects.toThrow()

  delete asset.waveforms
  asset.waveform = [0.3]
  await rebuildPreviews(open)
  expect(readPreviews(open.entry)[path].waveforms).toEqual([[0.3], media.waveforms![1]])
  expect(projectView(open).project.assets.find(a => a.path === path)?.waveforms).toEqual([[0.3], media.waveforms![1]])

  await exec('/usr/bin/ffmpeg', ['-nostdin', '-v', 'error', '-i', path, '-an', '-c:v', 'copy', 'silent.mkv'], { cwd: root })
  const silent = await describeMedia(root, 'silent.mkv')
  expect(silent).toMatchObject({ kind: 'video', audioStreams: 0 })
  expect(silent.waveform).toBeUndefined()
  expect(silent.waveforms).toBeUndefined()
})

local('多流音频以容器起点补静音，重建只补缺流，保留旧工程首流和其余已知峰值', async () => {
  const open = await new CreationProjects(join(root, 'profile')).create(root, '音频')
  const file = join(root, '多流.mka')
  await sample('-i', 'sine=r=44100:d=1', '-itsoffset', '0.5', '-f', 'lavfi', '-i', 'aevalsrc=0.5:s=48000:d=0.25',
    '-f', 'lavfi', '-i', "aevalsrc='0.75*eq(n,44099)':s=44100:d=1", '-map', '0:a', '-map', '1:a', '-map', '2:a',
    '-c:a', 'pcm_s16le', file)
  const [asset] = await importAssets(open, [file])
  expect(asset).toMatchObject({ kind: 'audio', audioStreams: 3, duration: 1 })
  const delayed = asset.waveforms![1]!
  expect(delayed).toHaveLength(192)
  expect(delayed.slice(0, 128)).toEqual(Array(128).fill(0))
  expect(delayed[128]).toBeCloseTo(0.5)
  expect(asset.waveforms![2]![255]).toBeCloseTo(0.75)

  asset.waveform = [0.3]
  asset.waveforms = [null, null, [0.7]]
  const repaired = await rebuildPreviews(open)
  expect(repaired.project.assets[0].waveform).toEqual([0.3])
  expect(readPreviews(open.entry)[asset.path].waveforms).toEqual([[0.3], delayed, [0.7]])
  expect(asset.waveforms).toEqual([null, null, [0.7]])
  vi.stubEnv('PION_CREATION_FFPROBE', join(root, 'missing'))
  expect(await rebuildPreviews(open)).toEqual(repaired)
})

// Read the displayed dimensions and the four quadrant colours from the same decoded frame.
async function quadrants(file: string, width: number, height: number, auto = true) {
  const { stdout } = await exec('/usr/bin/ffmpeg', ['-nostdin', '-v', 'error', ...(auto ? [] : ['-noautorotate']),
    '-i', file, '-frames:v', '1', '-c:v', 'ppm', '-f', 'image2pipe', '-'], { encoding: 'buffer' })
  const header = `P6\n${width} ${height}\n255\n`
  expect(stdout.toString('ascii', 0, header.length), file).toBe(header)
  return [1, 3].flatMap(y => [1, 3].map(x => {
    const i = header.length + (width * height * y / 4 + width * x / 4) * 3
    return [...stdout.subarray(i, i + 3)].map((v, channel) => v > 128 ? 'RGB'[channel] : '').join('')
  }))
}

local.each([[512, 288], [288, 512]])('编码尺寸 %i×%i 的视频按显示矩阵导入，取帧、监视器和成片只旋转一次', async (w, h) => {
  const open = await new CreationProjects(join(root, 'profile')).create(root, '旋转')
  const dir = dirname(open.entry.file)
  await sample('-i', `color=red:s=${w}x${h}:r=10:d=0.3,drawbox=w=iw/2:h=ih:c=blue:t=fill,`
    + 'drawbox=w=iw/2:h=ih/2:c=lime:t=fill,drawbox=x=iw/2:y=ih/2:w=iw/2:h=ih/2:c=white:t=fill', '-c:v', 'mpeg4', 'plain.mp4')
  for (const angle of [90, 270]) {
    const original = join(root, `${angle}.mp4`)
    await exec('/usr/bin/ffmpeg', ['-nostdin', '-v', 'error', '-display_rotation:v:0', String(angle), '-i', 'plain.mp4',
      '-c', 'copy', original], { cwd: root })
    const expected = await quadrants(original, h, w)
    expect(expected).toEqual(angle === 90 ? ['R', 'RGB', 'G', 'B'] : ['B', 'G', 'RGB', 'R'])
    const [asset] = await importAssets(open, [original])
    expect(asset).toMatchObject({ kind: 'video', width: h, height: w })
    expect(await readFile(join(dir, asset.path))).toEqual(await readFile(original))
    expect(await quadrants(join(dir, asset.thumbnail!), h * 3 / 4, w * 3 / 4)).toEqual(expected)
    expect(await quadrants(await extractFrame(open, asset.id, 0.1), h, w)).toEqual(expected)
    expect(await quadrants((await hoverMovie(open, asset))!, h * 5 / 8, w * 5 / 8)).toEqual(expected)
    const id = String(angle)
    open.project.sequences.push({ id, name: id, width: h, height: w, fps: 10, fpsDen: 1, sampleRate: 48000, updatedAt: 1,
      tracks: [{ id: 'v', name: '', kind: 'video', start: 0, duration: 3,
        clips: [{ id: 'c', assetId: asset.id, start: 0, duration: 3, offset: 0 }] }] })
    expect(await quadrants(await renderPreview(open, id, 1), h, w)).toEqual(expected)
    const playback = await renderPlayback(open, id)
    const output = join(dir, `${angle}.mp4`)
    await renderSequence(open, id, output)
    for (const file of [playback.file, output]) {
      expect(await quadrants(file, h, w, false)).toEqual(expected)
      expect(await quadrants(file, h, w)).toEqual(expected)
    }
  }
})

local('明确重建选中素材或全工程的缺失预览，重定位跟随缓存，原件、清单和历史保持', async () => {
  const projects = new CreationProjects(join(root, 'profile'))
  const { entry } = await projects.create(root, '原工程')
  const dir = dirname(entry.file)
  const video = join(dir, '片段.mkv')
  await sample('-i', 'testsrc2=size=400x240:duration=0.3', '-f', 'lavfi', '-i', 'sine=duration=0.3',
    '-c:v', 'mpeg4', '-c:a', 'pcm_s16le', video)
  await sample('-i', 'color=yellow:size=80x60', '-frames:v', '1', join(dir, '封面.png'))
  await sample('-i', 'anullsrc=d=0.2', join(dir, '音乐.wav'))
  const open = await projects.edit(entry.id, 1, 'window', project => {
    const item = { name: '素材', tags: [], folder: '', updatedAt: 1 }
    project.assets.push({ ...item, id: 'v', path: '片段.mkv', kind: 'video', thumbnail: 'Cache/old.png' },
      { ...item, id: 'i', path: '封面.png', kind: 'image' }, { ...item, id: 'a', path: '音乐.wav', kind: 'audio' },
      { ...item, id: 'offline', path: '离线.wav', kind: 'audio' })
  })
  const before = structuredClone(open)
  const history = projects.history(entry.id)
  const original = await readFile(video), manifest = await readFile(entry.file)
  expect(projectView(open).project.assets[1].thumbnail).toBe(join(dir, '封面.png'))
  const selected = await rebuildPreviews(open, ['v'])
  const [clip, image, sound] = selected.project.assets
  expect(await pngSize(clip.thumbnail!)).toEqual([384, 230])
  expect(Math.max(...clip.waveform!)).toBeCloseTo(0.125)
  expect(image.thumbnail).toBe(join(dir, image.path))
  expect(sound.waveform).toBeUndefined()
  const all = await rebuildPreviews(open)
  const cover = all.project.assets[1].thumbnail!
  expect(cover).toContain(join(dir, 'Cache'))
  expect(await pngSize(cover)).toEqual([80, 60])
  expect(all.project.assets[2].waveform).toContain(0)
  expect(all.project.assets[3].waveform).toBeUndefined()
  expect(projectView(await projects.open(entry.id))).toEqual(all)
  await rm(clip.thumbnail!)
  vi.stubEnv('PION_CREATION_FFPROBE', join(root, 'no-ffprobe'))
  expect(await rebuildPreviews(open, ['v'])).toEqual(all)
  expect(await pngSize(clip.thumbnail!)).toEqual([384, 230])
  vi.stubEnv('PION_CREATION_FFMPEG', join(root, 'no-ffmpeg'))
  expect(await rebuildPreviews(open)).toEqual(all)
  expect(open).toEqual(before)
  expect(await readFile(video)).toEqual(original)
  expect(await readFile(entry.file)).toEqual(manifest)
  expect(projects.history(entry.id)).toEqual(history)
  const moved = join(root, '搬迁')
  await rename(dir, moved)
  const relocated = await projects.register(join(moved, basename(entry.file)), entry.id)
  const restored = projectView(relocated).project.assets
  expect(restored[0].waveform).toEqual(clip.waveform)
  expect(restored[1].thumbnail).toBe(join(moved, 'Cache', basename(cover)))
})

local('悬停按需缓存静音小图，短片沿可见轨道剪辑和分镜，保留原件、工程和打开顺序', async () => {
  const projects = new CreationProjects(join(root, 'profile'))
  const project = await projects.create(root, '短片')
  const path = '原件.mkv'
  const source = join(root, '短片', path)
  await sample('-i', 'testsrc2=size=640x360:rate=20:duration=4', '-f', 'lavfi', '-i', 'sine=duration=4',
    '-c:v', 'mpeg4', '-c:a', 'pcm_s16le', source)
  await sample('-i', 'color=yellow:size=80x60', '-frames:v', '1', '短片/mark.png')
  const original = await readFile(source)
  const { id: projectId } = project.entry
  const { project: { revision } } = await projects.edit(projectId, 1, 'window', draft => {
    const asset: Asset = { id: 'v', name: path, path, kind: 'video', tags: [], folder: '', updatedAt: 0 }
    draft.assets.push(asset, { ...asset, id: 'image', kind: 'image', path: 'mark.png' })
    draft.sequences.push({ id: 'film', name: '短片', updatedAt: 0, fps: 20, fpsDen: 1, width: 640, height: 360, sampleRate: 48000,
      tracks: [
        { id: 'skip', kind: 'aiVideo', name: '', start: 0, duration: 100, clips: [], selectedId: 'absent', hidden: true },
        { id: 'shot', kind: 'aiVideo', name: '', start: 110, duration: 10, clips: [], preview: true, selectedId: 'absent',
          frames: [{ id: 'a', assetId: 'image', at: 0, prompt: '', submit: false }] },
        { id: 'cut', kind: 'video', name: '', start: 100, duration: 10,
          clips: [{ id: 'b', assetId: 'v', start: 100, duration: 10, offset: 10 }] }
      ] })
    draft.sequences.push({ ...draft.sequences[0], id: 'take', tracks: [
      { id: 'take1', kind: 'aiVideo', name: '', start: 30, duration: 60, clips: [], selectedId: 'v' }
    ] })
  })
  const entries = await projects.list()
  const before = await readFile(project.entry.file)
  const video = { projectId, revision, assetId: 'v' }
  const file = (await hoverPreview(projects, video))!
  const film = (await hoverPreview(projects, { projectId, revision, sequenceId: 'film' }))!
  expect(file).not.toBe(film)
  for (const [gif, frames] of [[file, 25], [film, 10]] as const) {
    const { stdout } = await exec('/usr/bin/ffprobe', ['-v', 'error', '-of', 'json', '-count_frames', '-show_entries',
      'stream=codec_name,width,height,nb_read_frames', gif])
    expect(JSON.parse(stdout).streams).toEqual([{ codec_name: 'gif', width: 320, height: 180, nb_read_frames: String(frames) }])
  }
  vi.stubEnv('PION_CREATION_FFMPEG', join(root, 'missing'))
  expect(await hoverPreview(projects, video)).toBe(file)
  expect(await hoverPreview(projects, { projectId, revision, sequenceId: 'take' })).toBe(file)
  await rm(file)
  await expect(hoverPreview(projects, video)).rejects.toThrow('FFmpeg')
  vi.stubEnv('PION_CREATION_FFMPEG', undefined)
  expect(await hoverPreview(projects, video)).toBe(file)
  expect(await readFile(source)).toEqual(original)
  expect(await readFile(project.entry.file)).toEqual(before)
  expect(await projects.list()).toEqual(entries)
})

local('图片省去虚拟帧率，音频封面与视频分开，静音波形保留零值', async () => {
  await sample('-i', 'color=size=120x180:d=0.1', '-frames:v', '1', 'cover.png')
  const still = await describeMedia(root, 'cover.png')
  expect(still).toMatchObject({ kind: 'image', width: 120, height: 180, audioStreams: 0 })
  expect(still.fps).toBeUndefined()
  expect(still.duration).toBeUndefined()
  expect(await pngSize(join(root, still.thumbnail!))).toEqual([120, 180])
  await sample('-i', 'anullsrc=d=0.5', '-i', 'cover.png', '-map', '0:a', '-map', '1:v',
    '-c:a', 'aac', '-c:v', 'copy', '-disposition:v', 'attached_pic', 'sound.m4a')
  const sound = await describeMedia(root, 'sound.m4a')
  expect(sound).toMatchObject({ kind: 'audio', audioStreams: 1 })
  expect(sound.duration).toBeCloseTo(0.5)
  expect(sound.waveform!.length).toBeGreaterThan(0)
  expect(sound.waveform!.every(value => value === 0)).toBe(true)
  vi.stubEnv('PION_CREATION_FFMPEG', join(root, 'missing-ffmpeg'))
  expect(await describeMedia(root, 'sound.m4a')).toMatchObject({ kind: 'audio', audioStreams: 1, duration: 0.5, waveforms: [null] })
})

it('缺少本机探测工具时仅通过已知扩展名导入，时长和声流保持未知', async () => {
  vi.stubEnv('PION_CREATION_FFPROBE', join(root, 'missing-ffprobe'))
  for (const [path, kind] of [['a.PNG', 'image'], ['b.Mp4', 'video'], ['c.wav', 'audio']]) {
    await writeFile(join(root, path), '')
    expect(await describeMedia(root, path)).toEqual({ kind })
  }
  await expect(describeMedia(root, 'unknown.dat')).rejects.toThrow('无法识别')
})
