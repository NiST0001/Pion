import test from 'node:test'
import assert from 'node:assert/strict'
import { parseMigrationCliOptions } from '../../scripts/native-data-migration.mjs'

const adapter = '/explicit/built/migration.mjs'
const flags = ['--adapter-module', adapter]

test('migration CLI preserves lightweight mode without capture configuration', () => {
  assert.deepEqual(parseMigrationCliOptions(flags), { adapterModule: adapter, factoryOptions: {} })
})

test('migration CLI binds both explicit capture roots in trusted factory options', () => {
  assert.deepEqual(parseMigrationCliOptions([...flags,
    '--capture-source-profile', '/migration/source', '--capture-sessions-root', '/sdk-data/sessions']), {
    adapterModule: adapter,
    factoryOptions: { captureSourceProfile: '/migration/source', captureSessionsRoot: '/sdk-data/sessions' }
  })
})

test('migration CLI rejects incomplete capture pairs, unknown and duplicate flags', () => {
  for (const argv of [
    [...flags, '--capture-source-profile', '/source'],
    [...flags, '--capture-sessions-root', '/sessions'],
    [...flags, '--capture-source-profile'],
    [...flags, '--capture-credentials-root', '/credentials'],
    [...flags, '--adapter-module', adapter]
  ]) assert.throws(() => parseMigrationCliOptions(argv))
})

test('migration CLI rejects relative, aliased and root paths before loading any adapter', () => {
  for (const path of ['relative', '/source/../source', '/source/', '/', '/source\0tail']) {
    assert.throws(() => parseMigrationCliOptions([...flags, '--capture-source-profile', path, '--capture-sessions-root', '/sessions']))
  }
  assert.throws(() => parseMigrationCliOptions(['--adapter-module', '/explicit/source.ts']))
})

test('migration CLI refuses equal or overlapping profile/session roots', () => {
  for (const [source, sessions] of [['/source', '/source'], ['/source', '/source/sessions'], ['/history/profile', '/history']]) {
    assert.throws(() => parseMigrationCliOptions([...flags, '--capture-source-profile', source, '--capture-sessions-root', sessions]), /overlap/)
  }
})
