import { posix, resolve, win32 } from 'node:path'

// Each runtime root holds one target's PostgreSQL and optional Hindsight bundle.
export function botRuntimeAssets(root: string, platform = process.platform) {
  const windows = platform === 'win32'
  const paths = windows ? win32 : posix
  const stage = paths.join(root, 'runtime-assets', 'stage2')
  const bin = paths.join(stage, 'postgres', 'bin')
  const program = (name: string) => paths.join(bin, windows ? `${name}.exe` : name)
  const bundle = paths.join(stage, 'hindsight-facts-v1-dev4')
  const service = windows || platform === 'darwin' ? 'desktop' : 'service'
  return {
    root, platform, paths, bin, lib: paths.join(stage, 'postgres', 'lib'),
    initdb: program('initdb'), pg_ctl: program('pg_ctl'), postgres: program('postgres'),
    python: paths.join(bundle, windows ? 'python/python.exe' : 'python/bin/python3'),
    entry: paths.join(bundle, service, 'pion-hindsight.py')
  }
}

export const assets = botRuntimeAssets(resolve(process.env.PION_BOT_RUNTIME_ROOT ?? process.cwd()))

export function postgresStartArgs(data: string, log: string, port: number, layout = assets) {
  const sockets = layout.platform === 'win32' ? '' : ' -c unix_socket_directories='
  const server = layout.platform === 'linux' ? [] : ['-p', layout.postgres]
  return ['-D', data, '-l', log, ...server, '-w', '-o',
    `-p ${port} -h 127.0.0.1${sockets} -c shared_buffers=32MB -c jit=off`, 'start']
}

export function postgresEnvironment(layout = assets, source = process.env) {
  const env: NodeJS.ProcessEnv = { ...source, LC_ALL: 'C' }
  if (layout.platform === 'win32') {
    const key = Object.keys(env).find(name => name.toUpperCase() === 'PATH') ?? 'PATH'
    env[key] = [layout.bin, layout.lib, env[key]].filter(Boolean).join(win32.delimiter)
  } else if (layout.platform === 'darwin') env.DYLD_LIBRARY_PATH = layout.lib
  else env.LD_LIBRARY_PATH = layout.lib
  return env
}
