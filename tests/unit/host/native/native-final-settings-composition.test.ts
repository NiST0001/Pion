import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { RpcClient } from '@earendil-works/pi-coding-agent'
import { AgentBridge } from '../../../../src/main/agent/agent-bridge'
import { openAgentService } from '../../../../src/host/agent-service'

const ports = vi.hoisted(() => ({ read: vi.fn(), check: vi.fn() }))
vi.mock('../../../../src/host/native/business/model-catalog', async original => ({
  ...await original<typeof import('../../../../src/host/native/business/model-catalog')>(),
  createNativeModelCatalog: () => ({ read: ports.read, retire() {}, async shutdown() {} })
}))
vi.mock('../../../../src/host/native/business/sdk-catalog-pins.mjs', () => ({ checkSdkCatalog: ports.check }))
const roots: string[] = []
beforeEach(() => {
  ports.read.mockReset().mockResolvedValue({ source: 'fixed-sdk-builtin-and-models-json', providers: [], models: [] })
  ports.check.mockReset().mockResolvedValue({})
})
afterEach(async () => { vi.restoreAllMocks(); await Promise.all(roots.splice(0).map(root => rm(root, { recursive: true, force: true }))) })
async function fixture(readOnly = false) {
  const root = await mkdtemp(join(tmpdir(), 'pion-final-settings-')); roots.push(root)
  const codingRoot = join(root, 'fixed-coding'), aiRoot = join(root, 'fixed-ai')
  await mkdir(codingRoot)
  await writeFile(join(codingRoot, 'package.json'), JSON.stringify({ version: 'fixed-test-version' }))
  const service = await openAgentService({ userData: join(root, 'profile'), sdkAgentDir: join(root, 'agent'),
    nodeExecutable: join(root, 'absent-node'), runtimeEntry: join(root, 'absent-runtime'), readOnly,
    catalogSdkPaths: { codingRoot, aiRoot } }, () => {})
  let revision = 0
  const request = (domain: 'preferences' | 'models', operation: string, args: unknown = {}) => service.request({
    kind: 'request', id: 1, method: 'business.request', params: { domain, operation, target: null, args, intentRevision: ++revision }
  })
  return { service, request, codingRoot, aiRoot }
}
const provider = { providerId: 'local', baseUrl: 'http://localhost:9999/v1', api: 'openai-completions',
  modelIds: ['local-model'], contextWindow: 4096, maxTokens: 1024, reasoning: false, imageInput: false, authHeader: false }

it('composes secret-free provider metadata and global preferences without starting a client', async () => {
  const start = vi.spyOn(RpcClient.prototype, 'start').mockRejectedValue(new Error('Unexpected SDK start'))
  const add = vi.spyOn(AgentBridge.prototype, 'addModelProvider').mockResolvedValue([])
  const h = await fixture()
  try {
    await expect(h.request('preferences', 'read')).resolves.toMatchObject({ payload: { display: { state: 'absent' } } })
    await h.request('models', 'addProvider', provider)
    expect(add).toHaveBeenCalledExactlyOnceWith({ ...provider, apiKey: '' })
    await expect(h.request('models', 'addProvider', { ...provider, apiKey: 'secret' })).rejects.toThrow()
    expect(add).toHaveBeenCalledTimes(1)
    expect(start).not.toHaveBeenCalled()
    expect(ports.check).not.toHaveBeenCalled()
  } finally { await h.service.shutdown() }
})

it('reads about metadata only after the fixed package hash gate and reuses the verified version', async () => {
  const start = vi.spyOn(RpcClient.prototype, 'start').mockRejectedValue(new Error('Unexpected SDK start'))
  const h = await fixture()
  try {
    expect(ports.check).not.toHaveBeenCalled()
    await expect(h.request('preferences', 'about')).resolves.toMatchObject({ payload: { sdkVersion: 'fixed-test-version' } })
    await h.request('preferences', 'about.page', { offset: 0 })
    expect(ports.check).toHaveBeenCalledExactlyOnceWith({ codingRoot: h.codingRoot, aiRoot: h.aiRoot }, 'fixed-test-version')
    expect(ports.read).not.toHaveBeenCalled()
    expect(start).not.toHaveBeenCalled()
  } finally { await h.service.shutdown() }
})

it('keeps the read-only composition closed to business mutations', async () => {
  const add = vi.spyOn(AgentBridge.prototype, 'addModelProvider').mockResolvedValue([])
  const h = await fixture(true)
  try {
    await expect(h.request('models', 'addProvider', provider)).rejects.toThrow('Read-only')
    await expect(h.request('preferences', 'display.set', { patch: { showCost: false } })).rejects.toThrow('Read-only')
    expect(add).not.toHaveBeenCalled()
  } finally { await h.service.shutdown() }
})
