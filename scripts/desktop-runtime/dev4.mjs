// The upstream dev4 service and manifest stay byte-for-byte intact. Only the
// three modules with platform-specific code need an overlay on sys.path.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

export function desktopDev4(service, platform) {
  function adapt(name, changes) {
    let code = readFileSync(join(service, name), 'utf8').replaceAll('\r\n', '\n')
    for (const [from, to] of changes) {
      if (!code.includes(from)) throw new Error(`${name} 与 Hindsight dev4 桌面适配版本不符：${from}`)
      code = code.replace(from, to)
    }
    return code
  }

  const entry = [
    ["str(Path(__file__).resolve().parent),str(root/'python-packages')", "str(root/'desktop'),str(root/'service'),str(root/'python-packages')"],
    // The Linux virtual-address-space limit has no equivalent on these targets.
    ['    import resource\n    resource.setrlimit(resource.RLIMIT_AS,(6*1024**3,6*1024**3))', '']
  ]
  const files = {}
  if (platform === 'win32') {
    // Windows asyncio builds its wakeup socket pair using bind/connect. Create
    // it before dev4 installs its audit hook, keeping that hook for all work.
    entry.push(
      ['    sys.addaudithook(audit)', `    runner = asyncio.Runner(loop_factory=asyncio.SelectorEventLoop)
    runner.get_loop()
    sys.addaudithook(audit)`],
      ['    try:return asyncio.run(run(root,initial[\'configuration\'],control,current,state))\n    finally:',
        `    try:return runner.run(run(root,initial['configuration'],control,current,state))
    finally:
        runner.close()`]
    )
    // libuv supplies synchronous CRT descriptors on the child side. Python
    // 3.11 has no Windows os.set_blocking; binary mode also preserves 0x1a/LF.
    files['pion_rpc.py'] = adapt('pion_rpc.py', [
      ['import os', 'import msvcrt\nimport os'],
      ['os.set_blocking(fd, True)', 'msvcrt.setmode(fd, os.O_BINARY)']
    ])
    // Match the original POSIX revision tree digest on Windows: raw file
    // bytes, case-sensitive path components and forward slash separators.
    files['pion_migrations.py'] = adapt('pion_migrations.py', [
      ["sorted(root.rglob('*'))", "sorted(root.rglob('*'), key=lambda path: path.parts)"],
      ['os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK', 'os.O_RDONLY|os.O_BINARY'],
      ['str(path.relative_to(root))', 'path.relative_to(root).as_posix()']
    ])
  }
  files['pion-hindsight.py'] = adapt('pion-hindsight.py', entry)
  return files
}
