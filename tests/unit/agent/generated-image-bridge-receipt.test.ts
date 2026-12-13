import { expect, it, vi } from 'vitest'
import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import { generatedImageBridgeReceipt, isGeneratedImageOnBranch } from '../../../src/main/agent/generated-image-bridge-receipt'
import { IMAGE_GENERATION_TOOL_NAME as toolName } from '../../../src/shared/image-generation'

const scope = { cwd: '/work', sessionPath: '/sessions/one.jsonl', sessionId: 'session' }
const target = { ...scope, selectionRevision: 1 }
const binding = { toolCallId: 'call', resultEntryId: 'result' }
const proof = { ...scope, transferId: 8, runtimeId: 'runtime', toolCallId: 'call', assistantEntryId: 'assistant', toolResultEntryId: 'result' }
const entries = [
  { type: 'message', id: 'assistant', parentId: null, message: { role: 'assistant', content: [{ type: 'toolCall', name: toolName, id: 'call' }] } },
  { type: 'message', id: 'result', parentId: 'assistant', message: { role: 'toolResult', toolName, toolCallId: 'call', isError: false } },
  { type: 'message', id: 'other', parentId: 'assistant', message: { role: 'user' } }
] as SessionEntry[]
const current = () => {}

it('binds only after the exact retained FD3 generation and accepts the append once', async () => {
  const read = vi.fn(async () => ({ present: true, assertCurrent: current }))
  const receipt = generatedImageBridgeReceipt(scope, 'runtime', 'call', current, read)
  expect(() => receipt.append(proof)).toThrow()
  receipt.retained(8)
  for (const changed of [{ transferId: 9 }, { runtimeId: 'replacement' }, { sessionId: 'copy' }, { toolCallId: 'nested' }]) {
    expect(() => receipt.append({ ...proof, ...changed })).toThrow()
  }
  expect(await receipt.verifyBinding(target, binding, current)).toBeNull()
  expect(read).not.toHaveBeenCalled()
  receipt.append(proof)
  expect(() => receipt.append(proof)).toThrow()
  expect(await receipt.verifyBinding(target, { ...binding, assistantEntryId: 'other' }, current)).toBeNull()
  expect(await receipt.verifyBinding(target, binding, current)).toMatchObject({ binding: { ...binding, assistantEntryId: 'assistant' } })
})

it('rechecks current ancestry for a retained image and retires stale publication guards', async () => {
  let leaf = 'result'
  let revision = 0
  const receipt = generatedImageBridgeReceipt(scope, 'runtime', 'call', current, async (_target, _check, bound) => {
    const captured = revision
    return { present: isGeneratedImageOnBranch([entries[0], entries[leaf === 'result' ? 1 : 2]], bound), assertCurrent() { if (revision !== captured) throw new Error('branch changed') } }
  })
  receipt.retained(8)
  receipt.append(proof)
  const first = await receipt.verifyBinding(target, binding, current)
  expect(first).not.toBeNull()
  leaf = 'other'; revision++
  expect(() => first!.assertCurrent()).toThrow('branch changed')
  expect(await receipt.verifyBinding(target, binding, current)).toBeNull()
  leaf = 'result'; revision++
  expect(await receipt.verifyBinding({ ...target, selectionRevision: 2 }, binding, current)).not.toBeNull()
  expect(() => first!.assertCurrent()).toThrow('branch changed')
})
