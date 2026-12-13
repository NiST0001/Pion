import type { RpcClient } from '@earendil-works/pi-coding-agent'
import { chmod, copyFile, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import type { Duplex } from 'node:stream'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { expect, it } from 'vitest'
import { stopWithProcessExit } from '../../../src/main/process-exit'
import { preparePatchedRpcFixture } from '../support/sdk-rpc-patch-fixture'

it('uses the explicit Node executable for an isolated fixture and awaits process and stdio close', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-sdk-node-process-'))
  let client: RpcClient | undefined
  let releaseVerified = true
  try {
    const { target, version } = await preparePatchedRpcFixture(root)
    expect(version).toMatchObject({ name: '@earendil-works/pi-coding-agent', version: expect.stringMatching(/^(1\.4\.0|1\.5\.2|1\.10\.0)$/u) })
    const executable = join(root, process.platform === 'win32' ? 'node fixture.exe' : 'node fixture')
    await copyFile(process.execPath, executable)
    await chmod(executable, 0o700)
    const receipt = join(root, 'child-receipt.json')
    const entry = join(root, 'fixture-entry.mjs')
    await writeFile(entry, `import { writeFileSync } from 'node:fs';\nimport { Socket } from 'node:net';\nconst pipe = new Socket({ fd: 3, readable: true, writable: true });\npipe.on('data', () => pipe.write('pong'));\nwriteFileSync(process.env.PION_FIXTURE_RECEIPT, JSON.stringify({ executable: process.execPath, cwd: process.cwd(), args: process.argv.slice(2) }));\nprocess.stdin.resume();\n`)
    const moduleUrl = pathToFileURL(join(target, 'rpc-client.js')).href
    const { RpcClient: PatchedRpcClient } = await import(/* @vite-ignore */ moduleUrl) as {
      RpcClient: new (options: Record<string, unknown>) => RpcClient
    }
    const clearedEnv = Object.fromEntries(Object.keys(process.env).map((key) => [key, undefined]))
    const fixtureEnv = { ...clearedEnv, PION_FIXTURE_RECEIPT: receipt,
      ...(process.platform === 'win32' && process.env.SystemRoot ? { SystemRoot: process.env.SystemRoot } : {}) }
    let hostPipe: Duplex | undefined
    client = new PatchedRpcClient({ nodeExecutable: executable, cliPath: entry, cwd: root, args: ['--fixture'], env: fixtureEnv, onHostPipe: (stream: Duplex) => { hostPipe = stream } })
    releaseVerified = false
    await client.start()
    const child = (client as unknown as { process: { spawnfile: string } }).process
    expect(child.spawnfile).toBe(executable)
    let observed: { executable: string; cwd: string; args: string[] } | undefined
    for (let i = 0; i < 100; i++) {
      try { observed = JSON.parse(await readFile(receipt, 'utf8')); break } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'ENOENT') throw error
        await new Promise((resolve) => setTimeout(resolve, 20))
      }
    }
    expect(observed).toEqual({ executable, cwd: root, args: ['--mode', 'rpc', '--fixture'] })
    expect(hostPipe).toBeDefined()
    const reply = new Promise<string>((resolve, reject) => {
      hostPipe!.once('data', (data: Buffer) => resolve(data.toString()))
      hostPipe!.once('error', reject)
    })
    hostPipe!.write('ping')
    expect(await reply).toBe('pong')
  } finally {
    if (client && !releaseVerified) {
      const hasChild = (client as unknown as { process: unknown }).process !== null
      await stopWithProcessExit(client, hasChild)
      releaseVerified = true
    }
    if (releaseVerified) await rm(root, { recursive: true, force: true })
  }
})
