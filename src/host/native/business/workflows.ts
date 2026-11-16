import { isAbsolute, resolve } from 'node:path'
import type { NativeBusinessDomain } from './types'
import type { VerificationService } from '../../../main/verification'
import type { WorkflowManager } from '../../../main/workflow-manager'
import type { WorkflowSnapshot } from '../../../shared/workflows'
import {
  nativeP4WorkflowOperations, nativeP4WorkflowMutations, parseNativeP4WorkflowArgs, type NativeP4WorkflowOperation,
  type NativeP4WorkflowPayload, type NativeP4WorkflowTarget
} from '../../../shared/desktop-protocol/native-p4-workflows'

export interface NativeP4WorkflowsPorts {
  /** Already-loaded original services. Composition retains lifecycle and event ownership. */
  verification?: Pick<VerificationService, 'discover' | 'listRuns' | 'start' | 'cancel'>
  workflows?: Pick<WorkflowManager, 'list' | 'get' | 'create' | 'start' | 'cancel'> & Partial<Pick<WorkflowManager, 'cleanup' | 'recreateRoleFromReceipt' | 'approvePlan' | 'repair' | 'waiveTests' | 'resume' | 'merge'>>
  /** Composition-owned Bridge mutation lane + policy execution lease. Keep the
   * captured guard installed through the original cleanup Promise and all Git/FS
   * close; its callback must execute at most once, never race a timeout/cancel.
   * Shared by cleanup and receipt-only detached-role recreation; composition
   * retains this existing port name for the same policy/Bridge lifecycle lane. */
  withCleanupMutation?: (cwd: string, assertCaptured: () => void, execute: () => Promise<WorkflowSnapshot>) => Promise<WorkflowSnapshot>
  /** Pure checks; never approve trust, prepare a worker, or initialize an SDK. */
  assertTrusted?: (cwd: string) => void
  /** Checks original service preparation/RPC/process/stdio isolation, including unknown close. */
  assertMutationReady?: (cwd: string, operation: NativeP4WorkflowOperation) => void
}
export interface NativeP4WorkflowsContext {
  target: NativeP4WorkflowTarget | null
  intentRevision: number
  /** Host-captured owner/selection/connection generation check, never wire authority. */
  assertCurrent: () => void
}

/** No stores, factories, timers, shutdown, event subscriptions or automatic execution. */
export function createNativeP4WorkflowsDomain(ports: NativeP4WorkflowsPorts) {
  const pending = new Set<string>()
  let retired = false
  const domain = {
    domain: 'workflows' as const,
    operations: nativeP4WorkflowOperations,
    parse: parseNativeP4WorkflowArgs,
    retire() { retired = true },
    async execute(operation: string, rawArgs: unknown, context: NativeP4WorkflowsContext): Promise<NativeP4WorkflowPayload> {
      const { target, intentRevision } = context
      const assertCurrent = () => { context.assertCurrent(); if (retired) throw new Error('Workflows owner retired') }
      assertCurrent()
      const args = parseNativeP4WorkflowArgs(operation, rawArgs)
      if (!target || !isAbsolute(target.cwd) || resolve(target.cwd) !== target.cwd || target.cwd.includes('\0')) throw new Error('Explicit canonical cwd required')
      if (target.sessionPath != null && (!isAbsolute(target.sessionPath) || resolve(target.sessionPath) !== target.sessionPath || target.sessionPath.includes('\0'))) throw new Error('Explicit canonical session path required')
      if (!Number.isSafeInteger(intentRevision) || intentRevision <= 0) throw new Error('Invalid workflows intent revision')
      const op = operation as NativeP4WorkflowOperation
      const verification = op.startsWith('verification.')
      if (verification ? !ports.verification : !ports.workflows) throw new Error('unsupported: workflows service is not wired')
      const mutation = nativeP4WorkflowMutations.includes(op)
      const cleanupAvailable = Boolean(ports.workflows?.cleanup && ports.withCleanupMutation && ports.assertTrusted && ports.assertMutationReady)
      const recreateAvailable = Boolean(cleanupAvailable && ports.workflows?.recreateRoleFromReceipt)
      const transitions = ['approvePlan', 'repair', 'waiveTests', 'resume', 'merge'] as const
      const availableOperations = transitions.filter(method => Boolean(ports.workflows?.[method] && ports.assertTrusted && ports.assertMutationReady && (method !== 'merge' || ports.withCleanupMutation))).map(method => `workflow.${method}` as NativeP4WorkflowOperation)
      if (transitions.some(method => op === `workflow.${method}`) && !availableOperations.includes(op)) throw new Error('unsupported: original workflow transition is not wired')
      if (op === 'workflow.recreateRole' && !recreateAvailable) throw new Error('unsupported: original workflow role recreation transaction is not wired')
      if (op === 'workflow.cleanup' && !cleanupAvailable) throw new Error('unsupported: original workflow cleanup transaction is not wired')
      const check = () => {
        assertCurrent()
        if (mutation) {
          if (args.confirmedCwd !== target.cwd) throw new Error('Workflow cwd confirmation changed')
          if (!ports.assertTrusted || !ports.assertMutationReady) throw new Error('unsupported: workflows mutation guards are not wired')
          ports.assertTrusted(target.cwd)
          // Composition must allow joining cancellation while retaining original resource slots.
          ports.assertMutationReady(target.cwd, op)
        }
      }
      const runSource = () => {
        const run = ports.verification!.listRuns(target.cwd, target.sessionPath ?? undefined).find(r => r.id === args.id)
        if (!run || run.cwd !== target.cwd || (target.sessionPath != null && run.sessionPath !== target.sessionPath) || run.revision !== args.expectedRevision) throw new Error('Stale verification source id/revision')
        return run
      }
      const workflowSource = () => {
        const workflow = ports.workflows!.get(args.id!)
        if (!workflow || workflow.cwd !== target.cwd || workflow.revision !== args.expectedRevision) throw new Error('Stale workflow source id/revision')
        if (op === 'workflow.approvePlan' && (workflow.state !== 'awaiting_plan' || !workflow.plan || workflow.plan !== args.expectedPlan)) throw new Error('Stale frozen workflow plan')
        if (op === 'workflow.repair' && (workflow.state !== 'blocked' || workflow.repairAttempts >= workflow.maxRepairAttempts || !workflow.plan || !workflow.worktrees.implementer)) throw new Error('Workflow repair is unavailable')
        if (op === 'workflow.waiveTests' && (workflow.state !== 'blocked' || workflow.blockedReason !== 'no-verification')) throw new Error('Workflow test waiver is unavailable')
        if (op === 'workflow.resume' && workflow.state !== 'interrupted') throw new Error('Workflow resume is unavailable')
        if (op === 'workflow.merge' && (workflow.state !== 'awaiting_merge' || workflow.baseOid !== args.expectedBaseOid || workflow.candidateOid !== args.expectedCandidateOid || workflow.targetBranch !== args.expectedTargetBranch || workflow.candidateBranch !== args.expectedCandidateBranch || workflow.review?.verdict !== 'pass' || !['passed', 'waived'].includes(workflow.verification?.state ?? ''))) throw new Error('Stale workflow merge source')
        return workflow
      }
      // Read operations retain actual Promise ownership too; retirement affects publication only.
      // Separate cancellation slot permits cancelling an already identified run during preparation.
      const slot = `${target.cwd}\0${mutation ? (op.endsWith('.cancel') ? `cancel:${args.id}` : 'mutation') : op}`
      if (pending.has(slot)) throw new Error('Workflows actual request is pending')
      pending.add(slot)
      try {
        check()
        let payload: NativeP4WorkflowPayload
        switch (op) {
          case 'verification.discover': payload = { plan: await ports.verification!.discover(target.cwd) }; break
          case 'verification.list': payload = { runs: ports.verification!.listRuns(target.cwd, target.sessionPath ?? undefined) }; break
          case 'verification.detail': payload = { run: runSource() }; break
          case 'verification.start':
            check()
            payload = { run: await ports.verification!.start(target.cwd, { kinds: args.kinds, sessionPath: target.sessionPath ?? undefined }) }; break
          case 'verification.cancel':
            runSource(); check()
            payload = { run: await ports.verification!.cancel(args.id!) }; break
          case 'workflow.list': payload = { workflows: ports.workflows!.list(target.cwd), cleanupAvailable, recreateAvailable, availableOperations }; break
          case 'workflow.detail': payload = { workflow: workflowSource(), cleanupAvailable, recreateAvailable, availableOperations }; break
          case 'workflow.cleanup':
          case 'workflow.recreateRole':
          case 'workflow.merge': {
            // Keep source/owner checks inside the acquired host transaction, before
            // invoking the original service. Original service owns registered-path,
            // ignored-dirty, detached-commit and actual worker/stdio safety gates.
            let invoked = false
            const assertCaptured = () => {
              assertCurrent()
              ports.assertTrusted!(target.cwd)
              // After invocation the original service owns record revisions and
              // partial-success updates; keep owner/trust live without rejecting
              // its own final revision increment during transaction release.
              if (!invoked) workflowSource()
            }
            assertCaptured()
            payload = { workflow: await ports.withCleanupMutation!(target.cwd, assertCaptured, async () => {
              if (invoked) throw new Error('Workflow cleanup transaction already invoked')
              assertCaptured()
              invoked = true
              const result = await (op === 'workflow.recreateRole'
                ? ports.workflows!.recreateRoleFromReceipt!(args.id!, args.role!, args.expectedRevision!)
                : op === 'workflow.merge' ? ports.workflows!.merge!(args.id!)
                : ports.workflows!.cleanup!(args.id!))
              assertCaptured()
              return result
            }), cleanupAvailable, recreateAvailable }
            break
          }
          case 'workflow.create':
            check()
            payload = { workflow: await ports.workflows!.create({ cwd: target.cwd, goal: args.goal! }) }; break
          case 'workflow.start':
            workflowSource(); check()
            payload = { workflow: await ports.workflows!.start(args.id!) }; break
          case 'workflow.approvePlan':
          case 'workflow.repair':
          case 'workflow.waiveTests':
          case 'workflow.resume': {
            workflowSource(); check()
            const method = op.slice('workflow.'.length) as 'approvePlan' | 'repair' | 'waiveTests' | 'resume'
            // Original service retains launched worker/capacity/stdio ownership after
            // this admission Promise returns. No long-lived global Agent lease.
            payload = { workflow: await ports.workflows![method]!(args.id!), availableOperations }
            break
          }
          case 'workflow.cancel':
            workflowSource(); check()
            payload = { workflow: await ports.workflows!.cancel(args.id!) }; break
        }
        assertCurrent()
        // Service snapshots remain original records; never rewrite failed records or infer exit.
        return payload
      } finally {
        pending.delete(slot)
      }
    }
  } satisfies NativeBusinessDomain
  return { ...domain, request: domain.execute }
}
