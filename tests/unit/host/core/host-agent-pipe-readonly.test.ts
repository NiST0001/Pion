import { PassThrough } from 'node:stream'
import { expect, it, vi } from 'vitest'
import { serveAgentPipe } from '../../../../src/host/agent-pipe'
import type { openAgentService } from '../../../../src/host/agent-service'
import { AGENT_HELLO } from '../../../../src/shared/desktop-protocol/agent'
import { ProfilePipePeer } from '../../support/profile-pipe-peer'

it('negotiates an explicit read-only receipt and rejects mutation independently of service implementation', async () => {
  const input = new PassThrough(), output = new PassThrough(), peer = new ProfilePipePeer(output, input)
  const service = { request: vi.fn(async () => null), retire: vi.fn(), shutdown: vi.fn(async () => {}) }
  const open = vi.fn<typeof openAgentService>().mockResolvedValue(service as never)
  const paths = { userData: '/fixture/profile', sdkAgentDir: '/fixture/sdk', nodeExecutable: '/fixture/node', runtimeEntry: '/fixture/runtime', readOnly: true }
  const server = serveAgentPipe(input, output, paths, open)
  void server.catch(() => {})
  paths.readOnly = false
  await peer.text(AGENT_HELLO); await peer.next(); await peer.next()
  await peer.send({ kind: 'desktop-accept', major: 1, minor: 0, families: ['agent', 'control'] })
  expect(await peer.next()).toEqual({ kind: 'ready', agentEnabled: false, readOnly: true })
  await peer.send({ kind: 'request', id: 1, method: 'agent.send', params: { message: 'never dispatched' } })
  expect(await peer.next()).toEqual({ kind: 'response', id: 1, ok: false, error: 'operation-read-only' })
  expect(service.request).not.toHaveBeenCalled()
  await peer.send({ kind: 'request', id: 2, method: 'control.status', params: null })
  expect(await peer.next()).toEqual({ kind: 'response', id: 2, ok: true, value: null })
  expect(service.request).toHaveBeenCalledOnce()
  await peer.send({ kind: 'shutdown' }); expect(await peer.next()).toEqual({ kind: 'stopped' }); await server
  expect(service.shutdown).toHaveBeenCalled()
})
