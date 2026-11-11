import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { chmod, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { prepareNodeRuntime } from '../../scripts/prepare-node-runtime.mjs'

test('stages only an explicitly pinned artifact and checks the staged bytes', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-node-artifact-'))
  try {
    const source = join(root, 'source')
    const manifest = join(root, 'manifest.json')
    const destination = join(root, 'stage')
    const data = Buffer.from('fixture executable, never executed')
    const sha256 = createHash('sha256').update(data).digest('hex')
    await writeFile(source, data)
    await chmod(source, 0o755)
    await writeFile(manifest, JSON.stringify({ version: 'v24.22.2', sha256, platform: 'linux', arch: 'x64', source: 'fixture', signature: 'fixture', license: 'fixture' }))
    const options = { source, manifest, destination, version: 'v24.22.2', sha256, platform: 'linux', arch: 'x64' }
    await assert.rejects(prepareNodeRuntime({ ...options, version: 'v24.22.1' }), /identity/)
    await assert.rejects(prepareNodeRuntime({ ...options, sha256: '0'.repeat(64) }), /identity/)
    await assert.rejects(prepareNodeRuntime({ ...options, source: 'node' }), /absolute/)
    await assert.rejects(prepareNodeRuntime({ ...options, source: undefined }), /absolute/)
    await assert.rejects(prepareNodeRuntime({ ...options, arch: 'arm64' }), /identity/)
    const result = await prepareNodeRuntime(options)
    assert.deepEqual(await readFile(result.executable), data)
    await assert.rejects(prepareNodeRuntime(options), /EEXIST/)
    const { source: _source, ...check } = options
    await prepareNodeRuntime({ ...check, check: true })
    await writeFile(result.executable, 'tampered')
    await assert.rejects(prepareNodeRuntime({ ...check, check: true }), /sha256 mismatch/)
    await writeFile(result.manifest, '{}')
    await assert.rejects(prepareNodeRuntime({ ...check, check: true }), /manifest differs/)
    const windowsManifest = join(root, 'windows.json')
    await writeFile(windowsManifest, JSON.stringify({ version: options.version, sha256, platform: 'win32', arch: 'arm64', source: 'fixture', signature: 'fixture', license: 'fixture' }))
    const windowsOptions = { ...options, manifest: windowsManifest, platform: 'win32', arch: 'arm64', destination: join(root, 'windows') }
    const windows = await prepareNodeRuntime(windowsOptions)
    assert.equal(windows.executable, join(root, 'windows', 'node.exe'))
    const { source: _windowsSource, ...windowsCheck } = windowsOptions
    await prepareNodeRuntime({ ...windowsCheck, check: true })
  } finally { await rm(root, { recursive: true, force: true }) }
})
