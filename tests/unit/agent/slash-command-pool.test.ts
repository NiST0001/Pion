import { expect, it } from 'vitest'
import type { BackendRecord } from '../../../src/main/agent/types'
import { BackendPool } from '../../../src/main/agent/backend-pool'

it.each(['export', 'control', 'settled'] as const)('preserves %s command ownership across independent starts', async state => {
  const pool = new BackendPool()
  let finish!: () => void
  const control = new Promise<void>(resolve => { finish = resolve })
  const retained = Array.from({ length: 12 }, (_, index) => {
    const backend = { key: `backend-${index}`, phase: 'running', sessionExportPending: state === 'export',
      controlDispatchPromises: new Set(state === 'control' ? [control] : []) } as BackendRecord
    pool.add(backend)
    return backend
  })
  const next = { key: 'next' } as BackendRecord
  await pool.start(next.key, async () => { pool.add(next); return next })
  expect(pool.size).toBe(retained.length + 1)
  for (const backend of retained) {
    expect(pool.get(backend.key)).toBe(backend)
    expect(backend.sessionExportPending).toBe(state === 'export')
    expect(backend.controlDispatchPromises?.has(control)).toBe(state === 'control')
  }
  finish()
})
