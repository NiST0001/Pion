import { afterEach, expect, it, vi } from 'vitest'
import { DEFAULT_CAPABILITY_PREFERENCES } from '../../../src/shared/capability-settings'

// Pure loader fixtures: no SDK module, profile, server, authentication or network is opened.
afterEach(() => { vi.doUnmock('node:module'); vi.doUnmock('node:fs'); vi.resetModules() })
it('uses the actual config export without reading or pinning SDK package metadata', async () => {
  const loadMcpConfig = vi.fn(() => ({ servers: [], errors: [] }))
  vi.doMock('node:module', () => ({ createRequire: () => () => ({ loadMcpConfig }) }))
  vi.doMock('node:fs', () => ({ readFileSync: () => { throw new Error('SDK metadata must stay unread') } }))
  const { loadCapabilityMcpConfiguration } = await import('../../../src/main/agent/capability-mcp')
  expect(loadCapabilityMcpConfiguration({ cwd: '/fixture/project', agentDir: '/fixture/agent', projectTrusted: false,
    preferences: DEFAULT_CAPABILITY_PREFERENCES }).config.servers).toEqual([])
  expect(loadMcpConfig).toHaveBeenCalledWith({ cwd: '/fixture/project', agentDir: '/fixture/agent', projectTrusted: false })
})
it('reports a missing config export as this operation failure', async () => {
  vi.doMock('node:module', () => ({ createRequire: () => () => ({}) }))
  const { loadCapabilityMcpConfiguration } = await import('../../../src/main/agent/capability-mcp')
  expect(() => loadCapabilityMcpConfiguration({ cwd: '/fixture/project', agentDir: '/fixture/agent', projectTrusted: true,
    preferences: DEFAULT_CAPABILITY_PREFERENCES })).toThrow('无法只读解析')
})
