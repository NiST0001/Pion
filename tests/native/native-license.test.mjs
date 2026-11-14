import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { verifyNativeLicenseEvidence } from '../../scripts/native-license.mjs'

const sha256 = bytes => createHash('sha256').update(bytes).digest('hex')
const packagePath = path => { if (typeof path !== 'string' || path.split('/').some(p => !p || p === '.' || p === '..')) throw Error('path'); return path }
function fixture(declared = 'MIT', selected = declared) {
  const snapshots = new Map()
  const files = []
  const put = (path, component, value) => {
    const bytes = Buffer.from(typeof value === 'string' ? value : JSON.stringify(value))
    snapshots.set(path, bytes); files.push({ path, component, sha256: sha256(bytes) })
    return { path, sha256: sha256(bytes) }
  }
  const notice = put('licenses/mit.txt', 'license', 'MIT license full text fixture')
  put('bin/pion', 'gpui', 'binary fixture')
  const cargo = { id: 'crate', ecosystem: 'cargo', name: 'crate', version: '1', checksum: 'a'.repeat(64), declared, selected, files: ['bin/pion'], notices: [{ license: selected, ...notice }], sources: [] }
  const doc = { schemaVersion: 1, target: { platform: 'linux', arch: 'x64' }, components: [cargo] }
  put('metadata/license-evidence.json', 'metadata', doc)
  put('metadata/rust-dependencies.json', 'metadata', [{ name: cargo.name, version: cargo.version, license: declared, checksum: cargo.checksum }])
  put('metadata/production-dependencies.json', 'metadata', [])
  const plan = { platform: 'linux', arch: 'x64', files }
  const sync = () => snapshots.set('metadata/license-evidence.json', Buffer.from(JSON.stringify(doc)))
  const verify = () => { sync(); return verifyNativeLicenseEvidence(plan, snapshots, { sha256, packagePath }) }
  return { plan, snapshots, doc, cargo, put, verify }
}

test('MIT evidence and declared OR branch', () => {
  assert.equal(fixture().verify().status, 'license-evidence-checked')
  const f = fixture('MIT OR Apache-2.0', 'MIT')
  assert.equal(f.verify().release, 'blocked')
  const dual = fixture('GPL-3.0-only OR Apache-2.0', 'Apache-2.0')
  assert.equal(dual.verify().release, 'blocked')
})
test('notice, conjunction, and unknown license fail closed', () => {
  const missing = fixture(); missing.cargo.notices = []; assert.throws(missing.verify, /notice/i)
  const and = fixture('MIT AND Apache-2.0', 'MIT'); assert.throws(and.verify, /branch/i)
  const unknown = fixture('MIT-fake', 'MIT-fake'); assert.throws(unknown.verify, /Unsupported/)
  const both = fixture('MIT OR Apache-2.0', 'MIT AND Apache-2.0'); assert.throws(both.verify, /branch/i)
})
test('bad evidence hash and MPL obligations fail', () => {
  const bad = fixture(); bad.cargo.notices[0].sha256 = '0'.repeat(64); assert.throws(bad.verify, /evidence bytes/i)
  const mpl = fixture('MPL-2.0'); assert.throws(mpl.verify, /MPL source/)
})
test('coverage and dependency identity required', () => {
  const uncovered = fixture(); uncovered.put('assets/font.ttf', 'asset', 'font'); assert.throws(uncovered.verify, /Uncovered|Unselected/)
  const unknown = fixture(); unknown.snapshots.set('metadata/production-dependencies.json', Buffer.from(JSON.stringify([{ name: 'unknown', version: '1', license: 'MIT' }]))); assert.throws(unknown.verify, /Unknown dependency/)
})
test('NCSA conjunction cannot be dropped and valid UTF-8 text is required', () => {
  assert.throws(fixture('(MIT OR Apache-2.0) AND NCSA', 'MIT').verify, /branch/)
  const bad = fixture(); const path = bad.cargo.notices[0].path
  bad.snapshots.set(path, Buffer.from([0xff])); bad.cargo.notices[0].sha256 = sha256(bad.snapshots.get(path))
  assert.throws(bad.verify, /UTF-8/)
})
test('package ownership, Node identity, font disguise, and MPL notice reuse are rejected', () => {
  const npm = fixture(), root = 'service/node_modules/pkg/'
  npm.put(root + 'package.json', 'sdk', { name: 'pkg', version: '1', license: 'MIT' })
  npm.put(root + 'code.js', 'sdk', 'code fixture')
  npm.cargo.files.push(root + 'package.json', root + 'code.js')
  npm.snapshots.set('metadata/production-dependencies.json', Buffer.from(JSON.stringify([{ name: 'pkg', version: '1', license: 'MIT' }])))
  const component = { ...npm.cargo, id: 'pkg', ecosystem: 'npm', name: 'pkg', files: [] }; npm.doc.components.push(component)
  assert.throws(npm.verify, /manifest owner/)
  component.files.push(root + 'package.json'); assert.throws(npm.verify, /SDK file owner/)
  component.files.push(root + 'code.js'); assert.equal(npm.verify().release, 'blocked')
  const node = fixture(); node.put('node/bin/node', 'node', 'node fixture'); node.cargo.files.push('node/bin/node')
  node.plan.node = { version: '1', modules: '1', platform: 'linux', arch: 'x64', sha256: sha256(Buffer.from('node fixture')) }
  node.doc.components.push({ ...node.cargo, id: 'runtime', ecosystem: 'runtime', name: 'unrelated', identity: node.plan.node })
  assert.throws(node.verify, /Node runtime identity/)
  const font = fixture(); font.put('service/disguised.bin', 'service', 'OTTO font fixture'); assert.throws(font.verify, /asset\/font/)
  const mpl = fixture('MPL-2.0'), source = mpl.cargo.notices[0]
  mpl.cargo.sources.push({ path: source.path, sha256: source.sha256 })
  mpl.cargo.sourceOffer = mpl.put('licenses/OFFER.txt', 'license', 'Source: ' + source.path)
  assert.throws(mpl.verify, /MPL source identity/)
})
test('known unresolved scope remains blocked and supplemental notices preserve selected obligations', () => {
  const blocked = fixture(); blocked.cargo.name = 'libfuzzer-sys'; blocked.cargo.version = '0.4.13'
  assert.throws(blocked.verify, /Unresolved upstream scope/)
  const f = fixture('Apache-2.0'); const extra = f.put('licenses/shader-mit.txt', 'license', 'supplemental MIT fixture')
  f.cargo.notices.push({ license: 'MIT', supplemental: true, ...extra })
  assert.equal(f.verify().release, 'blocked')
  f.cargo.notices.shift(); assert.throws(f.verify, /Missing notice/)
})
test('blocked asset digest rejected regardless of component', () => {
  const f = fixture(); const bytes = f.snapshots.get('bin/pion')
  assert.throws(() => verifyNativeLicenseEvidence(f.plan, f.snapshots, { packagePath, sha256: input => input === bytes ? 'b3bd4b344a10dc351ac42574129686d80bd013b0a0077a6aa52d1345f55531fe' : sha256(input) }), /Blocked synthetic/)
})
