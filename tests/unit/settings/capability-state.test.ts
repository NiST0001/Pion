import { RpcClient } from '@earendil-works/pi-coding-agent'
import { describe, expect, it, vi } from 'vitest'
import { capabilityCommandFrom, setSdkThinkingLevel } from '../../../src/main/agent/capability-state'

it('accepts the unique owned compiled Plan source and preserves the ordinary CLI source', () => {
  const path = '/profile/runtime/pion-plan-mode-extension.ts'
  const command = { name: 'plan', source: 'extension' as const,
    sourceInfo: { path: '<inline:pion-owned-plan-mode>', source: 'inline' as const, scope: 'temporary' as const, origin: 'top-level' as const } }
  expect(capabilityCommandFrom([command], 'plan', path)).toBe(true)
  expect(capabilityCommandFrom([command, command], 'plan', path)).toBe(false)
  expect(capabilityCommandFrom([{ ...command, sourceInfo: { ...command.sourceInfo, source: 'cli' } }], 'plan', path)).toBe(false)
  expect(capabilityCommandFrom([{ ...command, sourceInfo: { ...command.sourceInfo, path: '<inline:user-plan>' } }], 'plan', path)).toBe(false)
  expect(capabilityCommandFrom([{ ...command, sourceInfo: { ...command.sourceInfo, path, source: 'cli' } }], 'plan', path)).toBe(true)
})

/** Real SDK correlation and decoder; the only external boundary is an in-memory pipe. */
describe('thinking setter response', () => {
  it.each(['not supported', 'Timeout waiting for response to set_thinking_level'])(
    'returns the matched error without changing concurrent SDK decoders: %s', async message => {
      const client = new RpcClient()
      const wire = client as unknown as { process: unknown; handleLine(line: string): void; getData: unknown; send: unknown }
      const { getData, send } = wire
      const write = vi.fn((line: string) => {
        const request = JSON.parse(line)
        queueMicrotask(() => wire.handleLine(JSON.stringify({
          type: 'response', id: request.id, command: request.type, success: false,
          error: request.type === 'set_thinking_level' ? message : 'export denied'
        })))
      })
      wire.process = { exitCode: null, stdin: { destroyed: false, writable: true, write } }
      const thinking = setSdkThinkingLevel(client, 'high')
      expect(wire.send).toBe(send)
      expect(wire.getData).toBe(getData)
      const exporting = client.exportHtml('/private/session.html')
      await Promise.all([expect(thinking).rejects.toThrow(message), expect(exporting).rejects.toThrow('export denied')])
      expect(write.mock.calls.map(([line]) => JSON.parse(line))).toEqual([
        { type: 'set_thinking_level', level: 'high', id: 'req_1' },
        { type: 'export_html', outputPath: '/private/session.html', id: 'req_2' }
      ])
      expect(Object.hasOwn(wire, 'getData')).toBe(false)
      expect(Object.hasOwn(wire, 'send')).toBe(false)
    }
  )
})
