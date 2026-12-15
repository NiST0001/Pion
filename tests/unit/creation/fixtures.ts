import { execFile, type ExecFileOptions } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { onTestFinished, vi } from 'vitest'

export const ffmpeg = '/usr/bin/ffmpeg'
export const ffprobe = '/usr/bin/ffprobe'
export const hasFFmpeg = existsSync(ffmpeg)
export const hasMediaTools = hasFFmpeg && existsSync(ffprobe)
export const exec = promisify(execFile)

export function mediaCommand(options: Pick<ExecFileOptions, 'cwd' | 'env' | 'maxBuffer'> = {}) {
  return async (...args: string[]) => {
    const { stdout } = await exec(ffmpeg, ['-nostdin', '-v', 'error', ...args], { ...options, encoding: 'buffer' })
    return stdout
  }
}
export const media = mediaCommand()

type MediaTools = 'both' | 'ffmpeg' | 'system'

export function useMediaTools(tools: MediaTools = 'both') {
  vi.stubEnv('PION_CREATION_FFMPEG', tools === 'system' ? undefined : ffmpeg)
  if (tools !== 'ffmpeg') vi.stubEnv('PION_CREATION_FFPROBE', tools === 'system' ? undefined : ffprobe)
}

export async function mediaRoot(prefix: string, tools: MediaTools = 'both') {
  const root = await mkdtemp(join(tmpdir(), prefix))
  onTestFinished(async () => {
    vi.unstubAllEnvs()
    await rm(root, { recursive: true, force: true })
  })
  useMediaTools(tools)
  return root
}
