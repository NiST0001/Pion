import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { chmod, copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

const exec = promisify(execFile)
const source = fileURLToPath(new URL('../../dev.sh', import.meta.url))
async function executable(path, content) { await writeFile(path, content); await chmod(path, 0o700) }
async function nativeTree(root) {
  await mkdir(join(root, 'native/gpui'), { recursive: true })
  await writeFile(join(root, 'native/gpui/Cargo.toml'), '# fixture\n')
  await mkdir(join(root, 'scripts'), { recursive: true })
  await writeFile(join(root, 'scripts/dev-native.mjs'), '// fixture only\n')
}
async function fixture(entry = source) {
  const root = await mkdtemp(join(tmpdir(), 'pion-dev-launcher-'))
  await copyFile(entry, join(root, 'dev.sh'))
  await mkdir(join(root, 'bin'))
  const record = join(root, 'args')
  await executable(join(root, 'bin/node'), '#!/bin/sh\nprintf "%s\\n" "$PWD" "$@" > "$PION_FIXTURE_RECORD"\n')
  return { root, record, env: { PATH: `${root}/bin:/usr/bin:/bin`, HOME: root, PION_FIXTURE_RECORD: record } }
}

test('dev.sh auto-selects the native layout before Electron installation and preserves argument spaces', async () => {
  const { root, record, env } = await fixture()
  try {
    await nativeTree(root)
    await exec('/bin/bash', [join(root, 'dev.sh'), '--binary', '/fixture/path with spaces/native', '--probe-only'], { env })
    assert.deepEqual((await readFile(record, 'utf8')).trimEnd().split('\n'), [
      root, 'scripts/dev-native.mjs', '--binary', '/fixture/path with spaces/native', '--probe-only'
    ])
    await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh'), '--x11'], { env }), /Electron/)
    await rm(join(root, 'scripts/dev-native.mjs'))
    await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh')], { env }), /所选工作树尚无 GPUI/)
    await rm(join(root, 'native'), { recursive: true })
    await assert.rejects(exec('/bin/bash', [join(root, 'dev.sh'), '--binary', '/fixture/native'], { env }), /GPUI 工作树/)
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('native launcher forwards explicit paired catalog paths without enabling business mode', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-native-catalog-launcher-'))
  try {
    await nativeTree(root)
    for (const name of ['dev-native.mjs', 'native-dev-runtime.mjs']) {
      await copyFile(fileURLToPath(new URL(`../../scripts/${name}`, import.meta.url)), join(root, 'scripts', name))
    }
    const record = join(root, 'args')
    const binary = join(root, 'native-fixture')
    await executable(binary, `#!/bin/sh\nprintf '%s\\n' "$@" > '${record}'\n`)
    const config = join(root, 'native/gpui/dev-runtime.local.json')
    const roots = { catalogCodingRoot: '/public coding/./package', catalogAiRoot: '/public ai/root' }
    await writeFile(config, JSON.stringify(roots))
    const launcher = join(root, 'scripts/dev-native.mjs')
    await exec(process.execPath, [launcher, '--binary', binary, '--probe-only'])
    const args = (await readFile(record, 'utf8')).trimEnd().split('\n')
    assert.deepEqual(args.slice(4), ['--catalog-coding-root', roots.catalogCodingRoot, '--catalog-ai-root', roots.catalogAiRoot, '--probe-only'])
    assert.equal(args.includes('--interactive'), false)
    assert.equal(args.includes('--read-only-entry'), false)
    await rm(record)
    await writeFile(config, JSON.stringify({ catalogCodingRoot: '/public/coding' }))
    await assert.rejects(exec(process.execPath, [launcher, '--binary', binary]), /must be paired/)
    await assert.rejects(readFile(record), { code: 'ENOENT' })
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('--branch delegates the source launcher to the actual target worktree launcher', async () => {
  const { root, record, env } = await fixture(process.env.PION_LEGACY_DEV_SCRIPT ?? source)
  try {
    const target = join(root, 'target worktree')
    await nativeTree(target)
    await copyFile(source, join(target, 'dev.sh'))
    await executable(join(root, 'bin/git'), `#!/bin/sh
case "$1" in
  rev-parse) exit 0 ;;
  worktree) printf 'worktree %s\nbranch refs/heads/legacy\n\nworktree %s\nbranch refs/heads/chosen\n' "$HOME" "$PION_FIXTURE_TARGET" ;;
  branch) if [ "$PWD" = "$PION_FIXTURE_TARGET" ]; then printf 'chosen\n'; else printf 'legacy\n'; fi ;;
  show-ref) exit 0 ;;
  *) exit 88 ;;
esac
`)
    await exec('/bin/bash', [join(root, 'dev.sh'), '--branch', 'chosen'], {
      env: { ...env, PION_FIXTURE_TARGET: target }
    })
    assert.deepEqual((await readFile(record, 'utf8')).trimEnd().split('\n'), [target, 'scripts/dev-native.mjs'])
  } finally { await rm(root, { recursive: true, force: true }) }
})
