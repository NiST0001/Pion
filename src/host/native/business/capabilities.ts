import type { AgentBridge } from '../../../main/agent/agent-bridge'
import type { QuestionSettingsStore } from '../../../main/question-settings'
import type { CapabilitySettingsUpdate } from '../../../shared/capability-settings'
import type { QuestionSettings } from '../../../shared/question-settings'
import { NATIVE_P4_CAPABILITY_OPERATIONS, parseNativeP4CapabilityArgs, type NativeP4ModeMutationArgs, type NativeP4PolicyResetArgs, type NativeP4PolicySetArgs } from '../../../shared/desktop-protocol/native-p4-capabilities'
import { publishNativeBusinessWrite, type NativeBusinessContext, type NativeBusinessDomain } from './types'
import { nativeBusinessLane } from './registry'

/** Composition supplies the already configured Bridge and its existing Store.
 * CapabilitySettingsStore remains owned/configured by Bridge. No SDK factory here.
 * assertCurrent must fence connection AND exact selected target (including ABA).
 */
export interface NativeP4ModeSnapshot {
  backendId: string
  mode: 'plan' | 'build' | null
  yolo: boolean
  subagents?: boolean
  active: boolean
}
/** Reads are pure memory; mutations stay on this exact retained client. */
export interface NativeP4ModeLease {
  /** Pure preflight over the captured existing runtime, excluding its own slot. */
  assertMutable?(kind: 'plan' | 'yolo'): void
  assertCurrent(): void
  read(): NativeP4ModeSnapshot
  setPlan(enabled: boolean): Promise<void>
  setYolo(enabled: boolean): Promise<void>
  setSubagents?(enabled: boolean): Promise<void>
}
export interface NativeP4CapabilitiesPorts {
  captureModeControl?(context: NativeBusinessContext): NativeP4ModeLease | null
  bridge: Pick<AgentBridge, 'getCapabilitySettings' | 'updateCapabilitySettings' | 'setNativeToolPermissionPolicy'>
  readPolicy: AgentBridge['readNativeToolPermissionPolicy']
  questions?: Pick<QuestionSettingsStore, 'get' | 'set'>
  trust?: {
    get(cwd: string): ReturnType<AgentBridge['getProjectTrust']> | Promise<ReturnType<AgentBridge['getProjectTrust']>>
    set(cwd: string, trusted: boolean | null, guard?: () => void): ReturnType<AgentBridge['setProjectTrust']>
  }
}
function parseArgs(operation: string, raw: unknown) {
  if (operation === 'trust.get' || operation === 'trust.set') {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('invalid-trust-args')
    if (Object.getPrototypeOf(raw) !== Object.prototype && Object.getPrototypeOf(raw) !== null) throw new Error('invalid-trust-args')
    const descriptors = Object.getOwnPropertyDescriptors(raw)
    if (Reflect.ownKeys(raw).some(key => typeof key !== 'string' || !('value' in descriptors[key]))) throw new Error('invalid-trust-args')
    const args = raw as Record<string, unknown>
    const keys = Object.keys(descriptors)
    if (operation === 'trust.get' ? keys.length !== 0
      : keys.length !== 1 || keys[0] !== 'trusted' || (typeof args.trusted !== 'boolean' && args.trusted !== null)) throw new Error('invalid-trust-args')
    return args
  }
  return parseNativeP4CapabilityArgs(operation, raw)
}
export function createNativeP4CapabilitiesDomain(ports: NativeP4CapabilitiesPorts): NativeBusinessDomain {
  let retired = false
  const pending = new Set<Promise<unknown>>()
  const mutations = new Map<string, Promise<unknown>>()
  const guard = (ctx: NativeBusinessContext) => {
    if (retired) throw new Error('owner-retired')
    ctx.assertCurrent()
  }
  return {
    domain: 'capabilities', operations: [...NATIVE_P4_CAPABILITY_OPERATIONS, 'trust.get', 'trust.set'],
    execute(operation, raw, ctx) {
      const args = parseArgs(operation, raw)
      guard(ctx)
      const target = ctx.target
      const global = ['question.get', 'question.set', 'snapshot', 'update'].includes(operation)
      if (!target && !global) throw new Error('exact-target-required')
      const cwd = target?.cwd as string
      const writing = ['update', 'policy.set', 'policy.reset', 'question.set', 'trust.set', 'yolo.set', 'plan.set', 'subagents.set'].includes(operation)
      const lane = nativeBusinessLane('capabilities', operation, target)
      if (writing && mutations.has(lane)) throw new Error('operation-pending')
      const run = async () => {
        guard(ctx)
        let result: unknown
        switch (operation) {
          case 'mode.get':
          case 'subagents.set':
          case 'yolo.set':
          case 'plan.set': {
            // Draft Plan is a local choice applied by first Send.
            const lease = operation === 'plan.set' && !target?.sessionPath ? null : ports.captureModeControl?.(ctx)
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
              if (operation === 'subagents.set') {
                if (!lease.setSubagents) throw new Error('subagents-unavailable')
                await lease.setSubagents(mutationArgs.enabled)
              }
            }
            return mutationArgs ? publishNativeBusinessWrite(readCurrent) : readCurrent()
          }
          case 'trust.get':
          case 'trust.set':
            if (!ports.trust) return { supported: false, reason: 'not-supported', operation }
            result = operation === 'trust.get' ? await ports.trust.get(cwd)
              : await ports.trust.set(cwd, (args as { trusted: boolean | null }).trusted, () => guard(ctx))
            break
          case 'snapshot': result = await ports.bridge.getCapabilitySettings(target?.cwd, () => guard(ctx)); break
          case 'update': result = await ports.bridge.updateCapabilitySettings({ ...(args as Omit<CapabilitySettingsUpdate, 'cwd'>), cwd: target?.cwd }, () => guard(ctx)); break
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
        }
        if (!writing) guard(ctx)
        return result
      }
      const promise = run()
      pending.add(promise)
      if (writing) mutations.set(lane, promise)
      const clear = () => { pending.delete(promise); if (mutations.get(lane) === promise) mutations.delete(lane) }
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
