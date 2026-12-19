import { existsSync } from 'node:fs'
import { access } from 'node:fs/promises'
import { afterEach, expect, it, vi } from 'vitest'
import { CommandRunner } from '../../../../src/main/command-runner'
import { availableName } from '../../../../src/main/creation/assets'
import { captionFilters } from '../../../../src/main/creation/captions'
import { assetDirectories } from '../../../../src/main/creation/folders'
import { describeMedia } from '../../../../src/main/creation/media'
import { localProgram } from '../../../../src/main/creation/programs'
import { jimengCapabilities } from '../../../../src/main/creation/providers/jimeng'
import { recordTake } from '../../../../src/main/creation/recording'
import type { OpenProject } from '../../../../src/shared/creation'

vi.mock('node:fs', async original => ({ ...await original<typeof import('node:fs')>(), existsSync: vi.fn() }))
vi.mock('node:fs/promises', async original => ({
  ...await original<typeof import('node:fs/promises')>(), access: vi.fn(), mkdir: vi.fn(), rm: vi.fn()
}))

const status = { exitCode: 0, durationMs: 1, cancelled: false, timedOut: false, closeConfirmed: true }
const take = { sequenceId: 's', start: 0, duration: 25, input: 'other microphone' }

function desktop(platform: NodeJS.Platform, path: string, overrides: NodeJS.ProcessEnv = {}) {
  const env = { ...process.env, PATH: path, PION_CREATION_FFMPEG: '', PION_CREATION_FFPROBE: '', SystemRoot: 'D:\\Windows', ...overrides }
  vi.stubGlobal('process', Object.create(process, { platform: { value: platform }, env: { value: env } }))
  vi.mocked(access).mockResolvedValue(undefined)
  vi.mocked(existsSync).mockReturnValue(true)
  return vi.spyOn(CommandRunner.prototype, 'run').mockImplementation(async (_id, spec, emit) => {
    if (spec.executable.endsWith('powershell.exe')) {
      emit({ stream: 'stdout', text: String.raw`\\?\SWD#MMDEVAPI#{0.0.1.00000000}.{a4089290-113e-4533-808a-f2fc6b08310d}#{2eef81be-33fa-4800-9670-1cd474972c3f}` })
    } else if (spec.executable.endsWith('jimeng-novel.exe')) {
      emit({ stream: 'stdout', text: JSON.stringify({ status: 'success', data: { version: 'fixture' } }) })
    } else if (spec.args.includes('-show_entries')) {
      emit({ stream: 'stdout', text: JSON.stringify({ streams: [{ codec_type: 'audio' }], format: { duration: '1' } }) })
    } else if (spec.args.includes('-filter_complex')) emit({ stream: 'stdout', text: 'Peak_level=-6' })
    return status
  })
}

afterEach(() => { vi.unstubAllGlobals() })

function project(): OpenProject {
  const entry = { id: 'p', name: '工程', file: '/fixture/项目 1/project.oneironproj', openedAt: 0 }
  return { entry, project: { ...entry, version: 1, revision: 1, updatedAt: 0, assets: [], entities: [], types: [], jobs: [],
    sequences: [{ id: 's', name: '短片', width: 640, height: 480, fps: 25, fpsDen: 1, sampleRate: 44100, tracks: [], updatedAt: 0,
      captions: [{ id: 'c', start: 0, duration: 1, text: '你好' }] }] } }
}

it('Windows 从 PATH 定位直接执行的 exe，独立覆盖 ffprobe，保留本机 CLI 参数和媒体隔离环境', async () => {
  const bin = 'C:\\Program Files\\工具'
  const run = desktop('win32', `D:\\missing;"${bin}"`, { PION_CREATION_FFPROBE: 'D:\\探测\\ffprobe.exe' })
  vi.mocked(access).mockImplementation(async file => { if (!String(file).startsWith(bin)) throw new Error('missing') })
  expect(await localProgram('ffmpeg')).toBe(`${bin}\\ffmpeg.exe`)
  expect(await jimengCapabilities()).toMatchObject({ available: true, version: 'fixture' })
  expect(run.mock.calls[0][1]).toMatchObject({ executable: `${bin}\\jimeng-novel.exe`, args: ['version', '--json', '--full'] })
  await describeMedia('/fixture', '带 空格.wav')
  expect(run.mock.calls[1][1]).toMatchObject({ executable: 'D:\\探测\\ffprobe.exe', inheritEnv: false, env: { LC_ALL: 'C' } })
  expect(run.mock.calls[2][1]).toMatchObject({ executable: `${bin}\\ffmpeg.exe`, inheritEnv: false })
})

it('macOS 从 Homebrew 两种默认位置查找；工具缺失时按扩展名分类', async () => {
  const run = desktop('darwin', '/usr/bin')
  vi.mocked(access).mockImplementation(async file => {
    if (!['/opt/homebrew/bin/ffmpeg', '/usr/local/bin/ffprobe'].includes(String(file))) throw new Error('missing')
  })
  expect(await localProgram('ffmpeg')).toBe('/opt/homebrew/bin/ffmpeg')
  expect(await localProgram('ffprobe')).toBe('/usr/local/bin/ffprobe')
  vi.mocked(access).mockRejectedValue(new Error('missing'))
  expect(await describeMedia('/fixture', 'clip.mp4')).toEqual({ kind: 'video' })
  expect(run).not.toHaveBeenCalled()
})

it.each([
  ['linux', ['-f', 'pulse', '-sample_rate', '44100', '-i', 'default'], 'font=Noto Sans CJK SC'],
  ['darwin', ['-f', 'avfoundation', '-i', ':default'], '/System/Library/Fonts/PingFang.ttc'],
  ['win32', ['-f', 'dshow', '-i', 'audio=@device_cm_{33D9A762-90C8-11D0-BD43-00A0C911CE86}\\wave_{A4089290-113E-4533-808A-F2FC6B08310D}'], 'D:/Windows/Fonts/msyh.ttc']
] as const)('%s 明确录音使用系统默认输入、按视频采样率写入并核对波形，字幕使用本机字体', async (platform, input, font) => {
  const run = desktop(platform, platform === 'win32' ? 'C:\\bin' : '/usr/local/bin')
  const open = project()
  expect(captionFilters(open.project.sequences[0])[0]).toContain(font)
  await recordTake(open, take, () => {})
  const capture = run.mock.calls.find(([, spec]) => spec.args.includes('pcm_s16le'))![1]
  expect(capture.args.slice(3, 3 + input.length)).toEqual(input)
  expect(capture.args).not.toContain(take.input)
  expect(capture.args[capture.args.indexOf('-ar') + 1]).toBe('44100')
  expect(capture.args[capture.args.indexOf('-t') + 1]).toBe('1.000000')
  expect(open.project.assets[0]).toMatchObject({ kind: 'audio', path: expect.stringMatching(/^assets\/视频\/短片\/.+\.wav$/) })
  expect(open.project.sequences[0].tracks[0].duration).toBe(25)
})

it('Windows 窗口退休后结束默认设备读取，跳过实际录音；无设备时保留工程', async () => {
  const run = desktop('win32', 'D:\\bin')
  const open = project()
  await expect(recordTake(open, take, () => { if (run.mock.calls.length) throw new Error('已退休') })).rejects.toThrow('已退休')
  expect(run).toHaveBeenCalledOnce()
  expect(run.mock.calls[0][1].executable).toBe('D:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe')
  run.mockResolvedValueOnce(status)
  await expect(recordTake(open, take, () => {})).rejects.toThrow('默认麦克风')
  expect(run).toHaveBeenCalledTimes(2)
  expect(open.project.assets).toEqual([])
})

it('Windows 保留显示名称并处理磁盘设备名、结尾句点和大小写碰撞', () => {
  desktop('win32', '')
  const { project: doc } = project()
  doc.libraryFolders = ['CON', 'Clip.', 'clip_', '海报']
  const dirs = assetDirectories(doc)
  expect(dirs.get('folder:CON')).toBe('assets/文件夹/_CON')
  expect(dirs.get('folder:Clip.')).toBe('assets/文件夹/Clip_')
  expect(dirs.get('folder:clip_')).toBe('assets/文件夹/clip_ (2)')
  const used = new Set<string>()
  expect(availableName('AUX.png', used)).toBe('_AUX.png')
  expect(availableName('_aux.png', used)).toBe('_aux (2).png')
})
