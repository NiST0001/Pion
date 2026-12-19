import { test } from 'node:test'
import assert from 'node:assert/strict'
import { copyFile, mkdir, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { buildNativeNode, NATIVE_ENTRIES } from '../../scripts/native-dev-runtime.mjs'

async function fixture() {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'pion-native-app-metadata-')))
  try {
    async function put(path, content) {
      await mkdir(dirname(join(root, path)), { recursive: true })
      await writeFile(join(root, path), content)
    }
    await put('package.json', '{"version":"1.2.3"}')
    await put('node_modules/vite/package.json', '{"type":"module"}')
    // A regular worktree-local proxy loads the installed real Vite without an outside symlink.
    const vite = pathToFileURL(await realpath(new URL('../../node_modules/vite/dist/node/index.js', import.meta.url))).href
    await put('node_modules/vite/dist/node/index.js', `export { build } from ${JSON.stringify(vite)}\n`)
    await mkdir(join(root, 'src/shared'), { recursive: true })
    await copyFile(new URL('../../src/shared/app-metadata.ts', import.meta.url), join(root, 'src/shared/app-metadata.ts'))
    for (const [name, path] of Object.entries(NATIVE_ENTRIES)) {
      let code = "import { APP_VERSION } from '../shared/app-metadata'\nexport const version = APP_VERSION\n"
      if (name === 'policy-client') code += 'export function recordPermissionIntent() {}\nexport function takePermissionIntent() {}\n'
      if (name === 'data-migration') code += 'export function createMigrationTool() {}\nexport function createNativeDataMigration() {}\n'
      await put(path, code)
    }
    return { root, put }
  } catch (error) {
    await rm(root, { recursive: true, force: true })
    throw error
  }
}

for (const production of [false, true]) {
  test(`real Vite ${production ? 'production' : 'development'} Node build injects package version without bundling root JSON`, async () => {
    const { root } = await fixture()
    try {
      const stage = await mkdtemp(join(root, 'stage-'))
      const files = await buildNativeNode(root, stage, { production })
      assert.ok(files.includes('policy-client.mjs'))
      assert.equal(files.filter(name => !name.startsWith('oneiron-chunk-')).length, production ? 6 : 3)
      const code = (await Promise.all(files.map(name => readFile(join(stage, 'main', name), 'utf8')))).join('\n')
      assert.match(code, /["']1\.2\.3["']/)
      assert.doesNotMatch(code, /__PION_APP_VERSION__|package\.json/)
    } finally { await rm(root, { recursive: true, force: true }) }
  })
}

test('real Vite development guard still rejects root JSON and other outside-src modules', async () => {
  const { root, put } = await fixture()
  try {
    await put('outside.ts', 'export const value = 1\n')
    for (const path of ['package.json', 'outside.ts']) {
      await put('src/host/agent-sidecar.ts', `import value from '../../${path}'\nconsole.log(value)\n`)
      const stage = await mkdtemp(join(root, 'stage-'))
      await assert.rejects(buildNativeNode(root, stage), /Unexpected module outside the native dev source boundary/)
    }
  } finally { await rm(root, { recursive: true, force: true }) }
})
