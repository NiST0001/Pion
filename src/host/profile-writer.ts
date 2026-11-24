import { constants } from 'node:fs'
import { lstat, mkdir, open, realpath, unlink, type FileHandle } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { directoryProof, checkDirectories } from '../main/usage-ledger-store'
import { describeProfilePaths } from './profile-paths'

type Stamp = { dev: bigint; ino: bigint; size: bigint; mtimeNs: bigint; ctimeNs: bigint }
const matches = (a: Stamp, b: Stamp) => a.dev === b.dev && a.ino === b.ino && a.size === b.size
  && a.mtimeNs === b.mtimeNs && a.ctimeNs === b.ctimeNs

/** Cooperative marker for explicit offline maintenance. It serializes participating
 * maintenance operations only. Callers must establish that live hosts are stopped
 * separately; acquiring this marker does not prove the profile is offline.
 */
export class ProfileWriter {
  private releasePromise?: Promise<void>
  private unknown = false
  private constructor(
    readonly userData: string,
    readonly lockPath: string,
    private readonly original: string,
    private readonly directories: Awaited<ReturnType<typeof directoryProof>>,
    private readonly handle: FileHandle,
    private readonly stamp: Stamp
  ) {}

  static async acquire(userData: string): Promise<ProfileWriter> {
    describeProfilePaths(userData)
    const original = resolve(userData)
    await mkdir(original, { recursive: true, mode: 0o700 })
    const root = await realpath(original)
    const directories = await directoryProof(root)
    const path = join(root, '.pion-profile-writer.lock')
    // Existing/unknown markers, including links, are never read, stolen or removed.
    const handle = await open(path, constants.O_RDWR | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW, 0o600)
    try {
      await handle.writeFile(JSON.stringify({ version: 1, token: randomUUID() }) + '\n', 'utf8')
      await handle.sync()
      const stamp = await handle.stat({ bigint: true })
      if (!stamp.isFile() || stamp.nlink !== 1n) throw new Error('Invalid profile writer marker')
      const writer = new ProfileWriter(root, path, original, directories, handle, stamp)
      await writer.assertIdentity()
      return writer
    } catch (error) {
      // Failed initialization keeps its marker. No service has been admitted.
      try { await handle.close() } catch (closeError) {
        throw new AggregateError([error, closeError], `Profile writer close unknown: ${path}`)
      }
      throw new Error(`Profile writer initialization failed; marker retained: ${path}`, { cause: error })
    }
  }

  private async assertPath(): Promise<void> {
    await checkDirectories(this.directories)
    if (await realpath(this.original) !== this.userData) throw new Error('Profile directory changed')
    const current = await lstat(this.lockPath, { bigint: true })
    if (!current.isFile() || current.isSymbolicLink() || current.nlink !== 1n || !matches(current, this.stamp)) {
      throw new Error('Profile writer identity changed')
    }
  }

  private async assertIdentity(): Promise<void> {
    await this.assertPath()
    const fd = await this.handle.stat({ bigint: true })
    if (!fd.isFile() || fd.nlink !== 1n || !matches(fd, this.stamp)) throw new Error('Profile writer descriptor changed')
  }

  async assertOwned(): Promise<void> {
    if (this.releasePromise || this.unknown) throw new Error('Profile writer unavailable')
    try { await this.assertIdentity() } catch (error) { this.unknown = true; throw error }
  }

  /** Caller supplies a real drain of every service/worker/FD, not logical cancellation. */
  release(after: () => Promise<void>): Promise<void> {
    return this.releasePromise ??= Promise.resolve().then(async () => {
      try {
        await after()
        if (this.unknown) throw new Error('Profile writer state unknown')
        await this.assertIdentity()
      } catch (error) {
        this.unknown = true
        // Drain/identity failure closes only our FD; the marker remains quarantined.
        try { await this.handle.close() } catch (closeError) {
          throw new AggregateError([error, closeError], `Profile writer close unknown: ${this.lockPath}`)
        }
        throw error
      }
      try {
        await this.handle.close()
        await this.assertPath()
        await unlink(this.lockPath)
      } catch (error) {
        this.unknown = true
        throw new Error(`Profile writer release unverified: ${this.lockPath}`, { cause: error })
      }
    })
  }
}
