import { execFile } from 'node:child_process'
import { mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'
import { expect, it } from 'vitest'
import { preparePatchedRpcFixture } from '../support/sdk-rpc-patch-fixture'

const exec = promisify(execFile)

it('checks both pinned RPC files without updating any SDK bytes', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-sdk-patch-check-'))
  try {
    const { target, version } = await preparePatchedRpcFixture(root)
    const sdk = join(root, 'node_modules/@earendil-works/pi-coding-agent')
    const manifest = join(sdk, 'package.json')
    const js = join(target, 'rpc-client.js')
    const declaration = join(target, 'rpc-client.d.ts')
    const pkg = JSON.stringify(version)
    await writeFile(manifest, pkg)
    const check = () => exec(process.execPath, [join(process.cwd(), 'scripts/apply-sdk-patches.mjs'), '--check', '--sdk-dir', sdk])
    const snapshot = () => Promise.all([manifest, js, declaration].map(async path => ({
      contents: await readFile(path), mtime: (await stat(path)).mtimeMs
    })))
    const checkUnchanged = async (error?: RegExp) => {
      const before = await snapshot()
      if (error) await expect(check()).rejects.toMatchObject({ code: 1, stderr: expect.stringMatching(error) })
      else expect((await check()).stdout).toContain('Oneiron SDK host patch verified')
      expect(await snapshot()).toEqual(before)
    }

    await checkUnchanged()
    const patchedJs = await readFile(js)
    await exec('git', ['apply', '--reverse', '--', join(process.cwd(), 'patches/pi-coding-agent-1.4.0-node-executable.patch')], { cwd: root })
    await checkUnchanged(/host patch is not applied/)
    await writeFile(js, patchedJs)
    await checkUnchanged(/SDK files are partially patched/)
    await writeFile(js, Buffer.concat([patchedJs, Buffer.from('\n// unexpected extra bytes\n')]))
    await checkUnchanged(/Unknown SDK file: rpc-client\.js/)
    await writeFile(manifest, JSON.stringify({ ...JSON.parse(pkg), version: '0.0.0' }))
    await checkUnchanged(/Unsupported SDK package or version/)
  } finally {
    await rm(root, { recursive: true, force: true })
  }
})
