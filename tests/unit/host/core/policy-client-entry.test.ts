import { readFile } from 'node:fs/promises'
import { expect, it } from 'vitest'
import { parseAgentRequest } from '../../../../src/shared/desktop-protocol/agent'
import { parseDesktopJson } from '../../../../src/shared/desktop-protocol/handshake'

it('accepts escaped business text within its frame budget without enlarging handshake parsing', () => {
  const message = '\\'.repeat(9000)
  const text = JSON.stringify({ kind: 'request', id: 1, method: 'agent.send', params: { message } })
  expect(text.length).toBeGreaterThan(16384)
  expect(parseDesktopJson(text).ok).toBe(false)
  expect(parseAgentRequest(text).params).toEqual({ message })
  expect(() => parseAgentRequest(JSON.stringify({ kind: 'request', id: 2, method: 'agent.send', params: { message: 'x'.repeat(12001) } }))).toThrow()
})

it('preserves the generated gate API at the actual configured policy-client entry', async () => {
  const config = await readFile(new URL('../../../../scripts/native-dev-runtime.mjs', import.meta.url), 'utf8')
  expect(config).toMatch(/'policy-client':\s*'src\/host\/policy-client\.ts'/)
  expect(config).toContain("preserveEntrySignatures: 'strict'")
  expect(config).toMatch(/outputs\.get\('policy-client\.mjs'\)/)
  expect(config).toMatch(/\['recordPermissionIntent', 'takePermissionIntent'\]\.some\(name => !policy\.exports\.includes\(name\)\)/)
  const policy = await import('../../../../src/host/policy-client')
  expect(typeof policy.recordPermissionIntent).toBe('function')
  expect(typeof policy.takePermissionIntent).toBe('function')
})
