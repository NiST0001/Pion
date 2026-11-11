import { randomUUID } from 'node:crypto'
import { mkdir, open, rename, unlink } from 'node:fs/promises'
import { basename, dirname, join } from 'node:path'

/** Positive no-publish outcome: staged FD closed and cleanup completed. */
export class AtomicJsonPrecommitError extends Error {
  constructor(cause: unknown) { super('JSON publication retired before commit', { cause }) }
}

/** Publish a complete, closed sibling file; callers commit their cache afterwards. */
export async function writeAtomicJson(file: string, value: unknown, beforeCommit?: () => void): Promise<void> {
  const json = `${JSON.stringify(value, null, 2)}\n`
  const directory = dirname(file)
  await mkdir(directory, { recursive: true })
  const temporary = join(directory, `.${basename(file)}.tmp-${randomUUID()}`)
  const handle = await open(temporary, 'wx', 0o600)
  let closed = false
  try {
    try {
      await handle.writeFile(json, 'utf8')
      await handle.sync()
    } finally {
      // Wait for the actual close; a failed close retains its private staging file.
      await handle.close()
      closed = true
    }
    try { beforeCommit?.() } catch (error) { throw new AtomicJsonPrecommitError(error) }
    await rename(temporary, file)
  } catch (error) {
    if (closed) {
      try { await unlink(temporary) } catch (cleanupError) {
        throw new AggregateError([error, cleanupError], `JSON staging cleanup failed: ${temporary}`)
      }
    }
    throw error
  }
}
