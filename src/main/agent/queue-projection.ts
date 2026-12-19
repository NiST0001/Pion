import { projectQueueAdmissionErrors, type QueuedMessageAdmissionError, type QueuedMessagesSnapshot } from '../../shared/types'

/** The raw SDK queue has no required Oneiron metadata. */
export type QueueSnapshot = Pick<QueuedMessagesSnapshot, 'steering' | 'followUp'>
  & Partial<Pick<QueuedMessagesSnapshot, 'nativeFollowUpCount' | 'followUpRunIds' | 'admissionErrors'>>

/**
 * Project Pi's raw queue together with Oneiron-owned follow-ups. Direct steering
 * is hidden from the card only while the corresponding raw Pi item remains.
 * Counts, rather than Set membership, preserve duplicate messages correctly.
 */
export function projectQueueSnapshot(
  raw: QueueSnapshot,
  directSteering: string[],
  localFollowUps: string[],
  localFollowUpRunIds: (string | null)[] = [],
  localAdmissionErrors: QueuedMessageAdmissionError[] = []
): { queue: QueuedMessagesSnapshot; directSteering: string[] } {
  const counts = new Map<string, { total: number; hidden: number }>()
  for (const message of directSteering) {
    const count = counts.get(message)
    if (count) count.total++
    else counts.set(message, { total: 1, hidden: 0 })
  }

  const steering = raw.steering.filter(message => {
    const count = counts.get(message)
    if (!count || count.hidden === count.total) return true
    count.hidden++
    return false
  })
  const retainedDirectSteering: string[] = []
  for (const [message, { hidden }] of counts) {
    for (let i = 0; i < hidden; i++) retainedDirectSteering.push(message)
  }
  const localIds = localFollowUps.map((_, index) => localFollowUpRunIds[index] ?? null)

  return {
    queue: {
      steering,
      followUp: [...raw.followUp, ...localFollowUps],
      nativeFollowUpCount: raw.followUp.length,
      ...(localAdmissionErrors.length > 0 ? { admissionErrors: projectQueueAdmissionErrors(localAdmissionErrors, localIds) } : {}),
      followUpRunIds: [...raw.followUp.map(() => null), ...localIds]
    },
    directSteering: retainedDirectSteering
  }
}
