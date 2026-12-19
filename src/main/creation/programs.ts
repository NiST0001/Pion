import { randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import { access } from 'node:fs/promises'
import { homedir } from 'node:os'
import { posix, win32 } from 'node:path'
import { CommandRunner, type CommandChunk } from '../command-runner'

type MediaTool = 'ffmpeg' | 'ffprobe'
const runner = new CommandRunner()
export const windowsRoot = () => process.env.SystemRoot || process.env.SYSTEMROOT || process.env.windir || 'C:\\Windows'

// Resolve against the host's PATH before switching to the media directory and the isolated environment.
export async function localProgram(tool: MediaTool | 'jimeng-novel') {
  const { platform, env } = process
  if (tool !== 'jimeng-novel') {
    const configured = tool === 'ffmpeg' ? env.PION_CREATION_FFMPEG : env.PION_CREATION_FFPROBE
    if (configured) return configured
    if (platform === 'linux') return `/usr/bin/${tool}`
  }
  const windows = platform === 'win32'
  const path = windows ? win32 : posix
  const dirs = (env.PATH ?? '').split(path.delimiter).filter(Boolean)
  if (tool === 'jimeng-novel') dirs.push(path.join(homedir(), '.local', 'bin'))
  if (platform === 'darwin') dirs.push('/opt/homebrew/bin', '/usr/local/bin')
  for (const dir of new Set(dirs)) {
    const file = windows ? path.resolve(dir.replace(/^"(.*)"$/, '$1'), `${tool}.exe`) : path.resolve(dir, tool)
    try { await access(file, windows ? constants.F_OK : constants.X_OK) } catch { continue }
    return file
  }
}

export async function runMedia(tool: MediaTool, cwd: string, args: string[], onChunk: (chunk: CommandChunk) => void = () => {},
  onBytes?: (chunk: Buffer) => void) {
  const executable = await localProgram(tool)
  if (executable) return runner.run(randomUUID(), { executable, cwd, args, inheritEnv: false, env: { LC_ALL: 'C' } }, onChunk, onBytes)
}
