import type { AgentBridge } from '../../../main/agent/agent-bridge'
import type { QuestionSettingsStore } from '../../../main/question-settings'
import type { CapabilitySettingsUpdate } from '../../../shared/capability-settings'
import type { QuestionSettings } from '../../../shared/question-settings'
import { NATIVE_P4_CAPABILITY_OPERATIONS, parseNativeP4CapabilityArgs, type NativeP4ModeMutationArgs, type NativeP4PolicyResetArgs, type NativeP4PolicySetArgs } from '../../../shared/desktop-protocol/native-p4-capabilities'
import type { NativeBusinessContext, NativeBusinessDomain } from './types'

/** Composition supplies the already configured Bridge and its existing Store.
 * CapabilitySettingsStore remains owned/configured by Bridge. No SDK factory here.
 * assertCurrent must fence connection AND exact selected target (including ABA).
 */
export interface NativeP4ModeSnapshot {
  backendId: string
  mode: 'plan' | 'build' | null
  yolo: boolean
  active: boolean
}
/** Reads are pure memory; mutations stay on this exact retained client. */
export interface NativeP4ModeLease {
  /** Pure preflight over the captured existing runtime, excluding its own slot. */
  assertMutable?(): void
  assertCurrent(): void
  read(): NativeP4ModeSnapshot
  setPlan(enabled: boolean): Promise<void>
  setYolo(enabled: boolean): Promise<void>
}
export interface NativeP4CapabilitiesPorts {
  captureModeControl?(context: NativeBusinessContext): NativeP4ModeLease | null
  bridge: Pick<AgentBridge, 'getCapabilitySettings' | 'updateCapabilitySettings' | 'setNativeToolPermissionPolicy'>
  readPolicy: AgentBridge['readNativeToolPermissionPolicy']
  questions?: Pick<QuestionSettingsStore, 'get' | 'set'>
}
export function createNativeP4CapabilitiesDomain(ports: NativeP4CapabilitiesPorts): NativeBusinessDomain {
  let retired = false
  const pending = new Set<Promise<unknown>>()
  let mutation: Promise<unknown> | undefined
  const guard = (ctx: NativeBusinessContext) => {
    if (retired) throw new Error('owner-retired')
    ctx.assertCurrent()
  }
  return {
    domain: 'capabilities', operations: NATIVE_P4_CAPABILITY_OPERATIONS,
    parse: parseNativeP4CapabilityArgs,
    execute(operation, raw, ctx) {
      // Defense in depth for direct composition callers; capture immutable data.
      const args = parseNativeP4CapabilityArgs(operation, raw)
      guard(ctx)
      const target = ctx.target
      if (!target) throw new Error('exact-target-required')
      const cwd = target.cwd
      const writing = ['update', 'policy.set', 'policy.reset', 'question.set', 'yolo.set', 'plan.set'].includes(operation)
      if (writing && mutation) throw new Error('operation-pending')
      const run = async () => {
        guard(ctx)
        let result: unknown
        try { switch (operation) {
          case 'mode.get':
          case 'yolo.set':
          case 'plan.set': {
            const lease = ports.captureModeControl?.(ctx)
            if (!lease) return { supported: false, reason: 'existing-backend-unavailable', operation }
            const mutationArgs = operation === 'mode.get' ? undefined : args as NativeP4ModeMutationArgs
            const readCurrent = () => {
              lease.assertCurrent(); guard(ctx)
              const snapshot = lease.read()
              if (mutationArgs && snapshot.backendId !== mutationArgs.expectedBackendId) throw new Error('mode-backend-mismatch')
              return snapshot
            }
            const before = readCurrent()
            if (mutationArgs) {
              if (!before.active) throw new Error('mode-backend-inactive')
              // The retained core lease rechecks its real owner, deny/mode and pending
              // gates at the actual call boundary; this receipt never grants authority.
              if (operation === 'yolo.set') await lease.setYolo(mutationArgs.enabled)
              if (operation === 'plan.set') await lease.setPlan(mutationArgs.enabled)
            }
            result = readCurrent()
            break
          }
          case 'snapshot': result = await ports.bridge.getCapabilitySettings(cwd, () => guard(ctx)); break
          case 'update': result = await ports.bridge.updateCapabilitySettings({ ...(args as Omit<CapabilitySettingsUpdate, 'cwd'>), cwd }, () => guard(ctx)); break
          // Delegate partial merges/reset to the same policy owner as approvals.
          // No per-request approval op or canRemember/risk bypass is exposed.
          case 'policy.get': result = await ports.readPolicy(cwd, () => guard(ctx)); break
          case 'policy.set':
          case 'policy.reset': {
            const { expectedRevision } = args as NativeP4PolicyResetArgs
            result = await ports.bridge.setNativeToolPermissionPolicy(cwd, operation === 'policy.reset' ? null : (args as NativeP4PolicySetArgs).rules, expectedRevision, () => guard(ctx))
            break
          }
          case 'question.get':
            if (!ports.questions) return { supported: false, reason: 'not-supported', operation }
            result = await ports.questions.get(); break
          case 'question.set':
            if (!ports.questions) return { supported: false, reason: 'not-supported', operation }
            result = await ports.questions.set(args as QuestionSettings, () => guard(ctx)); break
          default: throw new Error('not-supported')
        } } catch (error) { guard(ctx); throw error }
        guard(ctx)
        return result
      }
      const promise = run()
      pending.add(promise)
      if (writing) mutation = promise
      const clear = () => { pending.delete(promise); if (mutation === promise) mutation = undefined }
      void promise.then(clear, clear)
      return promise
    },
    retire() { retired = true },
    async shutdown() {
      retired = true
      while (pending.size) await Promise.allSettled([...pending])
    }
  }
}
