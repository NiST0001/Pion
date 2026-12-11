import { constants } from 'node:fs'
import { lstat, mkdir, open, realpath, unlink, type FileHandle } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { randomUUID } from 'node:crypto'
import { describeProfilePaths } from './profile-paths'

type Stamp = { dev: bigint; ino: bigint }
const matches = (a: Stamp, b: Stamp) => a.dev === b.dev && a.ino === b.ino

/** Cooperative marker for explicit offline maintenance. It serializes participating
 * maintenance operations only. Callers must establish that live hosts are stopped
 * separately; acquiring this marker does not prove the profile is offline.
 */
export class ProfileWriter {
  private releasePromise?: Promise<void>
  private closeSettled = false
  private released = false
  private constructor(
    readonly userData: string,
    readonly lockPath: string,
    private readonly original: string,
    private readonly handle: FileHandle,
    private readonly stamp: Stamp
  ) {}

  static async acquire(userData: string): Promise<ProfileWriter> {
    describeProfilePaths(userData)
    const original = resolve(userData)
    await mkdir(original, { recursive: true, mode: 0o700 })
    const root = await realpath(original)
    const path = join(root, '.pion-profile-writer.lock')
    // Existing/unknown markers, including links, are never read, stolen or removed.
    const handle = await open(path, constants.O_RDWR | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW, 0o600)
    let stamp: Stamp | undefined
    try {
      stamp = await handle.stat({ bigint: true })
      await handle.writeFile(JSON.stringify({ version: 1, token: randomUUID() }) + '\n', 'utf8')
      await handle.sync()
      const writer = new ProfileWriter(root, path, original, handle, stamp)
      return writer
    } catch (error) {
      // Clean only this acquired wx inode, including a partially written marker.
      try {
        if (stamp && matches(await lstat(path, { bigint: true }), stamp)) await unlink(path)
      } finally { await handle.close() }
      throw error
    }
  }

  private async assertPath(): Promise<void> {
    if (await realpath(this.original) !== this.userData) throw new Error('Profile directory changed')
    const current = await lstat(this.lockPath, { bigint: true })
    if (!current.isFile() || current.isSymbolicLink() || !matches(current, this.stamp)) {
      throw new Error('Profile writer identity changed')
    }
  }

  private async assertIdentity(): Promise<void> {
    await this.assertPath()
    if (this.closeSettled) return
    const fd = await this.handle.stat({ bigint: true })
    if (!fd.isFile() || !matches(fd, this.stamp)) throw new Error('Profile writer descriptor changed')
  }

  async assertOwned(): Promise<void> {
    if (this.releasePromise || this.closeSettled || this.released) throw new Error('Profile writer unavailable')
    await this.assertIdentity()
  }

  /** Caller supplies a real drain of every service/worker/FD, not logical cancellation. */
  release(after: () => Promise<void>): Promise<void> {
    if (this.released) return Promise.resolve()
    if (this.releasePromise) return this.releasePromise
    const operation = Promise.resolve().then(async () => {
      await after()
      await this.assertIdentity()
      try {
        if (!this.closeSettled) {
          try { await this.handle.close() } finally { this.closeSettled = true }
        }
        await this.assertPath()
        await unlink(this.lockPath)
        this.released = true
      } catch (error) {
        throw new Error(`Profile writer release unverified: ${this.lockPath}`, { cause: error })
      }
    })
    this.releasePromise = operation
    void operation.then(() => { this.releasePromise = undefined }, () => { this.releasePromise = undefined })
    return operation
  }
}
