import { isAbsolute, join } from 'node:path'

export interface NodeRuntimeSelection {
  packaged: boolean
  resourcesPath?: string
  developmentExecutable?: string
  platform?: NodeJS.Platform
}

/** Pure path selection; the composition root supplies the environment value explicitly. */
export function selectNodeExecutable(selection: NodeRuntimeSelection): string {
  const platform = selection.platform ?? process.platform
  let executable: string
  if (selection.packaged) {
    if (!selection.resourcesPath || !isAbsolute(selection.resourcesPath) || selection.resourcesPath.includes('\0')) {
      throw new Error('An absolute resources path is required')
    }
    if (platform !== 'win32' && platform !== 'linux' && platform !== 'darwin') throw new Error('Unsupported Node platform')
    executable = platform === 'win32'
      ? join(selection.resourcesPath, 'node', 'node.exe')
      : join(selection.resourcesPath, 'node', 'bin', 'node')
  } else {
    executable = selection.developmentExecutable ?? ''
    if (!isAbsolute(executable) || executable.includes('\0')) {
      throw new Error('PION_NODE_EXECUTABLE must be an absolute path')
    }
  }
  return executable
}
