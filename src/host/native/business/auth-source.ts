import type { ModelProviderAuthType } from '../../../shared/types'
import type { ProviderAuthUi } from '../../../main/agent/provider-auth-ui'
import type { ProviderAuthOperation } from '../../../main/agent/types'
import { isNativeP4UserCode } from '../../../shared/desktop-protocol/native-p4-auth'
import type { NativeP4AuthPorts, NativeP4AuthSource } from './auth'

export interface BridgeProviderAuthBinding {
  /** The Bridge's actual active operation object, never an RPC reconstruction. */
  operation: ProviderAuthOperation
  ui: ProviderAuthUi
}
/** Implemented by the parent Bridge composition, with its canonical auth service.
 * begin must synchronously register the actual operation+UI BEFORE invoking
 * ProviderAuthService.login/logout or any SDK callbacks, then return that call's
 * original Promise including Bridge finally/cache publication. A synchronous
 * throw proves no operation was admitted. Never call an independent auth service.
 * UI options: autoOpenExternal:false; getOperationId reads this captured original
 * operation while it is current; sourceObserver observes state/request changes
 * only after Store publication. Parent may then explicitly read controller state
 * and publish to its current global owner. Observe completion/finally too. No poll.
 */
export interface BridgeProviderAuthPort {
  assertOwner(): void
  /** Actual Bridge field, compared by object identity as well as operationId. */
  getCurrentOperation(): ProviderAuthOperation | null
  /** Public materialized catalogue cache only; null means unavailable. */
  readProviders: NativeP4AuthPorts['readProviders']
  /** Explicit global auth setup only, never invoked by snapshot/render. */
  prepare?(): Promise<void>
  begin(operation: 'login' | 'logout', provider: string, authType: ModelProviderAuthType, operationId: string,
    register: (binding: BridgeProviderAuthBinding) => void): Promise<void>
}

/** Pure adapter: no Store, SDK import, credentials, catalogue loading or fallback.
 * Deliberately supplies no openExternal. Async system-port DI remains a separate
 * parent-owned step; this source alone leaves URL dispatch unsupported.
 */
export function createNativeP4AuthSourcePorts(bridge: BridgeProviderAuthPort): NativeP4AuthPorts {
  return {
    assertOwner: () => bridge.assertOwner(),
    readProviders: () => { bridge.assertOwner(); return bridge.readProviders() },
    ...(bridge.prepare ? { prepare: () => { bridge.assertOwner(); return bridge.prepare!() } } : {}),
    begin(operation, provider, authType, operationId): NativeP4AuthSource {
      bridge.assertOwner()
      let captured: BridgeProviderAuthBinding | null = null
      let registrationOpen = true
      let originalPromise: Promise<void>
      try {
        originalPromise = bridge.begin(operation, provider, authType, operationId, binding => {
          bridge.assertOwner()
          if (!registrationOpen || captured || binding.operation !== bridge.getCurrentOperation()
            || binding.operation.id !== operationId || binding.ui.getOperationId() !== operationId
            || binding.ui.autoOpensExternal) throw new Error('Invalid native auth source registration')
          captured = { operation: binding.operation, ui: binding.ui }
        })
      } finally { registrationOpen = false }
      // Keep the admitted original Promise even if a defective port omitted
      // registration. Reads fail closed and shutdown still waits actual work.
      const binding = (): BridgeProviderAuthBinding => {
        bridge.assertOwner()
        if (!captured || captured.operation !== bridge.getCurrentOperation() || captured.operation.id !== operationId
          || captured.ui.getOperationId() !== operationId) throw new Error('Native auth source unavailable')
        return captured
      }
      return {
        completion: originalPromise,
        read() {
          const { ui, operation: original } = binding()
          const challenge = ui.getChallengeReceipt(original.id)
          const state = ui.getState()
          // Never infer a code from legacy display state, prompt/string parsing,
          // or a same-ID operation. Only the original device_code receipt qualifies.
          const device = operation === 'login' && state?.phase === 'waiting' && !challenge
            && !original.controller.signal.aborted ? ui.getDeviceCodeReceipt(original) : null
          return {
            receipt: ui.getSourceReceipt(), state,
            deviceCode: device && isNativeP4UserCode(device.userCode)
              ? { receipt: device.receipt, userCode: device.userCode } : null,
            challenge: challenge && (challenge.request.method === 'input' || challenge.request.method === 'select') ? {
              receipt: challenge.receipt, requestId: challenge.request.id,
              method: challenge.request.method, title: challenge.request.title,
              secret: challenge.request.secret === true,
              ...(challenge.request.placeholder ? { placeholder: challenge.request.placeholder } : {}),
              ...(challenge.request.options ? { options: [...challenge.request.options] } : {})
            } : null
          }
        },
        // Retirement deliberately bypasses assertOwner for cancellation of the
        // captured operation only. It never substitutes a cancellation Promise.
        cancel() { if (captured) captured.ui.cancel(captured.operation) },
        reply(receipt, response) {
          const { ui, operation: original } = binding()
          ui.replySource(original.id, receipt, response)
        }
      }
    }
  }
}
