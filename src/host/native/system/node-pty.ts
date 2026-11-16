import { createHash } from 'node:crypto'
import { constants } from 'node:fs'
import { open } from 'node:fs/promises'
import { isAbsolute, join } from 'node:path'
import { createNativeNodePtyLoader } from '../../../../scripts/native-node-pty.mjs'

export interface NativePtyLoaderOptions {
  addonRoot: string
  nodeExecutable: string
  manifestSha256?: string
}

/** Inert construction. The service invokes this only for an explicit PTY open.
 * Cache the actual attempt, including rejection; configuration errors never trigger
 * a fallback to Electron/shared node_modules or an automatic require retry.
 */
export function createNativePtyLoader(options: NativePtyLoaderOptions): () => Promise<typeof import('node-pty')> {
  const { addonRoot, nodeExecutable, manifestSha256 } = options
  let pending: Promise<typeof import('node-pty')> | undefined
  return () => pending ??= (async () => {
    if (!isAbsolute(addonRoot) || addonRoot.includes('\0')) throw new Error('Explicit private node-pty root required')
    const handle = await open(join(addonRoot, 'manifest.json'), constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0))
    let bytes: Buffer
    try {
      const stat = await handle.stat()
      if (!stat.isFile() || stat.size > 256 * 1024) throw new Error('Bounded regular node-pty manifest required')
      const buffer = Buffer.alloc(stat.size + 1)
      let length = 0
      while (length < buffer.length) {
        const { bytesRead } = await handle.read(buffer, length, buffer.length - length, null)
        if (!bytesRead) break
        length += bytesRead
      }
      if (length !== stat.size) throw new Error('node-pty manifest changed while reading')
      bytes = buffer.subarray(0, length)
    } finally { await handle.close() }
    const hash = createHash('sha256').update(bytes).digest('hex')
    if (manifestSha256 !== undefined && manifestSha256 !== hash) throw new Error('Manifest sha256 mismatch')
    const manifest = JSON.parse(bytes.toString('utf8'))
    // Shared loader owns strict metadata, runtime Node ABI/hash, file identity/hash
    // verification and the final require. Pin the bytes used to select identity.
    return createNativeNodePtyLoader({ addonRoot, nodeExecutable, identity: manifest.node, manifestSha256: hash })()
  })()
}
