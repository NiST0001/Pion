import { ModelRuntime } from '@earendil-works/pi-coding-agent'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, sep } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { AgentBridge } from '../../../src/main/agent/agent-bridge'
import { RunStore } from '../../../src/main/run-store'
import { describeAgentSdkPaths } from '../../../src/host/agent-sdk-paths'
import type { ProviderAuthService } from '../../../src/main/provider-auth'
import type { SessionMeta } from '../../../src/shared/types'

vi.mock('electron', () => { throw new Error('agent host must not load Electron') })
afterEach(() => vi.restoreAllMocks())

type Internals = {
  sessionDirFor(cwd: string): string
  loadSessionList(cwd: string): Promise<SessionMeta[]>
  authService(): ProviderAuthService
}

it('keeps explicit SDK roots separate from userData and stable per bridge without initializing auth', async () => {
  const root = await mkdtemp(join(tmpdir(), 'pion-sdk-host-'))
  const createRuntime = vi.spyOn(ModelRuntime, 'create').mockRejectedValue(new Error('unexpected authentication runtime'))
  const environmentRoot = process.env.PI_CODING_AGENT_DIR
  const cwd = join(root, 'project')
  try {
    for (const folder of ['first', 'second']) {
      const agentDir = join(root, folder)
      const sdkAgentDirPath = vi.fn(() => agentDir)
      const bridge = new AgentBridge(new RunStore(join(root, 'runs.json')), undefined, undefined, undefined, undefined, {
        sdkAgentDirPath, userDataPath: () => join(root, 'ui-profile'), writeClipboardText() {}, async openExternal() {}
      })
      const internals = bridge as unknown as Internals
      expect(sdkAgentDirPath).not.toHaveBeenCalled()
      const bucket = internals.sessionDirFor(cwd)
      expect(bucket.startsWith(join(agentDir, 'sessions') + sep)).toBe(true)
      await mkdir(bucket, { recursive: true })
      const path = join(bucket, 'fixture.jsonl')
      await writeFile(path, JSON.stringify({ type: 'session', version: 3, id: folder, cwd, timestamp: '2026-01-01T00:00:00.000Z' }) + '\n')
      // A later change to the host getter does not move an already scoped bridge.
      sdkAgentDirPath.mockReturnValue(join(root, 'other-root'))
      expect(internals.sessionDirFor(cwd)).toBe(bucket)
      expect((await internals.loadSessionList(cwd)).map(session => [session.id, session.path])).toEqual([[folder, path]])
      expect(internals.authService()).toBe(internals.authService())
      expect(sdkAgentDirPath).toHaveBeenCalledTimes(1)
    }
    expect(process.env.PI_CODING_AGENT_DIR).toBe(environmentRoot)
    expect(createRuntime).not.toHaveBeenCalled()
  } finally { await rm(root, { recursive: true, force: true }) }
})

it('rejects missing or invalid SDK roots without falling back to process defaults', async () => {
  const createRuntime = vi.spyOn(ModelRuntime, 'create').mockRejectedValue(new Error('unexpected runtime'))
  const missing = new AgentBridge(new RunStore('/fixture/runs.json'))
  expect(() => (missing as unknown as Internals).sessionDirFor('/fixture/project')).toThrow('宿主服务尚未接线')
  await expect(missing.getModelProviders()).rejects.toThrow('宿主服务尚未接线')
  const invalid = new AgentBridge(new RunStore('/fixture/runs.json'), undefined, undefined, undefined, undefined, {
    userDataPath: () => '/fixture/profile', sdkAgentDirPath: () => 'relative/root', writeClipboardText() {}, async openExternal() {}
  })
  await expect(invalid.getModelProviders()).rejects.toThrow('SDK agent directory')
  expect(createRuntime).not.toHaveBeenCalled()
})

it('describes SDK paths without mutating its root descriptor', () => {
  const root = '/fixture/agent'
  expect(describeAgentSdkPaths(root)).toEqual({ agentDir: root, auth: join(root, 'auth.json'),
    models: join(root, 'models.json'), modelsStore: join(root, 'models-store.json'), sessions: join(root, 'sessions') })
  expect(Object.isFrozen(describeAgentSdkPaths(root))).toBe(true)
})
