import test from 'node:test'
import assert from 'node:assert/strict'
import { nativeWorkspaceArguments } from '../../scripts/native-dev-runtime.mjs'
const paths = ['--read-only-entry', '/isolated/host.mjs', '--read-only-user-data', '/isolated/profile', '--read-only-sdk-agent-dir', '/isolated/sdk', '--read-only-runtime-entry', '/isolated/rpc.mjs']
test('helper paths never turn diagnostics into interactive work', () => {
  assert.deepEqual(nativeWorkspaceArguments([], { nodePtyRoot: '/private/pty' }).argv, [])
  assert.throws(() => nativeWorkspaceArguments(['--interactive']))
  assert.throws(() => nativeWorkspaceArguments([...paths, '--probe-only']))
  assert.throws(() => nativeWorkspaceArguments(['--binary', 'relative']))
  assert.throws(() => nativeWorkspaceArguments(['--interactive', ...paths, '--interactive']))
})
test('complete explicit workspace preserves arguments and only then enables configured helpers', () => {
  assert.deepEqual(nativeWorkspaceArguments(['--interactive', ...paths], { nodePtyRoot: '/private/pty' }).argv,
    ['--interactive', ...paths, '--node-pty-root', '/private/pty'])
  assert.deepEqual(nativeWorkspaceArguments(paths, { nodePtyRoot: '/private/pty' }).argv, paths)
})
