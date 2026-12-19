import { randomUUID } from 'node:crypto'
import { mkdir, rm } from 'node:fs/promises'
import { dirname, join, win32 } from 'node:path'
import type { CreationGuard, OpenProject } from '../../shared/creation'
import { CommandRunner } from '../command-runner'
import { assetDirectories, videoFolder } from './folders'
import { describeMedia } from './media'
import { localProgram, windowsRoot } from './programs'
import { applyTimelineEdit, framesToSeconds, secondsToFrames } from './timeline'

const runner = new CommandRunner()

// DirectShow accepts the wave capture moniker, not a "default" alias. Use the endpoint GUID
// from WinRT so duplicate friendly names and the system console code page don't select another mic.
async function windowsMicrophone() {
  const cwd = win32.join(windowsRoot(), 'System32')
  let output = ''
  const result = await runner.run(randomUUID(), {
    executable: win32.join(cwd, 'WindowsPowerShell', 'v1.0', 'powershell.exe'), cwd,
    args: ['-NoProfile', '-NonInteractive', '-Command',
      '$media = [Windows.Media.Devices.MediaDevice, Windows.Media.Devices, ContentType=WindowsRuntime]; '
      + '$role = [Windows.Media.Devices.AudioDeviceRole, Windows.Media.Devices, ContentType=WindowsRuntime]; '
      + '$media::GetDefaultAudioCaptureId($role::Default)']
  }, chunk => { if (chunk.stream === 'stdout') output += chunk.text })
  const guid = /\.\{([\da-f-]{36})\}/i.exec(output)?.[1]
  if (!result.closeConfirmed || result.exitCode !== 0 || result.spawnError || !guid) throw new Error('读取 Windows 默认麦克风失败')
  return `audio=@device_cm_{33D9A762-90C8-11D0-BD43-00A0C911CE86}\\wave_{${guid.toUpperCase()}}`
}

async function microphone(rate: number) {
  if (process.platform === 'win32') return ['-f', 'dshow', '-i', await windowsMicrophone()]
  if (process.platform === 'darwin') return ['-f', 'avfoundation', '-i', ':default']
  return ['-f', 'pulse', '-sample_rate', String(rate), '-i', 'default']
}

// The window supplies timing only. The input port is local to the host, never a project or command field.
export async function recordTake({ entry, project }: OpenProject, args: Record<string, unknown>, guard: CreationGuard,
  input: (rate: number) => string[] | Promise<string[]> = microphone): Promise<void> {
  const sequence = project.sequences.find(item => item.id === args.sequenceId)
  if (!sequence) throw new Error('请选择视频')
  const start = args.start as number, duration = args.duration as number
  if (!Number.isSafeInteger(start) || start < 0 || !Number.isSafeInteger(duration) || duration < 1) {
    throw new Error('录音起点须为非负整数帧，时长须为正整数帧')
  }
  const root = dirname(entry.file), id = randomUUID()
  const folderId = videoFolder(sequence.id)
  const path = `${assetDirectories(project).get(folderId)}/${id}.wav`, file = join(root, path)
  const seconds = framesToSeconds(sequence, duration).toFixed(6)
  await mkdir(dirname(file), { recursive: true })
  const executable = await localProgram('ffmpeg')
  if (!executable) throw new Error('录音需要本机 FFmpeg')
  guard()
  const source = await input(sequence.sampleRate)
  guard()
  const result = await runner.run(id, {
    executable, cwd: root,
    args: ['-nostdin', '-v', 'error', ...source, '-map', '0:a:0', '-t', seconds,
      '-af', 'asetpts=N/SR/TB', '-ar', String(sequence.sampleRate), '-c:a', 'pcm_s16le', '-abort_on', 'empty_output', '-n', `file:${file}`]
  }, () => {})
  if (result.spawnNotExecuted) throw new Error('录音需要本机 FFmpeg')
  if (!result.closeConfirmed) throw new Error('录音进程结束状态未知')
  try {
    if (result.spawnError || result.exitCode !== 0 || result.cancelled || result.timedOut) {
      throw new Error(`录音失败，请检查默认麦克风权限和 FFmpeg 的 ${source[1]} 支持`)
    }
    guard()
    const media = await describeMedia(root, path)
    guard()
    if (!media.waveform?.length) throw new Error('录音波形读取失败，请检查本机 FFmpeg 和 ffprobe')
    if (!media.duration || secondsToFrames(sequence, media.duration) !== duration) throw new Error('录音时长与选区不符')
    const name = `录音 · ${sequence.name} · 第 ${start} 帧`, trackId = randomUUID()
    project.assets.push({ ...media, id, path, name: `${id}.wav`, tags: [], folder: `视频/${sequence.name}/素材`, folderId, updatedAt: Date.now() })
    applyTimelineEdit(project, 'timeline.edit', { sequenceId: sequence.id, edits: [
      { op: 'track.add', args: { id: trackId, kind: 'audio', name } },
      { op: 'clip.add', args: { trackId, assetId: id, start, duration } }
    ] })
  } catch (error) {
    await rm(file, { force: true })
    throw error
  }
}
