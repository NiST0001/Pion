import { randomUUID } from 'node:crypto'
import { findTool } from '../external-tools'
import { CommandRunner, type CommandChunk } from '../command-runner'

type MediaTool = 'ffmpeg' | 'ffprobe'
const runner = new CommandRunner()
export const windowsRoot = () => process.env.SystemRoot || process.env.SYSTEMROOT || process.env.windir || 'C:\\Windows'

export const localProgram = findTool

export async function runMedia(tool: MediaTool, cwd: string, args: string[], onChunk: (chunk: CommandChunk) => void = () => {},
  onBytes?: (chunk: Buffer) => void) {
  const executable = await localProgram(tool)
  if (executable) return runner.run(randomUUID(), { executable, cwd, args, inheritEnv: false, env: { LC_ALL: 'C' } }, onChunk, onBytes)
}
