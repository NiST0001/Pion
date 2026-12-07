import { MessageChannel } from 'node:worker_threads'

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

/** An event-loop turn on this thread. Ports are closed before the waiter
 * resumes; there is no worker, timer, or independent background job. */
export function historyTurn(): Promise<void> {
  return new Promise(resolve => {
    const { port1, port2 } = new MessageChannel()
    port1.once('message', () => { port1.close(); port2.close(); resolve() })
    port2.postMessage(null)
  })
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
    return historyTurn().then(check)
  }
}
