import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, vi } from 'vitest'
import { openAgentService } from '../../../../src/host/agent-service'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'

it('passes the original desktop connection guard to policy publication', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-policy-owner-'))
  const service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir: join(root, 'pi'),
    nodeExecutable: process.execPath, runtimeEntry: join(root, 'runtime.mjs') }, vi.fn())
  let finish!: () => void
  const waiting = new Promise<void>(resolve => { finish = resolve })
  let published = false
  const save = vi.spyOn(AgentBridge.prototype, 'setToolPermissionPolicy').mockImplementation(async (_cwd, _rules, assertCurrent) => {
    await waiting
    assertCurrent!()
    published = true
    throw new Error('unexpected publication')
  })
  try {
    const request = parseAgentRequest(JSON.stringify({ kind: 'request', id: 1,
      method: 'permission.policy.set', params: { cwd: root, updates: { write: 'deny' } } }))
    const pending = service.request(request)
    const rejected = expect(pending).rejects.toThrow('Desktop connection retired')
    service.retire()
    finish()
    await rejected
    expect(published).toBe(false)
    expect(save).toHaveBeenCalledExactlyOnceWith(root, { write: 'deny' }, expect.any(Function))
  } finally {
    finish()
    await service.shutdown()
    await rm(root, { recursive: true, force: true })
  }
})
