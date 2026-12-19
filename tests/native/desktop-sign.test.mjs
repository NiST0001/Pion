// Temporary staging layouts, synthetic headers and a recording runner only. No OS tools.
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { runDesktopSign } from '../../scripts/desktop-sign/sign.mjs'

const identity = 'Developer ID Application: Example Team (TEST000001)'
const codesign = '/usr/bin/codesign'
const xcrun = '/usr/bin/xcrun'

function fixture(t, platform) {
  const stage = mkdtempSync(join(tmpdir(), 'Oneiron 签名 '))
  t.after(() => rmSync(stage, { recursive: true, force: true }))
  const put = (name, contents = '', mode = 0o644) => {
    const path = join(stage, name)
    mkdirSync(dirname(path), { recursive: true })
    writeFileSync(path, contents, { mode })
    return path
  }
  const calls = []
  const invoke = (argv, status = 'Accepted') => runDesktopSign(argv, { platform, run(tool, args) {
    calls.push([tool, ...args])
    if (args[0] === 'notarytool') return JSON.stringify({ id: 'mock-submission', status })
  } })
  return { stage, put, calls, invoke }
}

test('Windows signs only staged first-party PE files and the separately selected setup, then verifies each', t => {
  const { stage, put, calls, invoke } = fixture(t, 'win32')
  put('Oneiron.iss')
  const app = put('oneiron/bin/oneiron.exe')
  const dll = put('oneiron/bin/owned.dll')
  put('oneiron/node/node.exe')
  put('oneiron/service/node_modules/node-pty/prebuilds/win32-x64/conpty/conpty.dll')
  put('oneiron/bin/NOTICE')
  const media = put('Oneiron-1.2.3-windows-x64-setup.exe')
  const target = ['--stage', stage]
  assert.equal(invoke(target).dryRun, true)
  assert.throws(() => invoke([...target, '--execute', '--identity', 'Example']), /timestamp/)
  assert.throws(() => invoke([...target, '--pfx', 'unused']), /pfx/)
  assert.equal(calls.length, 0)
  const flags = ['--identity', 'Example', '--timestamp', 'https://tsa.invalid', '--execute']
  const result = invoke([...target, ...flags])
  assert.equal(result.release, 'blocked')
  assert.deepEqual(calls, result.commands)
  assert.deepEqual(calls.filter(c => c[1] === 'sign').map(c => c.at(-1)).sort(), [app, dll].sort())
  invoke(['--media', media, ...flags])
  assert.equal(calls.length, 6)
  assert.equal(calls.at(-1).at(-1), media)
  for (let i = 0; i < calls.length; i += 2) {
    const file = calls[i].at(-1)
    assert.deepEqual(calls[i], ['signtool.exe', 'sign', '/s', 'My', '/n', 'Example', '/fd', 'SHA256', '/tr', 'https://tsa.invalid', '/td', 'SHA256', file])
    assert.deepEqual(calls[i + 1], ['signtool.exe', 'verify', '/pa', '/all', '/v', file])
  }
})

test('macOS plans a native launcher, signs Mach-O payloads inside out and grants JIT only to Node', t => {
  const { stage, put, calls, invoke } = fixture(t, 'darwin')
  const name = 'image/Oneiron.app', root = `${name}/Contents/Resources/oneiron`
  const bytes = Buffer.from('cffaedfe0c000001', 'hex')
  const launcher = put(`${name}/Contents/MacOS/oneiron-launcher`, '#!/bin/sh\n', 0o755)
  const gpui = put(`${name}/Contents/MacOS/Oneiron`, bytes, 0o755)
  const node = put(`${root}/node/bin/node`, bytes, 0o755)
  const pty = `${root}/service/node_modules/node-pty/prebuilds/darwin-arm64`
  const addon = put(`${pty}/pty.node`, bytes), helper = put(`${pty}/spawn-helper`, bytes, 0o755)
  const lib = put(`${root}/runtime-assets/stage2/postgres/lib/vector.so`, bytes)
  put(`${root}/service/agent-runtime.mjs`, '#!/usr/bin/env node\n', 0o755)
  const args = ['--stage', stage, '--identity', identity]
  const plan = invoke(args)
  assert.equal(plan.dryRun, true)
  assert.equal(calls.length, 0)
  assert.equal(readFileSync(launcher, 'utf8'), '#!/bin/sh\n')
  invoke([...args, '--execute'])
  assert.deepEqual(calls, plan.commands)
  assert.deepEqual(calls[0].slice(0, 4), [xcrun, 'clang', '-arch', 'arm64'])
  assert.equal(calls[0].at(-1), launcher)
  const signs = calls.filter(c => c[1] === '--force')
  assert.deepEqual(signs.slice(0, -2).map(c => c.at(-1)).sort(), [node, addon, helper, lib].sort())
  const app = join(stage, name)
  assert.deepEqual(signs.slice(-2).map(c => c.at(-1)), [gpui, app])
  assert.deepEqual(signs.filter(c => c.includes('--entitlements')).map(c => c.at(-1)), [node])
  for (const command of signs) {
    assert.deepEqual(command.slice(0, 7), [codesign, '--force', '--timestamp', '--sign', identity, '--options', 'runtime'])
    assert.ok(!command.includes('--deep'))
  }
  assert.deepEqual(calls.at(-1), [codesign, '--verify', '--strict', '--verbose=2', '--deep', app])
})

test('DMG signing, upload consent and staple-only recovery are independent; only Accepted advances', t => {
  const { put, calls, invoke } = fixture(t, 'darwin')
  const dmg = put('Oneiron-1.2.3-macos-arm64.dmg')
  const media = ['--media', dmg]
  const submit = [...media, '--notarize', '--keychain-profile', 'Oneiron Test']
  const plan = invoke(submit)
  assert.ok(plan.dryRun)
  assert.throws(() => invoke([...media, '--notarize', '--execute']), /keychain-profile/)
  assert.throws(() => invoke([...media, '--identity', '-', '--execute']), /Developer ID/)
  assert.throws(() => invoke([...submit, '--password', 'unused']), /password/)
  assert.throws(() => invoke([...submit, '--identity', identity, '--execute']))
  assert.throws(() => runDesktopSign([...submit, '--execute'], { platform: 'win32', run: assert.fail }), /目标系统/)
  assert.equal(calls.length, 0)
  invoke([...media, '--identity', identity, '--execute'])
  assert.deepEqual(calls.splice(0), [[codesign, '--force', '--timestamp', '--sign', identity, dmg], [codesign, '--verify', '--strict', '--verbose=2', dmg]])
  assert.throws(() => invoke([...submit, '--execute'], 'Invalid'), /mock-submission: Invalid/)
  assert.deepEqual(calls.splice(0), plan.commands.slice(0, 2))
  const result = invoke([...submit, '--execute'])
  assert.equal(result.notarization.id, 'mock-submission')
  assert.deepEqual(calls.splice(0), plan.commands)
  assert.deepEqual(plan.commands.slice(1), [
    [xcrun, 'notarytool', 'submit', dmg, '--keychain-profile', 'Oneiron Test', '--wait', '--output-format', 'json'],
    [xcrun, 'stapler', 'staple', dmg], [xcrun, 'stapler', 'validate', dmg]
  ])
  invoke([...media, '--staple', '--execute'])
  assert.deepEqual(calls, plan.commands.filter(c => c[1] !== 'notarytool'))
})
