// Manual installer CI only. The ordinary package command remains offline.
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { probeNodePtyNode } from '../native-node-pty.mjs'
import { verifyBinaryTarget } from '../native-package.mjs'
import { desktopPaths } from './launch.mjs'

export async function stageCiNode({ runtime, platform, arch, executable = process.execPath },
  { probe = probeNodePtyNode, request = fetch } = {}) {
  const target = desktopPaths(resolve(runtime), platform).node
  mkdirSync(dirname(target), { recursive: true })
  copyFileSync(executable, target)
  const identity = await probe({ executable: target, platform, arch })
  const license = join(dirname(executable), platform === 'win32' ? 'LICENSE' : '../LICENSE')
  const dest = join(runtime, 'node/LICENSE')
  if (existsSync(license)) copyFileSync(license, dest)
  else {
    // Some setup-node tool caches retain the executable without the distribution's LICENSE.
    const response = await request(`https://raw.githubusercontent.com/nodejs/node/${identity.version}/LICENSE`)
    if (!response.ok) throw new Error(`Node ${identity.version} LICENSE: HTTP ${response.status}`)
    writeFileSync(dest, new Uint8Array(await response.arrayBuffer()))
  }
  mkdirSync(join(runtime, 'metadata'), { recursive: true })
  writeFileSync(join(runtime, 'metadata/node-probe.json'), JSON.stringify(identity, null, 2) + '\n')
  return identity
}

export function loadCiPty(node, root = resolve('node_modules/node-pty'), load = createRequire(import.meta.url)) {
  const dir = join(root, 'prebuilds', `${node.platform}-${node.arch}`)
  // Windows defers the addon loads until spawn. Exercise those exact files without opening a PTY.
  const files = node.platform === 'win32'
    ? ['conpty.node', 'conpty_console_list.node', 'conpty/conpty.dll', 'conpty/OpenConsole.exe']
    : ['pty.node', 'spawn-helper']
  for (const name of files) {
    const file = join(dir, name)
    if (name.endsWith('.node')) load(file)
    else verifyBinaryTarget(readFileSync(file), node)
  }
  load(root)
}

if (import.meta.main) {
  const string = { type: 'string' }
  const { values } = parseArgs({ options: { runtime: string, platform: string, arch: string } })
  const node = await stageCiNode(values)
  loadCiPty(node)
  console.log(`Node ${node.version} (ABI ${node.modules}), node-pty prebuilds/${node.platform}-${node.arch}`)
}
