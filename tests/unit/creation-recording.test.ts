import { existsSync } from 'node:fs'
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { CommandRunner } from '../../src/main/command-runner'
import { CreationProjects } from '../../src/main/creation/projects'
import { recordTake } from '../../src/main/creation/recording'
import type { OpenProject } from '../../src/shared/creation'

const local = it.runIf(existsSync('/usr/bin/ffmpeg') && existsSync('/usr/bin/ffprobe'))
const tone = 'sine=frequency=440:sample_rate=32000:duration=1'
const lavfi = vi.fn((_rate: number) => ['-f', 'lavfi', '-i', tone])
const take = { sequenceId: 's', start: 12, duration: 7 }
const run = CommandRunner.prototype.run
let root: string, projects: CreationProjects, open: OpenProject

beforeEach(async () => {
  root = await mkdtemp(join(tmpdir(), 'oneiron-recording-'))
  vi.stubEnv('PION_CREATION_FFMPEG', '/usr/bin/ffmpeg')
  vi.stubEnv('PION_CREATION_FFPROBE', '/usr/bin/ffprobe')
  // Only the finite test oscillator and its temporary WAV may reach a real process.
  vi.spyOn(CommandRunner.prototype, 'run').mockImplementation(function (this: CommandRunner, id, spec, chunk) {
    const input = spec.args[spec.args.indexOf('-i') + 1]
    if (input !== tone && !input.startsWith(`file:${root}/`)) throw new Error('仅允许测试音源')
    return run.call(this, id, { ...spec, inheritEnv: false }, chunk)
  })
  projects = new CreationProjects(join(root, 'profile'))
  const { entry } = await projects.create(root, '临时短片')
  open = await projects.edit(entry.id, 1, 'window', project => {
    project.sequences.push({ id: 's', name: '样片', width: 320, height: 240, fps: 30000, fpsDen: 1001,
      sampleRate: 44100, updatedAt: 1, tracks: [] })
  })
})
afterEach(async () => {
  vi.unstubAllEnvs()
  await rm(root, { recursive: true, force: true })
})

local('一次合成音源按分数帧率限时、按短片采样率保存，原件与音频轨共用一次撤销', async () => {
  const { entry } = open
  const recorded = await projects.edit(entry.id, open.project.revision, 'window', project =>
    recordTake({ entry, project }, take, () => {}, lavfi))
  expect(lavfi).toHaveBeenCalledExactlyOnceWith(44100)
  const [asset] = recorded.project.assets
  expect(asset).toMatchObject({ kind: 'audio', audioStreams: 1, path: expect.stringMatching(/^assets\/.+\.wav$/) })
  expect(asset.duration).toBeCloseTo(7 * 1001 / 30000, 4)
  expect(Math.max(...asset.waveform!)).toBeCloseTo(0.125)
  const file = join(dirname(entry.file), asset.path)
  const wav = await readFile(file)
  expect(wav.readUInt32LE(24)).toBe(44100)
  expect(recorded.project.sequences[0].tracks).toMatchObject([{ kind: 'audio', start: 12, duration: 7,
    clips: [{ assetId: asset.id, start: 12, duration: 7, offset: 0 }] }])
  const undo = await projects.undo(entry.id, recorded.project.revision)
  expect(undo.project.assets).toEqual([])
  expect(undo.project.sequences).toEqual(open.project.sequences)
  const redo = await projects.redo(entry.id, undo.project.revision)
  expect(redo.project.assets).toEqual([asset])
  expect(await readFile(file)).toEqual(wav)
  expect(lavfi).toHaveBeenCalledOnce()
})

local('音源提前结束时移除残片，保留原工程', async () => {
  await expect(recordTake(open, { ...take, duration: 60 }, () => {}, lavfi)).rejects.toThrow('时长')
  expect(await readdir(join(dirname(open.entry.file), 'assets'))).toEqual([])
  expect(open).toEqual(await projects.open(open.entry.id))
})

it('帧数无效或窗口已退休时跳过采集；缺少真实结束回执时保留空轨道列表', async () => {
  for (const duration of [0, -1, 1.5, undefined]) {
    await expect(recordTake(open, { ...take, duration }, () => {}, lavfi)).rejects.toThrow('正整数帧')
  }
  await expect(recordTake(open, take, () => { throw new Error('已退休') }, lavfi)).rejects.toThrow('已退休')
  expect(lavfi).not.toHaveBeenCalled()
  vi.mocked(CommandRunner.prototype.run).mockResolvedValueOnce({ exitCode: 0, durationMs: 0, cancelled: false,
    timedOut: false, closeConfirmed: false })
  await expect(recordTake(open, take, () => {}, lavfi)).rejects.toThrow('结束状态未知')
  expect(CommandRunner.prototype.run).toHaveBeenCalledOnce()
  expect(open).toEqual(await projects.open(open.entry.id))
})
