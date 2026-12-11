import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, agentResponseChunks, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { FrameDecoder } from '../../../../src/host/frame-codec'
import { AGENT_HELLO } from '../../../../src/shared/desktop-protocol/agent'
import { NativeHistoryReader, type NativeHistorySourceSnapshot } from '../../../../src/host/native/conversation/history-reader'
import { encodedHistoryPages, historyPublications } from '../../../../src/host/native/conversation/history-transfer'
import type { NativeHistoryPageResponse } from '../../../../src/shared/desktop-protocol/native-history'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

const target = { cwd: '/workspace', sessionPath: '/sdk/test.jsonl', sessionId: 'session', selectionRevision: 1 }
it('keeps an 8 MiB user row through Context, Index, Full and actual G1 response chunks', async () => {
  const text = '正文\\\"\n🙂'.repeat(700_000)
  expect(Buffer.byteLength(text)).toBeGreaterThan(8 * 1024 * 1024)
  const row = { type: 'message', id: 'real-user', parentId: null, timestamp: '2026-01-01T00:00:00.000Z',
    message: { role: 'user', content: text, timestamp: 1767225601000 } }
  const snapshot = { sessionId: target.sessionId, entries: [row], branch: [row], contextEntries: [row],
    leafId: row.id, sourceRevision: 'frozen-source' } as unknown as NativeHistorySourceSnapshot
  const source = vi.fn(async () => snapshot)
  const reader = new NativeHistoryReader('/unused', source)
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  let releaseFinal: (() => void) | undefined
  let cleaningUp = false
  let finalHeld!: () => void
  const heldFinal = new Promise<void>(resolve => { finalHeld = resolve })
  const write = output._write.bind(output)
  output._write = (chunk, encoding, callback) => {
    const value = JSON.parse(Buffer.from(chunk).subarray(4).toString())
    write(chunk, encoding, error => {
      if (!error && value.kind === 'response-chunk' && value.id === 3 && value.done && !cleaningUp) {
        releaseFinal = () => { releaseFinal = undefined; callback() }
        finalHeld()
      } else callback(error)
    })
  }
  const pages: NativeHistoryPageResponse[] = []
  const service = { request: vi.fn(async (request: { method: string; params: unknown }) => {
    if (request.method === 'session.history.index') return reader.index(request.params as never, () => {})
    const page = await reader.page(request.params as never, () => {}) as NativeHistoryPageResponse
    pages.push(page); return page
  }), retire() {}, shutdown: async () => reader.shutdown() }
  const server = serveAgentPipe(input, output, { userData: '/unused', sdkAgentDir: '/unused', nodeExecutable: '/unused', runtimeEntry: '/unused', readOnly: false }, async () => service as never)
  void server.catch(() => {})
  const response = async (id: number) => {
    let data = '', sequence = 0
    for (;;) {
      const frame = await peer.next()
      expect(Buffer.byteLength(JSON.stringify(frame))).toBeLessThanOrEqual(AGENT_FRAME_BYTES)
      expect(frame.id).toBe(id)
      if (frame.kind === 'response') return frame
      expect(frame).toMatchObject({ kind: 'response-chunk', sequence: sequence++ })
      data += frame.data
      if (frame.done) return JSON.parse(data)
    }
  }
  try {
    await peer.text(AGENT_HELLO); await peer.next(); await peer.next()
    await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'], responseChunks: true })
    await peer.next()
    const params = { target, before: null, sourceRevision: null, limit: null, context: true,
      transfer: { snapshotId: null, offset: 0, baseRevision: null } }
    await peer.send({ kind: 'request', id: 1, method: 'session.history.page', params })
    const context = (await response(1)).value as NativeHistoryPageResponse
    expect(context.context).toBe(true)
    expect(context.page.entries[0]?.message?.content).toEqual([{ type: 'text', text }])
    expect(historyPublications.get(pages[0]!)?.reusable()).toBe(false)
    await peer.send({ kind: 'request', id: 2, method: 'session.history.index', params: {
      target, sourceRevision: context.sourceRevision, snapshotId: context.transfer!.snapshotId } })
    const index = (await response(2)).value
    expect(index.index.landmarks[0]).toMatchObject({ entryId: row.id, entryIndex: 0 })
    await peer.send({ kind: 'request', id: 3, method: 'session.history.page', params: { ...params, context: undefined,
      sourceRevision: context.sourceRevision, transfer: { ...params.transfer, snapshotId: context.transfer!.snapshotId } } })
    const full = (await response(3)).value as NativeHistoryPageResponse
    expect(full.transfer?.done).toBe(true)
    expect(full.page.entries[0]?.message?.content).toEqual([{ type: 'text', text }])
    await heldFinal
    expect(historyPublications.get(pages.at(-1)!)?.reusable()).toBe(false)
    expect(releaseFinal).toBeTypeOf('function')
    const publication = historyPublications.get(pages.at(-1)!)!
    const publishedLast = publication.publishedLast.bind(publication)
    const published = new Promise<void>(resolve => {
      vi.spyOn(publication, 'publishedLast').mockImplementation(() => { publishedLast(); resolve() })
    })
    releaseFinal!()
    await published
    expect(publication.reusable()).toBe(true)
    expect(JSON.parse(encodedHistoryPages.get(pages.at(-1)!)!.plain).page.entries[0].id).toBe(row.id)
    await peer.send({ kind: 'shutdown' }); expect((await peer.next()).kind).toBe('stopped'); await server
    expect(service.request).toHaveBeenCalledTimes(3)
  } finally {
    cleaningUp = true
    releaseFinal?.()
    input.destroy(); output.destroy()
    await reader.shutdown(); await server.catch(() => {})
  }
}, 30_000)

it('measures escaped Unicode chunks using the actual frame, with no broken scalars', () => {
  const payload = Buffer.from(JSON.stringify({ kind: 'response', id: 91, ok: true, value: '\"\\\n🙂'.repeat(300_000) }))
  const decoder = new FrameDecoder(AGENT_FRAME_BYTES)
  const chunks = [...agentResponseChunks(91, payload)].map(frame => decoder.read(frame).frame!)
    .map(frame => JSON.parse(Buffer.from(frame).toString()))
  expect(chunks.length).toBeGreaterThan(1)
  expect(chunks.every((chunk, sequence) => chunk.sequence === sequence && chunk.id === 91)).toBe(true)
  expect(chunks.at(-1).done).toBe(true)
  expect(chunks.map(chunk => chunk.data).join('')).toBe(payload.toString())
})
