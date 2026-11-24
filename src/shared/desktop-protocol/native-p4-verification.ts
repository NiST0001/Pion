import type { VerificationKind, VerificationPlan, VerificationPolicy, VerificationRun } from '../operations'

export const nativeP4VerificationOperations = [
  'verification.discover', 'verification.list', 'verification.detail', 'verification.start', 'verification.cancel',
  'verification.policy.get', 'verification.policy.set', 'verification.repair'
] as const
export type NativeP4VerificationOperation = typeof nativeP4VerificationOperations[number]
export interface NativeP4VerificationArgs {
  id?: string
  expectedRevision?: number
  confirmedCwd?: string
  confirmedTargetId?: string
  kinds?: VerificationKind[]
  autoRun?: boolean
  autoRepair?: boolean
  maxRepairAttempts?: number
  selectedKinds?: VerificationKind[]
}
export type NativeP4VerificationPayload =
  | { plan: VerificationPlan }
  | { runs: VerificationRun[] }
  | { run: VerificationRun }
  | { policy: VerificationPolicy }
  | { repairRunId: string }

/** Strict own-data whitelist. Target and intentRevision belong to the common envelope. */
export function parseNativeP4VerificationArgs(operation: string, raw: unknown): NativeP4VerificationArgs {
  if (!(nativeP4VerificationOperations as readonly string[]).includes(operation)) throw new Error('unsupported: verification operation')
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Invalid verification args')
  const data = Object.getOwnPropertyDescriptors(raw)
  const start = operation === 'verification.start'
  const cancel = operation === 'verification.cancel'
  const repair = operation === 'verification.repair'
  const policy = operation === 'verification.policy.set'
  const detail = operation === 'verification.detail' || cancel || repair
  const mutation = start || cancel || repair || policy
  const allowed = new Set<string>([
    ...(detail ? ['id', 'expectedRevision'] : []),
    ...(mutation ? ['confirmedCwd'] : []),
    ...(cancel || repair ? ['confirmedTargetId'] : []),
    ...(start ? ['kinds'] : []),
    ...(policy ? ['autoRun', 'autoRepair', 'maxRepairAttempts', 'selectedKinds'] : [])
  ])
  for (const [key, descriptor] of Object.entries(data)) {
    if (!allowed.has(key) || !('value' in descriptor)) throw new Error('Invalid verification args field')
  }
  const args = Object.fromEntries(Object.entries(data).map(([key, d]) => [key, d.value])) as NativeP4VerificationArgs
  const text = (v: unknown, max: number) => typeof v === 'string' && v.trim().length > 0 && !v.includes('\0') && v.length <= max
  if (detail && (!text(args.id, 256) || !Number.isSafeInteger(args.expectedRevision) || args.expectedRevision! < 0)) throw new Error('Exact source id/revision required')
  if (mutation && !text(args.confirmedCwd, 4096)) throw new Error('Explicit cwd confirmation required')
  if ((cancel || repair) && args.confirmedTargetId !== args.id) throw new Error('Explicit target confirmation required')
  const checkKinds = (value: unknown) => {
    const kinds = ['typecheck', 'lint', 'test', 'build']
    if (!Array.isArray(value) || !value.length || value.length > 4 || new Set(value).size !== value.length
      || [...value].some(k => !kinds.includes(k))) throw new Error('Explicit verification kinds required')
  }
  if (start) checkKinds(args.kinds)
  if (policy) {
    if (Object.keys(data).length < 2) throw new Error('Explicit verification policy patch required')
    for (const key of ['autoRun', 'autoRepair'] as const) {
      if (Object.hasOwn(data, key) && typeof args[key] !== 'boolean') throw new Error('Invalid verification policy toggle')
    }
    if (Object.hasOwn(data, 'maxRepairAttempts') && (!Number.isInteger(args.maxRepairAttempts)
      || args.maxRepairAttempts! < 0 || args.maxRepairAttempts! > 3)) throw new Error('Invalid repair limit')
    if (Object.hasOwn(data, 'selectedKinds')) checkKinds(args.selectedKinds)
  }
  return args
}
