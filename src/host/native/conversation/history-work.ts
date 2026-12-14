import { setImmediate } from 'node:timers/promises'

export async function batchHistory<T>(work: Generator<void, T>, checkpoint: HistoryCheckpoint): Promise<T> {
  try {
    let step = work.next()
    for (; !step.done; step = work.next()) {
      const pause = checkpoint()
      if (pause) await pause
    }
    return step.value
  } finally { work.return(undefined as never) }
}

export function finishHistory<T>(work: Generator<void, T>): T {
  for (let step = work.next(); ; step = work.next()) if (step.done) return step.value
}

/** Work quanta, not intake limits. Pass the same checkpoint across stages so
 * short stages do not each start with a fresh synchronous allowance. */
export type HistoryCheckpoint = () => Promise<void> | undefined
export function historyCheckpoint(check: () => void): HistoryCheckpoint {
  let steps = 0
  return () => {
    if (++steps < 128) return
    steps = 0
    check()
    return setImmediate().then(check)
  }
}
