import type { NativeGeneratedImageClaimer } from '../../../host/native/media/generated-images'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { NativeGeneratedImageAppendProof, NativeGeneratedImageTransfer } from '../../../shared/desktop-protocol/policy-runtime'
import type { generatedImageBridgeReceipt, GeneratedImageScope } from '../generated-image-bridge-receipt'

type Source = ReturnType<typeof generatedImageBridgeReceipt>
interface Admission {
  observer(receipt: object, scope: GeneratedImageScope): Promise<void>
  source: Source
  scope: GeneratedImageScope
  execution(): void
}

/** The gallery claims bytes once. Only the original policy pipe can bind the later SDK append. */
export class GeneratedImageHandoff {
  private readonly receipts = new WeakMap<object, {
    scope: GeneratedImageScope
    bytes: Uint8Array
    details: NativeGeneratedImageTransfer['details']
    claim(owner: () => void): void
    source: Source
  }>()

  claimer(target: NativeConversationTarget, assertCurrent: () => void): NativeGeneratedImageClaimer {
    const { cwd, sessionPath, sessionId } = target
    return receipt => {
      // Destructive consume precedes admission, including stale-owner rejection.
      const transported = this.receipts.get(receipt)
      this.receipts.delete(receipt)
      assertCurrent()
      if (!transported || transported.scope.cwd !== cwd || transported.scope.sessionPath !== sessionPath
        || transported.scope.sessionId !== sessionId) return undefined
      const { assertCurrent: sourceCurrent, toolCallId, verifyBinding } = transported.source
      sourceCurrent()
      transported.claim(assertCurrent)
      return { cwd, bytes: transported.bytes, details: transported.details, toolCallId, verifyBinding,
        assertCurrent: () => { assertCurrent(); sourceCurrent() } }
    }
  }

  openPipe(admit: (header: NativeGeneratedImageTransfer, retired: () => boolean) => Admission) {
    let retired = false
    const retained = new Map<number, { source: Source; owner(): void }>()
    return {
      generatedImageConsumer: (header: NativeGeneratedImageTransfer) => {
        const { observer, source, scope, execution } = admit(header, () => retired)
        let consumed = false
        return Object.assign(async (bytes: Uint8Array, transferId: number) => {
          if (consumed) throw new Error('Generated image source consumed')
          consumed = true
          execution()
          const receipt = Object.freeze({})
          let claimedOwner: (() => void) | undefined
          this.receipts.set(receipt, { scope, bytes, details: header.details, source,
            claim: owner => { claimedOwner = owner } })
          try {
            await observer(receipt, scope)
            const owner = claimedOwner
            if (!owner) throw new Error('Generated image receipt unclaimed')
            owner()
            execution()
            if (retained.has(transferId)) throw new Error('Duplicate generated image transfer')
            source.retained(transferId)
            retained.set(transferId, { source, owner })
          } finally { this.receipts.delete(receipt) }
        }, { assertCurrent: execution })
      },
      generatedImageBind: (proof: NativeGeneratedImageAppendProof) => {
        const pending = retained.get(proof.transferId)
        if (!pending) throw new Error('Generated image retained source missing')
        retained.delete(proof.transferId)
        // FD3 authenticates the append independently of stdout completion
        // order and the lifetime of the original usage/run receipt.
        pending.owner()
        pending.source.append(proof)
      },
      retire() {
        retired = true
        retained.clear()
      }
    }
  }
}
