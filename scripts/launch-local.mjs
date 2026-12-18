// Installed next to native-dev-runtime.mjs. Launch the installed files directly, without Cargo or Vite.
import { join } from 'node:path'
import app from '../package.json' with { type: 'json' }
import { nativeDefaultWorkspace, nativePionDirectories, nativeWindowConfig, nativeWindowEnvironment,
  nativeWorkspaceArguments } from './native-dev-runtime.mjs'

const args = process.argv.slice(2)
if (args.length === 1 && ['--version', '-v'].includes(args[0])) {
  console.log(app.productName, app.version)
} else {
  const root = join(import.meta.dirname, '..')
  const service = join(root, 'service')
  const executable = join(root, 'bin/pion-native-dev')
  let dirs, useProfile = false
  const launch = nativeWorkspaceArguments(args, nativeWindowConfig({}), () => { useProfile = true; return [] })
  if (launch.binary) throw new Error('--binary 仅用于开发启动或安装')
  if (useProfile) {
    const { getAgentDir } = await import('../service/node_modules/@earendil-works/pi-coding-agent/dist/config.js')
    dirs = nativePionDirectories(getAgentDir)
    const entries = ['agent-sidecar.mjs', 'agent-runtime.mjs'].map(name => join(service, name))
    launch.argv.splice(1, 0, ...nativeDefaultWorkspace(entries, dirs))
    if (!args.includes('--ui-preferences')) launch.argv.push('--ui-preferences', join(dirs.userData, 'ui-preferences.local.json'))
  }
  process.chdir(root)
  process.execve(executable, [executable, '--node', process.execPath, '--sidecar', join(service, 'diagnostic-sidecar.mjs'),
    ...launch.argv], nativeWindowEnvironment(launch, dirs))
}
