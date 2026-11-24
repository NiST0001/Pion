import { lstat, readFile } from 'node:fs/promises'
import { isAbsolute, join } from 'node:path'
import builderUtil from 'builder-util'
import { prepareNodeRuntime } from './prepare-node-runtime.mjs'

// electron-builder shares config between targets. Its default single-job packing
// serializes doPack; concurrent packing would race on extraResources.
const installedResources = new WeakMap()

export async function beforePack(context) {
  const { packager, electronPlatformName: platform, arch: builderArch } = context
  const config = packager?.config
  if (!config || !isAbsolute(packager.projectDir ?? '')) throw new Error('Node runtime: invalid builder context')
  if (config.concurrency?.jobs != null && config.concurrency.jobs > 1) {
    throw new Error('Node runtime: concurrent target packing is unsupported')
  }
  const arch = builderArch === builderUtil.Arch.x64 ? 'x64' : builderArch === builderUtil.Arch.arm64 ? 'arm64' : null
  if (!['linux', 'darwin', 'win32'].includes(platform) || !arch) {
    throw new Error(`Node runtime: unsupported target ${platform}/${builderArch}`)
  }

  const destination = join(packager.projectDir, 'build', 'node-runtime', `${platform}-${arch}`)
  const manifestPath = join(destination, 'manifest.json')
  const stat = await lstat(manifestPath)
  if (!stat.isFile() || stat.size > 16384) throw new Error('Node runtime: expected a bounded regular manifest')
  const manifest = JSON.parse(await readFile(manifestPath, 'utf8'))
  await prepareNodeRuntime({
    manifest: manifestPath,
    version: manifest?.version,
    sha256: manifest?.sha256,
    platform,
    arch,
    destination,
    check: true,
  })

  const existing = config.extraResources == null ? [] : Array.isArray(config.extraResources) ? config.extraResources : [config.extraResources]
  const previous = installedResources.get(config)
  const retained = existing.filter((entry) => entry !== previous)
  if (retained.some((entry) => entry && typeof entry === 'object' && typeof entry.to === 'string' && /^(?:\.\/)?node(?:[\\/]|$)/.test(entry.to))) {
    throw new Error('Node runtime: extraResources already targets node')
  }
  // The desktop build owns these three output trees. In particular, the
  // native dev launcher stages another complete build under out/.pion-native-build-*.
  if (Array.isArray(config.files) && config.files.includes('out/**')) {
    config.files = config.files.flatMap(pattern => pattern === 'out/**'
      ? ['out/main/**/*', 'out/preload/**/*', 'out/renderer/**/*'] : [pattern])
  }
  const resource = { from: destination, to: 'node' }
  config.extraResources = [...retained, resource]
  installedResources.set(config, resource)
}
