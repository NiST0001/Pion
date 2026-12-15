import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { AGENT_FRAME_BYTES, serveAgentPipe } from '../../../../src/host/agent-pipe'
import { AGENT_HELLO, AGENT_CACHED_DISPLAY_DOMAINS, AgentEventNotDispatchedError } from '../../../../src/shared/desktop-protocol/agent'
import { IPC_EVENTS } from '../../../../src/shared/ipc'
import { NATIVE_DISPLAY_INVALIDATED, nativeDisplayInvalidationDomains } from '../../../../src/shared/desktop-protocol/native-display-invalidation'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

const tick = () => new Promise(resolve => setImmediate(resolve))
async function fixture() {
  const input = new PassThrough(), output = new PassThrough()
  const peer = new ProfilePipePeer(output, input, AGENT_FRAME_BYTES)
  const bytes: number[] = []
  let publish!: (channel: string, value: unknown) => void
  const service = { request: vi.fn(async () => null), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const server = serveAgentPipe(input, output, { userData: '/fixture/profile', sdkAgentDir: '/fixture/sdk',
    nodeExecutable: '/fixture/node', runtimeEntry: '/fixture/runtime' }, async (_paths, sink) => {
    publish = sink; return service as never
  }, count => bytes.push(count))
  void server.catch(() => {})
  await peer.text(AGENT_HELLO)
  await peer.next(); await peer.next()
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'] })
  expect(await peer.next()).toMatchObject({ kind: 'ready' })
  await tick()
  return { input, output, peer, bytes, publish, service, server,
    async close() { output.uncork(); input.destroy(); output.destroy(); await server.catch(() => {}) } }
}

it('recovers oversize agent output without assigning a missing sequence or retiring requests', async () => {
  const f = await fixture()
  try {
    f.publish(IPC_EVENTS.AgentEvent, 'x'.repeat(AGENT_FRAME_BYTES))
    f.publish(IPC_EVENTS.AgentEvent, { type: 'message_end', text: 'final' })
    expect(await f.peer.next()).toEqual({ kind: 'event', sequence: 1, channel: NATIVE_DISPLAY_INVALIDATED, value: { domains: 1 } })
    expect(await f.peer.next()).toMatchObject({ kind: 'event', sequence: 2, channel: IPC_EVENTS.AgentEvent })
    await f.peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
    expect(await f.peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true })
    expect(f.service.request).toHaveBeenCalledTimes(1)
    expect(f.service.retire).not.toHaveBeenCalled()
    await f.peer.send({ kind: 'shutdown' }); expect(await f.peer.next()).toEqual({ kind: 'stopped' }); await f.server
  } finally { await f.close() }
})

it('keeps complete queued facts and strict FIFO without the retired cumulative byte quota', async () => {
  const f = await fixture()
  try {
    f.output.cork()
    for (let index = 0; index < 8; index++) f.publish(IPC_EVENTS.AgentEvent, 'x'.repeat(900_000))
    const text = 'x'.repeat(2000)
    for (let index = 0; index < 1000; index++) {
      f.publish(IPC_EVENTS.ToolPermissionRequests, [{ requestId: 'permission', text }])
      f.publish(IPC_EVENTS.ExtensionUiRequests, [{ requestId: 'question', text }])
      f.publish(IPC_EVENTS.ModelProviderAuthState, { operations: [], text })
    }
    const peak = Math.max(...f.bytes)
    expect(peak).toBeGreaterThan(4 * AGENT_FRAME_BYTES)
    expect(f.bytes.at(-1)).toBe(peak)
    expect(f.service.request).not.toHaveBeenCalled()
    expect(f.service.retire).not.toHaveBeenCalled()
    f.output.uncork()
    await tick(); await tick()
    f.publish(IPC_EVENTS.AgentEvent, { type: 'message_end', text: 'final' })
    await f.peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
    let sequence = 0, recovered = 0, hints = 0, final = false
    const counts = new Map<string, number>()
    while (true) {
      const frame = await f.peer.next()
      if (frame.kind === 'response') break
      expect(frame.sequence).toBe(++sequence)
      counts.set(frame.channel as string, (counts.get(frame.channel as string) ?? 0) + 1)
      if (frame.channel === NATIVE_DISPLAY_INVALIDATED) {
        const domains = (frame.value as { domains: number }).domains
        expect(domains).toBeGreaterThan(0); expect(domains).toBeLessThanOrEqual(15)
        recovered |= domains; hints++
      }
      if (frame.channel === IPC_EVENTS.AgentEvent && typeof frame.value === 'object') final = true
    }
    expect(recovered).toBe(0)
    expect(hints).toBe(0)
    expect(counts.get(IPC_EVENTS.AgentEvent)).toBe(9)
    for (const channel of [IPC_EVENTS.ToolPermissionRequests, IPC_EVENTS.ExtensionUiRequests, IPC_EVENTS.ModelProviderAuthState]) {
      expect(counts.get(channel)).toBe(1000)
    }
    expect(final).toBe(true)
    expect(f.service.request).toHaveBeenCalledTimes(1)
    await tick() // Framed bytes remain owned until the real write callback.
    expect(f.bytes.at(-1)).toBe(0)
    await f.peer.send({ kind: 'shutdown' }); await f.peer.next(); await f.server
  } finally { await f.close() }
})

it('holds one in-flight hint and coalesces all seven domain bits into one fixed-sequence successor', async () => {
  const f = await fixture()
  try {
    f.output.cork()
    const oversize = 'x'.repeat(AGENT_FRAME_BYTES)
    f.publish(IPC_EVENTS.AgentEvent, oversize)
    await tick() // The first hint now belongs to the actual writer.
    for (let index = 0; index < 50; index++) {
      f.publish(IPC_EVENTS.ToolPermissionRequests, oversize)
      f.publish(IPC_EVENTS.ExtensionUiRequests, oversize)
      f.publish(IPC_EVENTS.ModelProviderAuthState, oversize)
      for (const channel of Object.keys(AGENT_CACHED_DISPLAY_DOMAINS)) f.publish(channel, oversize)
    }
    expect(Math.max(...f.bytes)).toBeLessThanOrEqual(512)
    f.publish('pion:native-clipboard', { typed: 'fixture-ack' })
    f.publish(IPC_EVENTS.AgentEvent, { type: 'message_end' })
    f.output.uncork()
    expect(await f.peer.next()).toEqual({ kind: 'event', sequence: 1, channel: NATIVE_DISPLAY_INVALIDATED, value: { domains: 1 } })
    expect(await f.peer.next()).toEqual({ kind: 'event', sequence: 2, channel: NATIVE_DISPLAY_INVALIDATED, value: { domains: 254 } })
    expect(await f.peer.next()).toMatchObject({ kind: 'event', sequence: 3, channel: 'pion:native-clipboard' })
    expect(await f.peer.next()).toMatchObject({ kind: 'event', sequence: 4, channel: IPC_EVENTS.AgentEvent })
    expect(f.service.request).not.toHaveBeenCalled()
    expect(f.service.retire).not.toHaveBeenCalled()
  } finally { await f.close() }
})

it('keeps a critical event and every earlier queued display fact at their original sequences', async () => {
  const f = await fixture()
  try {
    f.output.cork()
    for (let index = 0; index < 70; index++) f.publish(IPC_EVENTS.AgentEvent, { type: 'message_update', text: 'x'.repeat(64_000) })
    expect(Math.max(...f.bytes)).toBeGreaterThan(3_900_000)
    const criticalValue = { text: 'c'.repeat(64_000) }
    f.publish('pion:native-clipboard', criticalValue)
    expect(f.service.retire).not.toHaveBeenCalled()
    expect(Math.max(...f.bytes)).toBeGreaterThan(4 * AGENT_FRAME_BYTES)
    f.output.uncork()
    await f.peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
    let sequence = 0, critical = false, invalidated = false, preserved = 0
    while (true) {
      const frame = await f.peer.next()
      if (frame.kind === 'response') break
      expect(frame.sequence).toBe(++sequence)
      if (frame.channel === NATIVE_DISPLAY_INVALIDATED) invalidated = true
      if (frame.channel === IPC_EVENTS.AgentEvent) preserved++
      if (frame.channel === 'pion:native-clipboard') {
        expect(frame.value).toEqual(criticalValue)
        critical = true
      }
    }
    expect(critical).toBe(true)
    expect(invalidated).toBe(false)
    expect(preserved).toBe(70)
    expect(f.service.request).toHaveBeenCalledTimes(1)
    expect(f.service.retire).not.toHaveBeenCalled()
  } finally { await f.close() }
})

it('keeps state controls and replay omission metadata on oversize event projection', async () => {
  const f = await fixture()
  try {
    f.publish(IPC_EVENTS.AgentState, { nativeControls: { active: true }, liveState: {
      backendId: 'owned', revision: 80, events: ['x'.repeat(AGENT_FRAME_BYTES)]
    } })
    expect(await f.peer.next()).toMatchObject({ kind: 'event', sequence: 1, channel: IPC_EVENTS.AgentState,
      value: { nativeControls: { active: true }, liveState: { revision: 80, events: [], _pionReplayOmitted: true } } })
    expect(f.service.retire).not.toHaveBeenCalled()
  } finally { await f.close() }
})

it.each(['io', 'invalid-frame'] as const)('retains retirement for %s', async mode => {
  const f = await fixture()
  try {
    if (mode === 'io') f.output.destroy(new Error('fixture write error'))
    else f.input.write(Buffer.from([0xff, 0xff, 0xff, 0xff]))
    await expect(f.server).rejects.toThrow()
    expect(f.service.retire).toHaveBeenCalled()
    expect(f.service.shutdown).toHaveBeenCalled()
  } finally { await f.close() }
})

it.each(['service-error', 'projection-error'] as const)('settles consecutive State failures once per request after a batched display hint (%s)', async mode => {
  const f = await fixture()
  try {
    f.service.request.mockImplementation(async () => {
      if (mode === 'service-error') throw new Error('fixture settled failure')
      // A State string may be legally projected into its bounded display form.
      // Force a projection failure instead of asserting that clipping is failure.
      return { value: 1n } as never
    })
    f.output.cork()
    const oversize = 'x'.repeat(AGENT_FRAME_BYTES)
    for (let index = 0; index < 20; index++) {
      f.publish(IPC_EVENTS.AgentEvent, oversize)
      f.publish(IPC_EVENTS.ToolPermissionRequests, oversize)
      f.publish(IPC_EVENTS.ExtensionUiRequests, oversize)
    }
    for (let id = 1; id <= 4; id++) {
      await f.peer.send({ kind: 'request', id, method: 'session.state', params: null })
      await tick()
    }
    expect(f.service.request).toHaveBeenCalledTimes(4)
    expect(f.service.retire).not.toHaveBeenCalled()
    expect(Math.max(...f.bytes)).toBeLessThanOrEqual(4 * AGENT_FRAME_BYTES)
    f.output.uncork()
    let sequence = 0, domains = 0
    for (let id = 1; id <= 4;) {
      const frame = await f.peer.next()
      if (frame.kind === 'event') {
        expect(frame.sequence).toBe(++sequence)
        expect(frame.channel).toBe(NATIVE_DISPLAY_INVALIDATED)
        domains |= (frame.value as { domains: number }).domains
      } else {
        expect(frame).toEqual({ kind: 'response', id: id++, ok: false, error: 'operation-failed' })
      }
    }
    expect(domains).toBe(7)
    await tick(); await tick()
    expect(f.service.request).toHaveBeenCalledTimes(4) // Output settlement itself starts no SDK work.
    f.service.request.mockResolvedValue(null)
    await f.peer.send({ kind: 'request', id: 5, method: 'control.status', params: null })
    expect(await f.peer.next()).toMatchObject({ kind: 'response', id: 5, ok: true })
    expect(f.service.request).toHaveBeenCalledTimes(5)
    expect(f.service.retire).not.toHaveBeenCalled()
  } finally { await f.close() }
})

it.each([IPC_EVENTS.GitSnapshot, IPC_EVENTS.VerificationRuns, 'pion:native-generated-image'])(
  'keeps rereadable metadata publication failure local: %s', async channel => {
    const f = await fixture()
    try {
      f.publish(channel, 'x'.repeat(AGENT_FRAME_BYTES))
      expect(await f.peer.next()).toMatchObject({ kind: 'event', channel: NATIVE_DISPLAY_INVALIDATED,
        value: { domains: AGENT_CACHED_DISPLAY_DOMAINS[channel] } })
      await f.peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
      expect(await f.peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true })
      expect(f.service.retire).not.toHaveBeenCalled()
      expect(f.service.request).toHaveBeenCalledTimes(1)
    } finally { await f.close() }
  })

it('reports an unqueued clipboard event to its capability without retiring the pipe', async () => {
  const f = await fixture()
  try {
    expect(() => f.publish('pion:native-clipboard', 'x'.repeat(AGENT_FRAME_BYTES))).toThrow(AgentEventNotDispatchedError)
    await f.peer.send({ kind: 'request', id: 1, method: 'control.status', params: null })
    expect(await f.peer.next()).toMatchObject({ kind: 'response', id: 1, ok: true })
    expect(f.service.retire).not.toHaveBeenCalled()
  } finally { await f.close() }
})

it('keeps cached Git, Verification, image and child hint bits within the byte mask', () => {
  expect(AGENT_CACHED_DISPLAY_DOMAINS).toEqual({
    [IPC_EVENTS.GitSnapshot]: 16, [IPC_EVENTS.VerificationRuns]: 32, 'pion:native-generated-image': 64, [IPC_EVENTS.SubagentSessions]: 128
  })
  expect(Object.values(AGENT_CACHED_DISPLAY_DOMAINS).reduce((mask, bit) => mask | bit, 15)).toBe(255)
})

it('maps only fixed trusted live channels to recovery domains', () => {
  for (const channel of [IPC_EVENTS.AgentEvent, IPC_EVENTS.AgentStatus, IPC_EVENTS.AgentState,
    IPC_EVENTS.AgentSessions, IPC_EVENTS.AgentRunningSessions, IPC_EVENTS.AgentUnreadSessions, IPC_EVENTS.AgentTree, IPC_EVENTS.AgentRunTelemetry]) {
    expect(nativeDisplayInvalidationDomains(channel)).toBe(1)
  }
  expect(nativeDisplayInvalidationDomains(IPC_EVENTS.ToolPermissionRequests)).toBe(2)
  expect(nativeDisplayInvalidationDomains(IPC_EVENTS.ExtensionUiRequests)).toBe(4)
  expect(nativeDisplayInvalidationDomains(IPC_EVENTS.ModelProviderAuthState)).toBe(8)
  for (const channel of ['pion:native-clipboard', 'pion:native-generated-image', 'permission.pending', NATIVE_DISPLAY_INVALIDATED,
    IPC_EVENTS.AgentRunCheckpoint, IPC_EVENTS.GitSnapshot, IPC_EVENTS.VerificationRuns, IPC_EVENTS.VerificationLog]) {
    expect(nativeDisplayInvalidationDomains(channel)).toBe(0)
  }
})
