// Test-only: explicitly imported by isolated SDK fixtures. No auth or network.
import { createFauxCore, fauxAssistantMessage, fauxToolCall } from '@earendil-works/pi-ai/providers/faux'

export type P1FixtureCall =
  | { name: 'read'; path: string }
  | { name: 'write'; path: string; content: string }
  | { name: 'bash'; command: string }

/** One SDK tool call per model turn followed by a deterministic final reply. */
export function createP1AgentProvider(calls: readonly P1FixtureCall[]) {
  const fixture = createFauxCore({ api: 'pion-p1-fixture', provider: 'pion-p1-fixture', models: [{ id: 'pion-p1-fixture' }] })
  const blocks = calls.map((call, index) => {
    switch (call.name) {
      case 'read': return fauxToolCall('read', { path: call.path }, { id: `p1-fixture-${index}` })
      case 'write': return fauxToolCall('write', { path: call.path, content: call.content }, { id: `p1-fixture-${index}` })
      case 'bash': return fauxToolCall('bash', { command: call.command }, { id: `p1-fixture-${index}` })
    }
  })
  fixture.setResponses([...blocks.map(block => fauxAssistantMessage([block], { stopReason: 'toolUse' })), fauxAssistantMessage('P1 fixture complete')])
  return fixture
}
