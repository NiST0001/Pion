import { execFile } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it, vi } from 'vitest'
import { analyzeBus, mixAudio } from '../../src/main/creation/mix'
import { livePlan, renderPlayback } from '../../src/main/creation/render'
import type { OpenProject, Sequence } from '../../src/shared/creation'

const ffmpeg = '/usr/bin/ffmpeg'
const local = it.runIf(existsSync(ffmpeg))
const exec = promisify(execFile)
const seq: Sequence = { id: 's', name: '短片', width: 64, height: 48, fps: 30000, fpsDen: 1001,
  sampleRate: 44100, updatedAt: 1, tracks: [] }
const clip = { id: 'c', assetId: 'voice', start: 0, duration: 31, offset: 0 }

it('总线旁路保留变速、降噪、声像与片段音量，输出级只在混合后处理一次', () => {
  const source = { ...clip, speed: -1, denoise: true, pan: 0.5, volume: 0.25 }
  const graph = (bus?: Sequence['bus']) => mixAudio({ ...seq, bus }, [source, clip], 31, () => 0)
  expect(graph({ volume: 1, normalize: false })).toBe(graph())
  expect(graph()).toMatch(/areverse.*afftdn.*balance_out=0.5.*volume=0.25.*amix=inputs=2:normalize=0,apad=whole_len=45616,atrim=end_sample=45616\[sound\]$/)
  expect(graph({ normalize: true, volume: 0, limit: 0.8 })).toMatch(/amix=.*loudnorm=.*aresample=44100,volume=0,alimiter=limit=0.8:level=0:latency=1\[sound\]$/)
})

local('总线按叠加后的电平限幅，保留低电平、双声道位置和末尾脉冲', async () => {
  const left = { ...clip, pan: -1 }
  const graph = mixAudio({ ...seq, bus: { volume: 2, limit: 0.25 } }, [left, left], 31, () => 0)
  const source = "aevalsrc='0.025*eq(n,100)+0.1*eq(n,45615)':s=44100:d=2,pan=stereo|c0=c0|c1=c0"
  const { stdout } = await exec(ffmpeg, ['-nostdin', '-v', 'error', '-f', 'lavfi', '-i', source,
    '-filter_complex', graph, '-map', '[sound]', '-f', 'f32le', '-'], { encoding: 'buffer' })
  expect(stdout).toHaveLength(45616 * 8)
  expect(stdout.readFloatLE(100 * 8)).toBeCloseTo(0.1, 5)
  expect(stdout.readFloatLE(45615 * 8)).toBeCloseTo(0.25, 5)
  expect(stdout.readFloatLE(45615 * 8 + 4)).toBe(0)
})

local('双轨逐采样核对声像、独听、静音和总线增益；全部静音时释放播放音源', async ({ onTestFinished }) => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-mix-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  await exec(ffmpeg, ['-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'aevalsrc=0.25|0.25:s=44100:d=2',
    '-c:a', 'pcm_f32le', join(root, 'voice.wav')])
  const sequence: Sequence = { ...seq, tracks: [-1, 1].map((pan, i) => ({
    id: String(i), name: '', kind: 'audio', start: 0, duration: 31, clips: [{ ...clip, id: String(i), pan, volume: i ? 0.5 : 1 }]
  })) }
  const open: OpenProject = {
    entry: { id: 'p', name: 'p', file: join(root, 'p.oneironproj'), openedAt: 1 },
    project: { id: 'p', name: 'p', version: 1, revision: 1, updatedAt: 1, types: [], entities: [], jobs: [], sequences: [sequence],
      assets: [{ id: 'voice', name: 'voice', kind: 'audio', path: 'voice.wav', tags: [], folder: '', updatedAt: 1 }] }
  }
  async function check(left: number, right: number) {
    const { sources, graph } = livePlan(open, 's').audio!
    const { stdout } = await exec(ffmpeg, ['-nostdin', '-v', 'error', ...sources.flatMap(file => ['-i', file]),
      '-filter_complex', graph + '[mix]', '-map', '[mix]', '-f', 'f32le', '-'], { encoding: 'buffer' })
    const pair = Buffer.alloc(8)
    pair.writeFloatLE(left, 0)
    pair.writeFloatLE(right, 4)
    expect(stdout.equals(Buffer.alloc(45616 * 8, pair))).toBe(true)
  }
  const [a, b] = sequence.tracks
  await check(0.25, 0.125)
  a.solo = true
  await check(0.25, 0)
  sequence.bus = { volume: 0.5 }
  b.solo = true
  a.muted = true
  await check(0, 0.0625)
  b.muted = true
  expect(livePlan(open, 's').audio).toBeUndefined()
})

local('离线分析回读保存后的播放混音，归一后仍可调增益，静音读数可序列化', async () => {
  const root = await mkdtemp(join(tmpdir(), 'oneiron 混音-'))
  vi.stubEnv('PION_CREATION_FFMPEG', ffmpeg)
  try {
    await exec(ffmpeg, ['-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'sine=f=1000:r=44100:d=2,volume=0.1', join(root, 'voice.wav')])
    const sequence: Sequence = { ...seq, bus: { normalize: true, volume: 0.5 }, tracks: [
      { id: 'a', kind: 'audio', name: '', start: 0, duration: 31, clips: [clip] }
    ] }
    const open: OpenProject = {
      entry: { id: 'p', name: 'p', file: join(root, 'p.oneironproj'), openedAt: 1 },
      project: { id: 'p', name: 'p', version: 1, revision: 1, updatedAt: 1, types: [], entities: [], jobs: [], sequences: [sequence],
        assets: [{ id: 'voice', name: 'voice', kind: 'audio', path: 'voice.wav', tags: [], folder: '', updatedAt: 1 }] }
    }
    const playback = await renderPlayback(open, 's')
    const loudness = await analyzeBus(playback.file)
    expect(loudness.integratedLufs).toBeCloseTo(-22, 0)
    expect(loudness.truePeakDbtp).toBeGreaterThan(-25)
    expect(loudness.truePeakDbtp).toBeLessThan(-15)
    expect(loudness.rangeLu).toBe(0)
    sequence.bus = { volume: 0 }
    const silent = await renderPlayback(open, 's')
    expect(silent.file).not.toBe(playback.file)
    expect(await analyzeBus(silent.file)).toEqual({ integratedLufs: null, truePeakDbtp: null, rangeLu: 0 })
  } finally {
    vi.unstubAllEnvs()
    await rm(root, { recursive: true, force: true })
  }
})
