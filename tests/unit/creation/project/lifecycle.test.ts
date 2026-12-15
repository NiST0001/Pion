import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, it, onTestFinished, vi } from 'vitest'
import { createCreationDomain } from '../../../../src/host/native/business/creation'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { newBackendCapabilityState } from '../../../../src/main/agent/capability-state'
import { CapabilitySettingsStore } from '../../../../src/main/capability-settings'
import { CREATION_TOOL_NAME } from '../../../../src/shared/capabilities'
import type { OpenProject } from '../../../../src/shared/creation'

async function fixture() {
  const root = await mkdtemp(join(tmpdir(), 'oneiron-creation-lifecycle-'))
  onTestFinished(() => rm(root, { recursive: true, force: true }))
  return root
}

it('applies a creation capability change before the first send on an idle prepared draft', async () => {
  const cwd = await fixture()
  const store = new CapabilitySettingsStore(join(cwd, 'pion-capabilities.json'))
  onTestFinished(() => store.shutdown())
  const target = { cwd, sessionPath: join(cwd, 'draft.jsonl'), sessionId: 'draft', selectionRevision: 1 }
  const capability = newBackendCapabilityState(0)
  capability.state = 'applied'
  capability.appliedRevision = 0
  const backend = { ...target, key: 'prepared', phase: 'running', client: {}, liveState: { backendId: 'draft' }, capability }
  const send = vi.fn(async () => { expect(capability.appliedRevision).toBe(capability.requestedRevision) })
  const bridge = Object.assign(Object.create(AgentBridge.prototype), {
    backendPool: new Map([[backend.key, backend]]), activeKey: backend.key, activeSessionPath: target.sessionPath,
    nativeDrafts: new Map([[backend.key, { backend, client: backend.client, backendId: 'draft', target }]]), win: { webContents: { mainFrame: {} } },
    getProjectTrust: () => ({ decision: 'trusted' }), capabilityHasPendingInteraction: () => false,
    pushSessionInfo: vi.fn(), dispatchNextLocalFollowUp: vi.fn(), send,
    applyCapabilitySettings: async () => { capability.appliedRevision = capability.requestedRevision; capability.state = 'applied' }
  })
  bridge.configureCapabilitySettings(store)
  const id = `tool:${CREATION_TOOL_NAME}`
  await store.update(0, { type: 'toggle', id, enabled: false }, [{ id, kind: 'tool', name: CREATION_TOOL_NAME,
    label: '创作', origin: 'pion', description: '', enabled: true, available: true }])
  await new Promise<void>(resolve => setImmediate(resolve))
  await bridge.dispatchNativePrepared(target, 'draft', 'send', '首发')
  expect(send).toHaveBeenCalledOnce()
})

it('honours project revocation and module switch-off in another already-open host of the same profile', async () => {
  const root = await fixture()
  const actor = { kind: 'bot' as const, id: 'director', name: '导演' }
  const host = () => createCreationDomain({ userData: join(root, 'profile'), agentDir: join(root, 'sdk'),
    actor: () => actor, people: async () => [actor], changed() {} })
  const editor = host(), other = host()
  onTestFinished(async () => { await Promise.all([editor.shutdown?.(), other.shutdown?.()]) })
  let intentRevision = 0
  const edit = (op: string, args: object) => editor.execute(op, args, { target: null, ownerId: 1, intentRevision: ++intentRevision, assertCurrent() {} })
  const { project } = await edit('create', { name: '短片', directory: root }) as OpenProject
  const grant = (grants: typeof actor[]) => edit('grants.set', { projectId: project.id, grants })
  const open = () => other.call({ cwd: root }, { op: 'open', args: { projectId: project.id } })
  await grant([actor])
  expect(await open()).toMatchObject({ project: { id: project.id } })
  expect(await grant([])).toMatchObject({ grants: [] })
  expect.soft(await open()).toMatchObject({ error: expect.any(String) })
  await grant([actor])
  expect(await edit('configure', { enabled: false })).toMatchObject({ settings: { enabled: false } })
  expect(other.enabled()).toBe(false)
})
