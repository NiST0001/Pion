#!/usr/bin/env node
// Explicit scoped evidence only; no arguments means no filesystem or OS inspection.
import { readlink } from 'node:fs/promises'
import { dirname, isAbsolute, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { absolutePath, checkNativeCandidate, forbiddenComponent, readCandidateFile, sha256 } from './native-package.mjs'
import { retiredUiSource } from './native-dev-runtime.mjs'

const mention = /webview|webkit|chromium|electron|\bwry\b|\bcef\b|iframe|guest|partition/ig
const categories = ['active-native', 'documentation-history', 'deletion-regression', 'electron-comparison']
const evidence = (path, bytes, kind) => ({ path, sha256: sha256(bytes), size: bytes.length, kind })
export function emptyAudit() {
  return { schemaVersion: 2, status: 'pending', release: 'blocked', layers: Object.fromEntries(
    ['source', 'dependencies', 'artifact', 'runtime'].map(name => [name, { status: 'pending', investigated: [], findings: [], uncovered: ['no explicit input'] }])) }
}

/** No whole-repository grep and no comment-based import closure claim. */
export async function auditSources(inputs = []) {
  const layer = { status: 'pending', investigated: [], findings: [], uncovered: ['computed loaders, loader aliases and worker URLs', 'transitive source closure', 'Rust cfg/macros/build scripts', 'configuration/interaction acceptance'] }
  let ts
  for (const item of inputs) {
    if (!categories.includes(item.category)) throw new Error('Explicit source classification required')
    const bytes = await readCandidateFile(absolutePath(item.path))
    layer.investigated.push({ ...evidence(item.path, bytes, item.category), reason: item.reason ?? '' })
    const source = bytes.toString('utf8')
    const mentions = [...new Set(source.match(mention) ?? [])]
    if (mentions.length) layer.findings.push({ path: item.path, category: item.category, kind: 'text-mention-review', mentions })
    if (item.category !== 'active-native') continue
    if (/\.[cm]?[jt]sx?$/.test(item.path)) {
      ts ??= (await import('typescript')).default
      const ast = ts.createSourceFile(item.path, source, ts.ScriptTarget.Latest, true)
      if (ast.parseDiagnostics.length) throw new Error(`Source syntax unavailable: ${item.path}`)
      function visit(node) {
        let specifier
        if (ts.isImportDeclaration(node) && !node.importClause?.isTypeOnly || ts.isExportDeclaration(node) && !node.isTypeOnly) {
          specifier = node.moduleSpecifier
        } else if (ts.isImportEqualsDeclaration(node) && !node.isTypeOnly && ts.isExternalModuleReference(node.moduleReference)) {
          specifier = node.moduleReference.expression
        } else if (ts.isCallExpression(node)) {
          const callee = node.expression
          if (callee.kind === ts.SyntaxKind.ImportKeyword || ts.isIdentifier(callee) && callee.text === 'require' ||
            ts.isPropertyAccessExpression(callee) && callee.name.text === 'resolve' &&
            (ts.isIdentifier(callee.expression) && callee.expression.text === 'require' ||
              ts.isMetaProperty(callee.expression) && callee.expression.keywordToken === ts.SyntaxKind.ImportKeyword)) {
            specifier = node.arguments[0]
          }
        }
        if (specifier && ts.isStringLiteralLike(specifier)) {
          const id = specifier.text
          if (forbiddenComponent(id) || retiredUiSource(id) || id.startsWith('.') && retiredUiSource(resolve(dirname(item.path), id))) {
            layer.status = 'fail'
            layer.findings.push({ path: item.path, category: item.category, kind: 'active-forbidden-import', dependency: id })
          }
        }
        ts.forEachChild(node, visit)
      }
      visit(ast)
    } else layer.findings.push({ path: item.path, kind: 'non-JS-source-needs-platform-review' })
  }
  return layer
}

/** Cargo metadata must be an explicit pre-collected --locked metadata snapshot.
 * Only explicit production manifests are dependencies; comparison snapshots are historical context.
 */
export async function auditDependencies({ cargoMetadata, productionManifests = [], comparisonManifests = [] } = {}) {
  const layer = { status: 'pending', investigated: [], findings: [], uncovered: ['platform linker/system libraries', 'unmaterialized optional/dynamic dependencies', 'snapshot collection provenance'] }
  if (cargoMetadata) {
    const bytes = await readCandidateFile(absolutePath(cargoMetadata))
    layer.investigated.push(evidence(cargoMetadata, bytes, 'cargo-metadata-snapshot'))
    const cargo = JSON.parse(bytes.toString('utf8'))
    if (!Array.isArray(cargo.packages) || !Array.isArray(cargo.resolve?.nodes)) throw new Error('Cargo package/features resolve snapshot required')
    for (const node of cargo.resolve.nodes) {
      const pkg = cargo.packages.find(pkg => pkg.id === node.id)
      if (!pkg || !Array.isArray(node.features)) throw new Error('Incomplete Cargo resolution')
      layer.findings.push({ kind: 'cargo-resolved', name: pkg.name, version: pkg.version, features: node.features, license: pkg.license })
      if (forbiddenComponent(pkg.name) || node.features.some(forbiddenComponent)) layer.status = 'fail'
    }
  } else layer.uncovered.push('Cargo names/features snapshot missing')
  for (const [category, paths] of [['production', productionManifests], ['electron-comparison', comparisonManifests]]) {
    for (const path of paths) {
      const bytes = await readCandidateFile(absolutePath(path))
      layer.investigated.push(evidence(path, bytes, category))
      const pkg = JSON.parse(bytes.toString('utf8'))
      if (typeof pkg.name !== 'string' || typeof pkg.version !== 'string') throw new Error('Node package identity required')
      const fields = ['dependencies', 'optionalDependencies', 'peerDependencies']
      const declarations = Object.fromEntries(fields.map(key => [key, pkg[key] ?? {}]))
      const bundled = pkg.bundleDependencies ?? pkg.bundledDependencies ?? []
      layer.findings.push({ kind: category, name: pkg.name, version: pkg.version, license: pkg.license, ...declarations, bundled })
      const names = [pkg.name, ...(Array.isArray(bundled) ? bundled : [])]
      for (const deps of Object.values(declarations)) for (const [name, spec] of Object.entries(deps)) {
        names.push(name)
        if (typeof spec === 'string' && spec.startsWith('npm:')) names.push(spec.slice(4))
      }
      if (category === 'production' && names.some(forbiddenComponent)) layer.status = 'fail'
    }
  }
  if (!productionManifests.length) layer.uncovered.push('Node production manifests missing')
  return layer
}

export async function auditArtifact(root) {
  const layer = { status: 'pending', investigated: [], findings: [], uncovered: ['compressed/packed/encrypted payload interiors', 'computed loaders', 'binary linker identity/signature and actual target compatibility'] }
  if (!root) { layer.uncovered.push('no explicit candidate'); return layer }
  absolutePath(root)
  const manifestBytes = await readCandidateFile(join(root, 'native-runtime.manifest.json'))
  layer.investigated.push(evidence(join(root, 'native-runtime.manifest.json'), manifestBytes, 'allowlist-manifest'))
  let checked
  try { checked = await checkNativeCandidate(root) }
  catch (error) {
    layer.status = 'fail'
    layer.findings.push({ kind: 'candidate-validation-failed', message: error.message })
    return layer
  }
  for (const file of checked.manifest.files) {
    const bytes = await readCandidateFile(join(root, file.path))
    if (sha256(bytes) !== file.sha256) throw new Error('Candidate changed during audit')
    layer.investigated.push({ ...evidence(join(root, file.path), bytes, file.component), version: file.version, license: file.license, provenance: file.provenance })
    if (forbiddenComponent(file.path)) { layer.status = 'fail'; layer.findings.push({ path: file.path, kind: 'forbidden-component-name' }) }
    const packed = /\.(?:asar|zip|gz|tgz|xz|7z|br|tar|pak|dmg|msi)$/i.test(file.path) ||
      bytes.subarray(0, 4).equals(Buffer.from([0x50, 0x4b, 0x03, 0x04])) ||
      bytes.subarray(0, 2).equals(Buffer.from([0x1f, 0x8b])) ||
      bytes.subarray(0, 6).equals(Buffer.from([0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00]))
    if (packed) layer.findings.push({ path: file.path, kind: 'packed-content-uncovered', required: 'explicit unpacked allowlist and embedded component identity review' })
    const identities = [...new Set(bytes.toString('latin1').match(/Electron Framework|Electron\.app|libchromium|chrome_elf\.dll|WebView2Loader|Microsoft\.Web\.WebView2|WKWebView|libwebkit[^\s\0]{0,64}|libcef|org\.cef/g) ?? [])]
    if (identities.length) { layer.status = 'fail'; layer.findings.push({ path: file.path, kind: 'embedded-forbidden-identity', identities }) }
  }
  return layer
}

/** A supplied snapshot is a record, never proof that a process is still alive.
 * Live mode reads ONLY each explicitly named Linux PID, no process enumeration.
 */
export async function auditRuntime({ snapshots = [], pids = [] } = {}) {
  const layer = { status: 'pending', investigated: [], findings: [], uncovered: ['unobserved child processes', 'loads before/after snapshot', 'all UI/help/OAuth/error paths', 'non-Linux live inspection unavailable'] }
  for (const path of snapshots) {
    const bytes = await readCandidateFile(absolutePath(path))
    const snapshot = JSON.parse(bytes.toString('utf8'))
    if (!Number.isSafeInteger(snapshot.pid) || snapshot.pid < 1 || !snapshot.capturedAt || !Array.isArray(snapshot.mappings) || typeof snapshot.executable !== 'string') throw new Error('Runtime snapshot pid/time/executable/mappings required')
    layer.investigated.push({ ...evidence(path, bytes, 'supplied-process-snapshot'), pid: snapshot.pid, capturedAt: snapshot.capturedAt })
    if ([snapshot.executable, ...snapshot.mappings].some(value => typeof value !== 'string')) throw new Error('Runtime mapping identity must be text')
    for (const identity of [snapshot.executable, ...snapshot.mappings]) if (forbiddenComponent(identity)) {
      layer.status = 'fail'; layer.findings.push({ pid: snapshot.pid, kind: 'forbidden-runtime-mapping', identity })
    }
  }
  for (const pid of pids) {
    if (!Number.isSafeInteger(pid) || pid < 1) throw new Error('Explicit positive PID required')
    if (process.platform !== 'linux') { layer.findings.push({ pid, kind: 'unavailable-live-platform' }); continue }
    // /proc files are virtual (size 0), so intentionally separate from regular candidate IO.
    const { readFile } = await import('node:fs/promises')
    const statBefore = await readFile(`/proc/${pid}/stat`, 'utf8')
    const executable = await readlink(`/proc/${pid}/exe`)
    const maps = await readFile(`/proc/${pid}/maps`)
    const statAfter = await readFile(`/proc/${pid}/stat`, 'utf8')
    const start = text => text.slice(text.lastIndexOf(')') + 2).split(' ')[19]
    if (start(statBefore) !== start(statAfter)) throw new Error('PID incarnation changed')
    layer.investigated.push({ ...evidence(`/proc/${pid}/maps`, maps, 'explicit-live-mappings'), pid, executable,
      startTimeTicks: start(statBefore), capturedAt: new Date().toISOString() })
    if (forbiddenComponent(executable) || forbiddenComponent(maps.toString('utf8'))) {
      layer.status = 'fail'; layer.findings.push({ pid, kind: 'forbidden-runtime-mapping' })
    }
  }
  return layer
}

export async function auditNativeWebview(options = {}) {
  const result = emptyAudit()
  result.layers.source = await auditSources(options.sources)
  result.layers.dependencies = await auditDependencies(options.dependencies)
  result.layers.artifact = await auditArtifact(options.candidate)
  result.layers.runtime = await auditRuntime(options.runtime)
  if (Object.values(result.layers).some(layer => layer.status === 'fail')) result.status = 'fail'
  result.uncovered = ['G7 complete receipt requires reviewed closure/platform/interaction evidence; no automatic signed attestation']
  return result
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const args = process.argv.slice(2)
    if (args.length !== 0 && (args.length !== 2 || args[0] !== '--config' || !isAbsolute(args[1]))) throw new Error('Usage: native-webview-audit.mjs [--config /absolute/audit-input.json]')
    const options = args.length ? JSON.parse((await readCandidateFile(args[1])).toString('utf8')) : {}
    const result = await auditNativeWebview(options)
    console.log(JSON.stringify(result, null, 2))
    if (result.status === 'fail') process.exitCode = 1
  } catch (error) { console.error(error.message); process.exitCode = 1 }
}
