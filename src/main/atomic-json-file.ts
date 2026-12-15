import { randomUUID } from 'node:crypto'
import { link, mkdir, open, rename, unlink } from 'node:fs/promises'
import { basename, dirname, join } from 'node:path'

/** A settled failure ends this operation; an unsettled operation keeps the queue occupied. */
export function settleJsonQueue(operation: Promise<unknown>): Promise<void> {
  return operation.then(() => undefined, () => undefined)
}

/** Per-store queue: a rejected operation reaches its caller without poisoning later reads. */
export abstract class JsonSettingsStore {
  private operations: Promise<void> = Promise.resolve()
  protected closed = false

  protected constructor(private readonly name: string) {}

  protected enqueue<T>(operation: () => Promise<T>): Promise<T> {
    if (this.closed) return Promise.reject(new Error(`${this.name} settings are closed`))
    const result = this.operations.then(operation)
    this.operations = settleJsonQueue(result)
    return result
  }

  shutdown(): Promise<void> {
    this.closed = true
    return this.operations
  }
}

/** Positive no-publish outcome: staged FD closed and cleanup completed. */
export class AtomicJsonPrecommitError extends Error {
  constructor(cause: unknown) { super('JSON publication retired before commit', { cause }) }
}

/** Publish a complete, closed sibling file; callers commit their cache afterwards. */
export async function writeAtomicJson(file: string, value: unknown, beforePublish?: () => void, noReplace = false): Promise<void> {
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
    try { beforePublish?.() } catch (error) { throw new AtomicJsonPrecommitError(error) }
    if (noReplace) {
      await link(temporary, file)
      try { await unlink(temporary) } catch (error) {
        console.warn('[oneiron] JSON published; staging cleanup failed:', error)
      }
    } else await rename(temporary, file)
  } catch (error) {
    if (closed) {
      try { await unlink(temporary) } catch (cleanupError) {
        const failure = new AggregateError([error, cleanupError], `JSON staging cleanup failed: ${temporary}`, { cause: error })
        throw failure
      }
    }
    throw error
  }
}
