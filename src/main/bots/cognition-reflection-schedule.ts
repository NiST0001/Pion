import { createHash, randomInt } from 'node:crypto'
import type { Fact } from '../../shared/bots'

const minute = 60_000, hour = 60 * minute
export const botReflectionIdleDelay = (): number => randomInt(10 * minute, 8 * hour + 1)

/** Changing the seed within the same set is not new evidence. Revisions make
 * real edits (including a changed weight) eligible for a later review. */
export function botReflectionMemorySignature(items: readonly Fact[]): string {
  return createHash('sha256').update(JSON.stringify(items.map(({ id, revision }) => [id, revision]).sort())).digest('hex')
}
