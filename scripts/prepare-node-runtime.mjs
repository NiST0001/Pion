import { createHash } from 'node:crypto'
import { constants, createReadStream } from 'node:fs'
import { access, chmod, copyFile, lstat, mkdir, readFile, writeFile } from 'node:fs/promises'
import { dirname, isAbsolute, join } from 'node:path'
import { pathToFileURL } from 'node:url'

// Manifest describes the extracted executable, not an archive. Signature and license
// fields record provenance only; release owners must verify them independently.
export async function prepareNodeRuntime(options) {
  const { manifest: manifestPath, version, sha256, platform, arch, destination, source, check = false } = options
  for (const [name, path] of [['manifest', manifestPath], ['destination', destination], ...(!check ? [['source', source]] : [])]) {
    if (typeof path !== 'string' || !isAbsolute(path) || path.includes('\0')) throw new Error(`${name} must be an absolute path`)
  }
  if (check && source !== undefined) throw new Error('--source is only accepted for staging')
  if (!/^v\d+\.\d+\.\d+$/.test(version ?? '') || !/^[a-f0-9]{64}$/.test(sha256 ?? '') ||
      !['linux', 'darwin', 'win32'].includes(platform) || !['x64', 'arm64'].includes(arch)) {
    throw new Error('Explicit version, sha256, platform and arch are required')
  }
  const bytes = await readRegularFile(manifestPath)
  if (bytes.length > 16384) throw new Error('Manifest too large')
  const manifest = JSON.parse(bytes.toString('utf8'))
  const keys = ['version', 'sha256', 'platform', 'arch', 'source', 'signature', 'license']
  if (!manifest || typeof manifest !== 'object' || Array.isArray(manifest) ||
      Object.keys(manifest).length !== keys.length || keys.some((key) => !Object.hasOwn(manifest, key)) ||
      manifest.version !== version || manifest.sha256 !== sha256 || manifest.platform !== platform || manifest.arch !== arch ||
      ['source', 'signature', 'license'].some((key) => typeof manifest[key] !== 'string' || !manifest[key].trim() || manifest[key].length > 4096)) {
    throw new Error('Manifest fields or expected identity do not match')
  }
  const executable = platform === 'win32' ? join(destination, 'node.exe') : join(destination, 'bin', 'node')
  const stagedManifest = join(destination, 'manifest.json')
  if (check) {
    const staged = await readRegularFile(stagedManifest)
    if (!staged.equals(bytes)) throw new Error('Staged manifest differs from expected manifest')
    await verifyExecutable(executable, sha256, platform)
  } else {
    await verifyExecutable(source, sha256, platform)
    await mkdir(dirname(executable), { recursive: true })
    await copyFile(source, executable, constants.COPYFILE_EXCL)
    if (platform !== 'win32') await chmod(executable, 0o755)
    await verifyExecutable(executable, sha256, platform)
    await writeFile(stagedManifest, bytes, { flag: 'wx' })
  }
  return { executable, manifest: stagedManifest }
}

async function readRegularFile(path) {
  const stat = await lstat(path)
  if (!stat.isFile() || stat.size > 16384) throw new Error('Expected a bounded regular file')
  return readFile(path)
}

async function verifyExecutable(path, expected, platform) {
  if (!(await lstat(path)).isFile()) throw new Error('Expected a regular executable file')
  await access(path, platform === 'win32' ? constants.R_OK : constants.R_OK | constants.X_OK)
  const hash = createHash('sha256')
  for await (const chunk of createReadStream(path)) hash.update(chunk)
  if (hash.digest('hex') !== expected) throw new Error('Node executable sha256 mismatch')
}

function parseArgs(args) {
  const names = new Set(['manifest', 'version', 'sha256', 'platform', 'arch', 'destination', 'source'])
  const result = {}
  for (let i = 0; i < args.length; i++) {
    const name = args[i].startsWith('--') ? args[i].slice(2) : ''
    if (name === 'check' && result.check === undefined) { result.check = true; continue }
    if (!names.has(name) || Object.hasOwn(result, name) || !args[i + 1] || args[i + 1].startsWith('--')) throw new Error('Invalid or duplicate argument')
    result[name] = args[++i]
  }
  return result
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const result = await prepareNodeRuntime(parseArgs(process.argv.slice(2)))
    console.log(`Node runtime ${process.argv.includes('--check') ? 'checked' : 'staged'}: ${result.executable}`)
  } catch (error) {
    console.error(`Node runtime preparation failed: ${error.message}`)
    process.exitCode = 1
  }
}
