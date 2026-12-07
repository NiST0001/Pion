import { bench, describe } from 'vitest'
import { NativeHistoryReader, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { historyPublications } from '../../../../src/host/native/conversation/history-transfer'
import type { NativeHistoryPageResponse } from '../../../../src/shared/desktop-protocol/native-history'

const target = { cwd: '/fixture', sessionPath: '/fixture/history.jsonl', sessionId: 'fixture', selectionRevision: 1 }
const timestamp = '2026-01-01T00:00:00.000Z'
const header = { type: 'session', version: 3, cwd: target.cwd, id: target.sessionId, timestamp } as const
const branch = Array.from({ length: 12_000 }, (_, i) => ({
  type: 'message', id: `row-${i}`, parentId: i === 0 ? null : `row-${i - 1}`, timestamp,
  message: { role: i % 2 ? 'assistant' : 'user', timestamp: Date.parse(timestamp), content: `fixture-${i} `.padEnd(2048, 'x') }
})) as NativeHistorySourceSnapshot['branch']
const source: NativeHistorySourceSnapshot = { sessionId: target.sessionId, entries: [header, ...branch], branch,
  leafId: branch.at(-1)!.id, sourceRevision: 'fixture-source', immutableEntries: true }
const check = () => {}
const root = (reader: NativeHistoryReader, baseRevision: string | null = null) => reader.page({
  target, before: null, limit: 200, sourceRevision: null, transfer: { snapshotId: null, offset: 0, baseRevision }
}, check) as Promise<NativeHistoryPageResponse>

// Compare cold root/complete and warm unchanged refresh separately on the
// same fixture in both revisions. No profile, filesystem or SDK provider.
describe('synthetic 12k-row native history', () => {
  bench('first chunk (trusted SDK membership)', async () => {
    const reader = new NativeHistoryReader('/unused', async () => source)
    try { await root(reader) } finally { await reader.shutdown() }
  })

  // Same implementation and fixture; isolates the defensive deep-copy cost.
  // This control is not a historical-build or real-disk timing comparison.
  bench('first chunk (defensive clone control)', async () => {
    const { immutableEntries: _marker, ...untrusted } = source
    const reader = new NativeHistoryReader('/unused', async () => untrusted)
    try { await root(reader) } finally { await reader.shutdown() }
  })

  async function complete(reader: NativeHistoryReader) {
    let page = await root(reader)
    while (!page.transfer!.done) {
      page = await reader.page({ target, before: null, limit: 200, sourceRevision: page.sourceRevision, transfer: {
        snapshotId: page.transfer!.snapshotId, offset: page.transfer!.next, baseRevision: page.transfer!.baseRevision
      } }, check) as NativeHistoryPageResponse
    }
    historyPublications.get(page)!.publishedLast()
    return page
  }
  bench('complete branch', async () => {
    const reader = new NativeHistoryReader('/unused', async () => source)
    try { await complete(reader) } finally { await reader.shutdown() }
  })

  bench('complete prime plus 10 unchanged refreshes', async () => {
    const reader = new NativeHistoryReader('/unused', async () => source)
    try {
      const base = await complete(reader)
      for (let i = 0; i < 10; i++) {
        const page = await root(reader, base.sourceRevision)
        historyPublications.get(page)!.publishedLast()
      }
    } finally { await reader.shutdown() }
  })
})
