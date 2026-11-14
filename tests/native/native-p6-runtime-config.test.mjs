import assert from 'node:assert/strict'
import { test } from 'node:test'
import { join, parse } from 'node:path'
import { nativeSystemArguments } from '../../scripts/native-dev-runtime.mjs'

const root = join(parse(process.cwd()).root, 'private root')
test('P6 optional runtime arguments preserve exact paths and stay pure', () => {
  assert.deepEqual(nativeSystemArguments({}), [])
  assert.deepEqual(nativeSystemArguments({ nodePtyRoot: root, notificationExecutable: join(root, 'notify-send') }),
    ['--node-pty-root', root, '--notification-executable', join(root, 'notify-send')])
  for (const key of ['nodePtyRoot', 'notificationExecutable']) {
    for (const value of ['relative', '', root + '\0', null]) {
      assert.throws(() => nativeSystemArguments({ [key]: value }))
    }
  }
})
