import { verifyKnownNativeNotices } from './native-notice-audit.mjs'

// Candidate evidence is a consistency check; it is not a legal or release approval.
const allowed = new Set(['MIT', 'MIT-0', '0BSD', 'Apache-2.0', 'ISC', 'BSD-2-Clause', 'BSD-3-Clause', 'Zlib', 'BSL-1.0', 'Unicode-3.0', 'Unicode-DFS-2016', 'CC0-1.0', 'OFL-1.1', 'CDLA-Permissive-2.0', 'MPL-2.0', 'NCSA'])
const blockedAsset = 'b3bd4b344a10dc351ac42574129686d80bd013b0a0077a6aa52d1345f55531fe'
const coveredKinds = new Set(['gpui', 'node', 'sdk', 'service', 'native-module', 'asset'])
const fail = message => { throw new Error(`License evidence: ${message}`) }
const text = value => typeof value === 'string' && value.trim().length > 0
const checksum = value => typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)

// GPL family identifiers may occur in a declared alternative, never in a selected branch.
function expression(input, declaration = false) {
  if (!text(input)) fail('SPDX expression required')
  const tokens = input.match(/[A-Za-z0-9.+-]+|[()/]|\S/g) || []
  if (tokens.length > 1024) fail('SPDX token budget exceeded')
  let i = 0
  const merge = (a, b) => {
    if (a.length * b.length > 4096) fail('SPDX branch budget exceeded')
    return a.flatMap(x => b.map(y => [...new Set([...x, ...y])].sort()))
  }
  function primary(depth) {
    if (depth > 64) fail('SPDX depth budget exceeded')
    if (tokens[i] === '(') {
      i++; const value = or(depth + 1)
      if (tokens[i++] !== ')') fail('Unclosed SPDX expression')
      return value
    }
    const id = tokens[i++]
    const deferred = declaration && /^(?:GPL|LGPL)-(?:2\.0|2\.1|3\.0)-(?:only|or-later)$/.test(id || '')
    if (!allowed.has(id) && !deferred) fail(`Unsupported SPDX identifier: ${id}`)
    let atom = id
    if (tokens[i] === 'WITH') {
      i++
      if (id !== 'Apache-2.0' || tokens[i++] !== 'LLVM-exception') fail('Unsupported SPDX exception')
      atom += ' WITH LLVM-exception'
    }
    return [[atom]]
  }
  function and(depth) {
    let value = primary(depth)
    while (tokens[i] === 'AND') { i++; value = merge(value, primary(depth)) }
    return value
  }
  function or(depth) {
    let value = and(depth)
    while (tokens[i] === 'OR' || tokens[i] === '/') {
      i++; value = value.concat(and(depth))
      if (value.length > 4096) fail('SPDX branch budget exceeded')
    }
    return value
  }
  const result = or(0)
  if (i !== tokens.length) fail('Invalid SPDX expression')
  return result
}
const key = atoms => [...atoms].sort().join('\0')

export function verifyNativeLicenseEvidence(plan, snapshots, { sha256, packagePath }) {
  if (!plan || !Array.isArray(plan.files) || !(snapshots instanceof Map) || typeof sha256 !== 'function' || typeof packagePath !== 'function') fail('Invalid inputs')
  const files = new Map()
  for (const file of plan.files) {
    packagePath(file.path)
    if (file.path.startsWith('service/node_modules/') && file.component !== 'sdk') fail('Package component identity required')
    if (files.has(file.path)) fail('Duplicate candidate file')
    files.set(file.path, file)
    const bytes = snapshots.get(file.path)
    if (!Buffer.isBuffer(bytes)) fail(`Missing candidate bytes: ${file.path}`)
    if (sha256(bytes) === blockedAsset) fail('Blocked synthetic asset')
    const head = bytes.subarray(0, 1024), signature = head.subarray(0, 4).toString('hex')
    if (/\.(?:ttf|otf|ttc|woff2?|eot|pf[ab]|png|jpe?g|gif|webp|bmp|ico|icns|svg)$/i.test(file.path)
      || ['00010000', '4f54544f', '74746366', '774f4646', '774f4632', '89504e47', '47494638', '00000100', '69636e73'].includes(signature)
      || signature.startsWith('ffd8ff') || (signature === '52494646' && head.subarray(8, 12).toString() === 'WEBP')
      || /^\s*(?:<\?xml[^>]*>\s*)?<svg\b/i.test(head.toString('utf8'))) fail('Unselected standalone asset/font bytes')
  }
  function json(path) {
    if (files.get(path)?.component !== 'metadata') fail(`Missing metadata: ${path}`)
    try { return JSON.parse(snapshots.get(path).toString('utf8')) } catch { fail(`Invalid JSON: ${path}`) }
  }
  function evidence(ref, plainText = true) {
    if (!ref || !text(ref.path) || !checksum(ref.sha256)) fail('Invalid evidence reference')
    packagePath(ref.path)
    const file = files.get(ref.path)
    const bytes = snapshots.get(ref.path)
    if (!ref.path.startsWith('licenses/') || file?.component !== 'license' || !Buffer.isBuffer(bytes) || sha256(bytes) !== ref.sha256 || !bytes.length) fail(`Invalid evidence bytes: ${ref.path}`)
    if (!plainText) return bytes
    let value
    try { value = new TextDecoder('utf-8', { fatal: true }).decode(bytes) } catch { fail('Invalid UTF-8 evidence text') }
    if (!value.trim()) fail('Empty evidence text')
    return value
  }
  const doc = json('metadata/license-evidence.json')
  if (doc?.schemaVersion !== 1 || doc.target?.platform !== plan.platform || doc.target?.arch !== plan.arch || !Array.isArray(doc.components) || !doc.components.length) fail('Evidence target/components mismatch')
  const ids = new Set(), coverage = new Set()
  for (const c of doc.components) {
    if (!c || !text(c.id) || ids.has(c.id) || !['cargo', 'npm', 'runtime', 'project', 'asset'].includes(c.ecosystem) || !text(c.name) || !text(c.version) || !Array.isArray(c.files) || !Array.isArray(c.notices) || !Array.isArray(c.sources)) fail('Invalid component')
    ids.add(c.id)
    // Known unresolved third-party scope stays excluded, even when a caller supplies a generic MIT file.
    if (c.ecosystem === 'cargo' && ((c.name === 'libfuzzer-sys' && c.version === '0.4.13') || (c.name === 'cbindgen' && c.version === '0.28.0')
      || (c.version === '0.3.2' && /^objc2-(?:app-kit|cloud-kit|core-data|core-foundation|core-graphics|core-image|core-text|core-video|foundation|io-surface|metal|quartz-core|security|ui-kit|user-notifications)$/.test(c.name)))) fail(`Unresolved upstream scope: ${c.name}@${c.version}`)
    if (c.ecosystem === 'cargo' && !checksum(c.checksum)) fail('Cargo checksum required')
    const declared = expression(c.declared, true), selected = expression(c.selected)
    if (selected.length !== 1 || !declared.some(branch => key(branch) === key(selected[0]))) fail(`Selected branch mismatch: ${c.id}`)
    for (const path of c.files) {
      packagePath(path)
      if (!coveredKinds.has(files.get(path)?.component)) fail(`Invalid covered file: ${path}`)
      coverage.add(path)
    }
    const notices = new Set()
    for (const notice of c.notices) {
      if (!notice || typeof notice.license !== 'string') fail('Notice license mismatch')
      const atom = expression(notice.license)
      if (atom.length !== 1 || atom[0].length !== 1 || (!selected[0].includes(notice.license) && notice.supplemental !== true)) fail('Notice license mismatch')
      evidence(notice)
      if (selected[0].includes(notice.license)) notices.add(notice.license)
    }
    if (selected[0].some(atom => !notices.has(atom))) fail(`Missing notice: ${c.id}`)
    if (c.attributions !== undefined) {
      if (!Array.isArray(c.attributions)) fail('Invalid file-level attributions')
      for (const ref of c.attributions) evidence(ref)
    }
    verifyKnownNativeNotices(c, plan.platform)
    for (const source of c.sources) evidence(source, false)
    if (c.sourceOffer !== undefined) evidence(c.sourceOffer)
    if (selected[0].includes('MPL-2.0')) {
      if (!c.sources.length || !c.sourceOffer) fail('MPL source and offer required')
      const noticePaths = new Set([...c.notices, ...(c.attributions ?? [])].map(notice => notice.path))
      if (c.sources.some(source => !source.path.startsWith('licenses/sources/') || source.path === c.sourceOffer.path
        || noticePaths.has(source.path) || files.get(source.path)?.version !== c.version)) fail('MPL source identity required')
      if (c.ecosystem !== 'cargo' || !c.sources.some(source => source.sha256 === c.checksum && source.path.endsWith('.crate')
        && snapshots.get(source.path)?.subarray(0, 2).toString('hex') === '1f8b')) fail('MPL checksum-matched registry source archive required')
      const offer = evidence(c.sourceOffer)
      if (c.sources.some(source => !offer.includes(source.path))) fail('MPL offer must reference source paths')
    }
  }
  for (const file of plan.files) {
    if (coveredKinds.has(file.component) && !coverage.has(file.path)) fail(`Uncovered candidate file: ${file.path}`)
    if (file.component === 'asset') fail('No bundled assets or fonts selected for this baseline')
    if (file.component === 'node' && !doc.components.some(c => c.ecosystem === 'runtime' && c.name === 'node'
      && c.declared === 'MIT' && c.version === plan.node?.version && c.files.includes(file.path)
      && ['version', 'modules', 'platform', 'arch', 'sha256'].every(key => c.identity?.[key] === plan.node?.[key])
      && c.identity?.sha256 === sha256(snapshots.get(file.path)))) fail('Selected Node runtime identity required')
  }
  const rust = json('metadata/rust-dependencies.json'), npm = json('metadata/production-dependencies.json')
  if (!Array.isArray(rust) || !rust.length || !Array.isArray(npm)) fail('Dependency inventories required')
  function matches(dep, ecosystem) {
    if (!dep || !text(dep.name) || !text(dep.version) || !text(dep.license) || (ecosystem === 'cargo' && !checksum(dep.checksum))) fail('Invalid dependency identity')
    if (!doc.components.some(c => c.ecosystem === ecosystem && c.name === dep.name && c.version === dep.version && c.declared === dep.license && (ecosystem !== 'cargo' || c.checksum === dep.checksum))) fail(`Unknown dependency: ${dep.name}`)
  }
  for (const dep of rust) matches(dep, 'cargo')
  for (const dep of npm) matches(dep, 'npm')
  const packages = []
  for (const file of plan.files) {
    if (!['sdk', 'native-module'].includes(file.component) || !file.path.endsWith('/package.json')) continue
    let pkg
    try { pkg = JSON.parse(snapshots.get(file.path).toString('utf8')) } catch { fail(`Invalid package.json: ${file.path}`) }
    if (pkg.name === undefined && pkg.version === undefined && ['module', 'commonjs'].includes(pkg.type)) continue
    if (!npm.some(dep => dep.name === pkg.name && dep.version === pkg.version && dep.license === pkg.license)) fail(`Package missing from inventory: ${file.path}`)
    matches(pkg, 'npm')
    const owners = doc.components.filter(c => c.ecosystem === 'npm' && c.name === pkg.name && c.version === pkg.version && c.declared === pkg.license && c.files.includes(file.path))
    if (owners.length !== 1) fail('Package manifest owner mismatch')
    packages.push({ prefix: file.path.slice(0, -'package.json'.length), component: owners[0] })
  }
  packages.sort((a, b) => b.prefix.length - a.prefix.length)
  for (const file of plan.files) {
    if (file.component !== 'sdk') continue
    const owner = packages.find(pkg => file.path.startsWith(pkg.prefix))
    if (!owner || !owner.component.files.includes(file.path)) fail(`SDK file owner mismatch: ${file.path}`)
  }
  return { status: 'license-evidence-checked', release: 'blocked', uncovered: ['actual dependency/link closure', 'source provenance and rights chain', 'legal review', 'signatures', 'target release acceptance'] }
}
