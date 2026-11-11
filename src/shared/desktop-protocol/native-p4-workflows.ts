import type { VerificationKind, VerificationPlan, VerificationRun } from '../operations'
import type { WorkflowSnapshot } from '../workflows'

export const nativeP4WorkflowOperations = [
  'verification.discover', 'verification.list', 'verification.detail', 'verification.start', 'verification.cancel',
  'workflow.list', 'workflow.detail', 'workflow.create', 'workflow.start', 'workflow.cancel', 'workflow.cleanup', 'workflow.recreateRole',
  'workflow.approvePlan', 'workflow.repair', 'workflow.waiveTests', 'workflow.resume', 'workflow.merge'
] as const
export type NativeP4WorkflowOperation = typeof nativeP4WorkflowOperations[number]
export const nativeP4WorkflowMutations: readonly NativeP4WorkflowOperation[] = [
  'verification.start', 'verification.cancel', 'workflow.create', 'workflow.start', 'workflow.cancel',
  'workflow.cleanup', 'workflow.recreateRole', 'workflow.approvePlan', 'workflow.repair', 'workflow.waiveTests', 'workflow.resume', 'workflow.merge'
]
export interface NativeP4WorkflowTarget { cwd: string; sessionPath?: string | null }
export interface NativeP4WorkflowArgs {
  id?: string
  expectedRevision?: number
  confirmedCwd?: string
  confirmedTargetId?: string
  kinds?: VerificationKind[]
  goal?: string
  role?: 'reviewer' | 'tester'
  confirmedRole?: 'reviewer' | 'tester'
  expectedPlan?: string
  expectedBaseOid?: string
  expectedCandidateOid?: string
  expectedTargetBranch?: string
  expectedCandidateBranch?: string
}
export type NativeP4WorkflowPayload =
  | { plan: VerificationPlan }
  | { runs: VerificationRun[] }
  | { run: VerificationRun }
  | { workflows: WorkflowSnapshot[]; cleanupAvailable?: boolean; recreateAvailable?: boolean; availableOperations?: NativeP4WorkflowOperation[] }
  | { workflow: WorkflowSnapshot; cleanupAvailable?: boolean; recreateAvailable?: boolean; availableOperations?: NativeP4WorkflowOperation[] }

/** Strict own-data whitelist. Target and intentRevision belong to the common envelope. */
export function parseNativeP4WorkflowArgs(operation: string, raw: unknown): NativeP4WorkflowArgs {
  if (!(nativeP4WorkflowOperations as readonly string[]).includes(operation)) throw new Error('unsupported: workflows operation')
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Invalid workflows args')
  const data = Object.getOwnPropertyDescriptors(raw)
  const mutation = nativeP4WorkflowMutations.includes(operation as NativeP4WorkflowOperation)
  const detail = operation.endsWith('.detail') || (mutation && operation !== 'workflow.create' && operation !== 'verification.start')
  const allowed = new Set<string>([
    ...(detail ? ['id', 'expectedRevision'] : []),
    ...(mutation ? ['confirmedCwd'] : []),
    ...(detail && mutation ? ['confirmedTargetId'] : []),
    ...(operation === 'verification.start' ? ['kinds'] : []),
    ...(operation === 'workflow.create' ? ['goal'] : []),
    ...(operation === 'workflow.recreateRole' ? ['role', 'confirmedRole'] : []),
    ...(operation === 'workflow.approvePlan' ? ['expectedPlan'] : []),
    ...(operation === 'workflow.merge' ? ['expectedBaseOid', 'expectedCandidateOid', 'expectedTargetBranch', 'expectedCandidateBranch'] : [])
  ])
  for (const [key, descriptor] of Object.entries(data)) {
    if (!allowed.has(key) || !('value' in descriptor)) throw new Error('Invalid workflows args field')
  }
  const args = Object.fromEntries(Object.entries(data).map(([key, d]) => [key, d.value])) as NativeP4WorkflowArgs
  const text = (v: unknown, max: number) => typeof v === 'string' && v.trim().length > 0 && !v.includes('\0') && v.length <= max
  if (detail && (!text(args.id, 256) || !Number.isSafeInteger(args.expectedRevision) || args.expectedRevision! < 0)) throw new Error('Exact source id/revision required')
  if (mutation && !text(args.confirmedCwd, 4096)) throw new Error('Explicit cwd confirmation required')
  if (detail && mutation && args.confirmedTargetId !== args.id) throw new Error('Explicit target confirmation required')
  if (operation === 'workflow.create' && !text(args.goal, 32768)) throw new Error('Explicit workflow goal required')
  if (operation === 'workflow.recreateRole' && ((args.role !== 'reviewer' && args.role !== 'tester') || args.confirmedRole !== args.role)) throw new Error('Explicit original role confirmation required')
  if (operation === 'workflow.approvePlan' && !text(args.expectedPlan, 262144)) throw new Error('Explicit frozen plan required')
  if (operation === 'workflow.merge' && [args.expectedBaseOid, args.expectedCandidateOid, args.expectedTargetBranch, args.expectedCandidateBranch].some(v => !text(v, 4096))) throw new Error('Explicit original merge source required')
  if (operation === 'verification.start') {
    const kinds = ['typecheck', 'lint', 'test', 'build']
    if (!Array.isArray(args.kinds) || !args.kinds.length || args.kinds.length > 4 || new Set(args.kinds).size !== args.kinds.length || args.kinds.some(k => !kinds.includes(k))) throw new Error('Explicit verification kinds required')
  }
  return args
}
