// Copied with native-dev-runtime.mjs. Resolve paths after installation or moving the .app.
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { realpathSync } from 'node:fs'
import { join } from 'node:path'
import app from '../../package.json' with { type: 'json' }
import { nativeDefaultWorkspace, nativePionDirectories, nativeWindowConfig, nativeWindowEnvironment,
  nativeWorkspaceArguments } from '../native-dev-runtime.mjs'

export function desktopPaths(root, platform) {
  const windows = platform === 'win32'
  return {
    executable: join(root, windows ? 'bin/pion-native.exe' : '../../MacOS/Oneiron'),
    node: join(root, windows ? 'node/node.exe' : 'node/bin/node'),
    service: join(root, 'service')
  }
}

export async function desktopLaunch(args, platform = process.platform) {
  const root = join(import.meta.dirname, '../..')
  const { executable, node, service } = desktopPaths(root, platform)
  let defaults = false, directories
  const launch = nativeWorkspaceArguments(args, nativeWindowConfig({}), () => { defaults = true; return [] })
  if (launch.binary) throw new Error('--binary 仅用于开发启动或装配')
  if (defaults) {
    const { getAgentDir } = await import('../../service/node_modules/@earendil-works/pi-coding-agent/dist/config.js')
    directories = nativePionDirectories(getAgentDir)
    const entries = ['agent-sidecar.mjs', 'agent-runtime.mjs'].map(name => join(service, name))
    launch.argv.splice(1, 0, ...nativeDefaultWorkspace(entries, directories))
    if (!args.includes('--ui-preferences')) launch.argv.push('--ui-preferences', join(directories.userData, 'ui-preferences.local.json'))
  }
  const argv = ['--node', node, '--sidecar', join(service, 'diagnostic-sidecar.mjs'), ...launch.argv]
  return { executable, argv, cwd: root, env: nativeWindowEnvironment(launch, directories) }
}

if (import.meta.main ?? (process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename)) {
  const args = process.argv.slice(2)
  if (args.length === 1 && ['--version', '-v'].includes(args[0])) console.log(app.productName, app.version)
  else {
    const { executable, argv, cwd, env } = await desktopLaunch(args)
    if (process.platform === 'darwin' && process.execve) {
      process.chdir(cwd)
      process.execve(executable, [executable, ...argv], env)
    } else {
      const child = spawn(executable, argv, { cwd, env, stdio: 'inherit', windowsHide: true })
      const [code] = await once(child, 'close')
      process.exitCode = code ?? 1
    }
  }
}
