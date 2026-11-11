import { execFile } from 'node:child_process'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

const execFileAsync = promisify(execFile)
const sdkDist = dirname(fileURLToPath(import.meta.resolve('@earendil-works/pi-coding-agent')))
const relativeDir = 'node_modules/@earendil-works/pi-coding-agent/dist/modes/rpc'
const patch = join(process.cwd(), 'patches/pi-coding-agent-1.4.0-node-executable.patch')

/** Copies only fixture inputs; the installed SDK remains untouched. */
export async function preparePatchedRpcFixture(root: string): Promise<{ target: string; version: unknown }> {
  const version: unknown = JSON.parse(await readFile(join(sdkDist, '..', 'package.json'), 'utf8'))
  const target = join(root, relativeDir)
  await mkdir(target, { recursive: true })
  await writeFile(join(target, '../../../package.json'), '{"type":"module"}\n')
  for (const file of ['rpc-client.js', 'rpc-client.d.ts', 'jsonl.js']) {
    await writeFile(join(target, file), await readFile(join(sdkDist, 'modes/rpc', file)))
  }
  const options = {
    cwd: root,
    env: {
      PATH: process.env.PATH ?? '', HOME: root, XDG_CONFIG_HOME: root,
      GIT_CONFIG_NOSYSTEM: '1', GIT_CEILING_DIRECTORIES: root,
      ...(process.platform === 'win32' && process.env.SystemRoot ? { SystemRoot: process.env.SystemRoot } : {})
    }
  }
  // postinstall may already have patched the installed SDK; normalize only the copy.
  const alreadyPatched = await execFileAsync('git', ['apply', '--reverse', '--check', '--', patch], options).then(() => true, () => false)
  if (alreadyPatched) await execFileAsync('git', ['apply', '--reverse', '--', patch], options)
  await execFileAsync('git', ['apply', '--', patch], options)
  return { target, version }
}
