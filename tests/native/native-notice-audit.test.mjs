import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { verifyNativeLicenseEvidence } from '../../scripts/native-license.mjs'

const sha256 = bytes => createHash('sha256').update(bytes).digest('hex')
const text = path => readFileSync(new URL(`../../${path}`, import.meta.url))

// A synthetic snapshot exercises the byte gate only. It is not a package receipt.
function snapshot(extra, refs) {
  const files = [], bytes = new Map()
  const add = (path, component, value) => {
    files.push({ path, component }); bytes.set(path, value)
    return { path, sha256: sha256(value) }
  }
  const metadata = (name, value) => add(`metadata/${name}.json`, 'metadata', Buffer.from(JSON.stringify(value)))
  const cargo = { ecosystem: 'cargo', version: '0.1.0', declared: 'MIT', selected: 'MIT', checksum: '0'.repeat(64), sources: [], files: [] }
  const rootNotice = { ...add('licenses/pion.txt', 'license', text('LICENSE')), license: 'MIT' }
  const target = { platform: 'linux', arch: 'x64' }
  const components = [{ ...cargo, name: 'test-dependency', id: 'test-dependency', notices: [rootNotice] }]
  if (extra) components.push({ ...cargo, notices: [rootNotice], ...extra, id: extra.name, ...refs(add) })
  metadata('license-evidence', { schemaVersion: 1, target, components })
  metadata('rust-dependencies', [{ name: 'test-dependency', version: cargo.version, license: cargo.declared, checksum: cargo.checksum }])
  metadata('production-dependencies', [])
  return { bytes, verify: () => verifyNativeLicenseEvidence({ ...target, files }, bytes, { sha256, packagePath: path => path }) }
}

test('the local GPUI WGPU fork needs both notice files and validates their actual bytes', () => {
  const fork = { ecosystem: 'project', name: 'gpui-pre-wgpu', version: '0.3.10', declared: 'Apache-2.0', selected: 'Apache-2.0' }
  const assemble = includeMicrosoft => snapshot(fork, add => {
    const notices = [{ ...add('licenses/gpui-apache.txt', 'license', text('native/gpui-wgpu/LICENSE-APACHE')), license: 'Apache-2.0' }]
    if (includeMicrosoft) notices.push({ ...add('licenses/ms.txt', 'license', text('native/licenses/assets/microsoft-terminal-MIT.txt')), license: 'MIT', supplemental: true })
    return { notices }
  })
  assert.throws(() => assemble(false).verify(), /missing pinned notice.*Microsoft Terminal/)
  const fixture = assemble(true)
  assert.equal(fixture.verify().release, 'blocked')
  fixture.bytes.set('licenses/ms.txt', Buffer.from('substituted text'))
  assert.throws(fixture.verify, /Invalid evidence bytes: licenses\/ms.txt/)
})

test('WLR layer-shell file terms are separate from the crate MIT notice', () => {
  const wlr = { name: 'wayland-protocols-wlr', version: '0.3.12' }
  assert.throws(snapshot(wlr, () => ({})).verify, /missing layer-shell attribution/)
  const fixture = snapshot(wlr, add => ({
    attributions: [add('licenses/layer-shell.txt', 'license', text('native/licenses/assets/wayland-wlr-layer-shell-copyright.txt'))],
  }))
  assert.equal(fixture.verify().release, 'blocked')
})

test('Plasma scope stays blocked even with a supplied crate MIT notice', () => {
  const fixture = snapshot({ name: 'wayland-protocols-plasma', version: '0.3.12' }, () => ({}))
  assert.throws(fixture.verify, /unresolved redistribution scope.*KDE blur XML/)
})

test('Linux GPUI uses only the Wayland background effect for blur', () => {
  for (const path of ['gpui-linux/Cargo.toml', 'gpui/Cargo.lock', 'gpui-linux/src/linux/wayland/client.rs', 'gpui-linux/src/linux/wayland/window.rs']) {
    assert.doesNotMatch(text('native/' + path).toString(), /wayland[-_]protocols[-_]plasma|org_kde_kwin_blur/)
  }
  assert.match(text('native/gpui-linux/src/linux/wayland/window.rs').toString(), /effect\.set_blur_region/)
  assert.equal(snapshot({ name: 'gpui-pre-linux', version: '0.3.10' }, () => ({})).verify().release, 'blocked')
})
