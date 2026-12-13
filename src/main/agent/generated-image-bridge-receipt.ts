import type { SessionEntry } from '@earendil-works/pi-coding-agent'
import type { NativeGeneratedImageBindingVerifier } from '../../host/native/media/generated-images'
import type { NativeConversationTarget } from '../../shared/desktop-protocol/native-conversation'
import { IMAGE_GENERATION_TOOL_NAME as TOOL } from '../../shared/image-generation'
import type { NativeGeneratedImageBinding } from '../../shared/native-generated-images'
import type { NativeGeneratedImageAppendProof } from '../../shared/desktop-protocol/policy-runtime'

export type GeneratedImageScope = { cwd: string; sessionPath: string; sessionId: string }
export type GeneratedImageBranchReader = (target: Readonly<NativeConversationTarget>, check: () => void,
  binding: NativeGeneratedImageBinding) => Promise<{
  present: boolean; assertCurrent(): void
}>

/** #102 private handoff: the FD3 owner supplies its admitted transfer ID at byte
 * commit, then routes the validated worker append proof to the same capture.
 * This ID is the per-pipe generation nonce; tool names and files are correlation
 * checks only. The Store holds assertCurrent/verifyBinding until disposal, with
 * no transferred bytes in these closures and no global result index. Bound host
 * list/preview supply their captured selection guard, call verifyBinding, and
 * recheck the returned guard at publication (preview refreshes membership after
 * decode). No proof is published through the unbound gallery metadata event. */
export function generatedImageBridgeReceipt(scope: GeneratedImageScope, runtimeId: string, toolCallId: string,
  assertCurrent: () => void, readBranch: GeneratedImageBranchReader) {
  let transferId: number | undefined
  let binding: Readonly<NativeGeneratedImageBinding> | undefined
  const verifyBinding: NativeGeneratedImageBindingVerifier = async (target, selector, guard) => {
    const bound = binding
    if (!bound || target.cwd !== scope.cwd || target.sessionPath !== scope.sessionPath || target.sessionId !== scope.sessionId
      || selector.toolCallId !== toolCallId || selector.resultEntryId !== bound.resultEntryId
      || (selector.assistantEntryId !== undefined && selector.assistantEntryId !== bound.assistantEntryId)) return null
    const check = () => { guard(); assertCurrent() }
    check()
    const { present, assertCurrent: branchCurrent } = await readBranch(target, check, bound)
    const current = () => { check(); branchCurrent() }
    current()
    if (!present) return null
    return { binding: bound, assertCurrent: current }
  }
  return { toolCallId, assertCurrent, verifyBinding,
    retained(nonce: number) {
      assertCurrent()
      if (transferId !== undefined || !Number.isSafeInteger(nonce) || nonce < 1) throw new Error('Invalid generated image transfer identity')
      transferId = nonce
    },
    append(proof: NativeGeneratedImageAppendProof) {
      assertCurrent()
      if (binding || transferId === undefined || proof.transferId !== transferId || proof.runtimeId !== runtimeId
        || proof.toolCallId !== toolCallId || proof.sessionPath !== scope.sessionPath || proof.sessionId !== scope.sessionId
        || !proof.assistantEntryId || !proof.toolResultEntryId || proof.assistantEntryId === proof.toolResultEntryId) {
        throw new Error('Generated image append source unverified')
      }
      binding = Object.freeze({ toolCallId, assistantEntryId: proof.assistantEntryId, resultEntryId: proof.toolResultEntryId })
      return binding
    }
  }
}

/** The SDK manager supplies its active ancestry in root-to-leaf order. */
export function isGeneratedImageOnBranch(branch: readonly SessionEntry[], binding: NativeGeneratedImageBinding): boolean {
  let assistant = -1, result = -1
  for (const [index, entry] of branch.entries()) {
    if (entry.type === 'context_edit' && (entry.targetId === binding.assistantEntryId || entry.targetId === binding.resultEntryId)) return false
    if (entry.type !== 'message') continue
    const message = entry.message
    if (message.role === 'assistant') {
      for (const part of message.content) {
        if (part.type !== 'toolCall' || part.id !== binding.toolCallId) continue
        if (assistant !== -1 || entry.id !== binding.assistantEntryId || part.name !== TOOL) return false
        assistant = index
      }
    } else if (message.role === 'toolResult' && message.toolCallId === binding.toolCallId) {
      if (result !== -1 || entry.id !== binding.resultEntryId || message.toolName !== TOOL || message.isError !== false) return false
      result = index
    }
  }
  return assistant >= 0 && result > assistant && !branch.slice(assistant + 1, result).some(entry =>
    entry.type === 'compaction' || entry.type === 'branch_summary'
    || (entry.type === 'message' && (entry.message.role === 'assistant' || entry.message.role === 'user')))
}
