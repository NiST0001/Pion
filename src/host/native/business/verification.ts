import { isAbsolute, resolve } from 'node:path'
import type { NativeBusinessDomain, NativeBusinessWriteCompleted } from './types'
import type { VerificationService } from '../../../main/verification'
import type { VerificationRun } from '../../../shared/operations'
import {
  nativeP4VerificationOperations, parseNativeP4VerificationArgs, type NativeP4VerificationOperation, type NativeP4VerificationPayload
} from '../../../shared/desktop-protocol/native-p4-verification'

export interface NativeP4VerificationPorts {
  verification?: Pick<VerificationService, 'discover' | 'listRuns' | 'start' | 'cancel'>
    & Partial<Pick<VerificationService, 'getPolicy' | 'setPolicy' | 'waitForRun'>>
  repair?: (run: VerificationRun, guard: () => void) => Promise<string>
  assertTrusted?: (cwd: string) => void
  /** Checks the original preparation/RPC/process/stdio isolation. */
  assertMutationReady?: (cwd: string, operation: NativeP4VerificationOperation) => void
}
export interface NativeP4VerificationContext {
  target: { cwd: string; sessionPath?: string | null } | null
  intentRevision: number
  assertCurrent: () => void
}

export function createNativeP4VerificationDomain(ports: NativeP4VerificationPorts) {
  const pending = new Set<string>()
  let retired = false
  const domain = {
    domain: 'workflows' as const, // Legacy wire name for standalone verification.
    operations: nativeP4VerificationOperations,
    parse: parseNativeP4VerificationArgs,
    retire() { retired = true },
    async execute(operation: string, rawArgs: unknown, context: NativeP4VerificationContext): Promise<NativeP4VerificationPayload | NativeBusinessWriteCompleted> {
      const { target, intentRevision } = context
      const assertCurrent = () => { context.assertCurrent(); if (retired) throw new Error('Verification owner retired') }
      assertCurrent()
      const args = parseNativeP4VerificationArgs(operation, rawArgs)
      if (!target || !isAbsolute(target.cwd) || resolve(target.cwd) !== target.cwd || target.cwd.includes('\0')) throw new Error('Explicit canonical cwd required')
      if (target.sessionPath != null && (!isAbsolute(target.sessionPath) || resolve(target.sessionPath) !== target.sessionPath || target.sessionPath.includes('\0'))) throw new Error('Explicit canonical session path required')
      if (!Number.isSafeInteger(intentRevision) || intentRevision <= 0) throw new Error('Invalid verification intent revision')
      const op = operation as NativeP4VerificationOperation
      const { verification } = ports
      if (!verification) throw new Error('unsupported: verification service is not wired')
      const check = () => {
        assertCurrent()
        if (op === 'verification.start' || op === 'verification.cancel' || op === 'verification.repair' || op === 'verification.policy.set') {
          if (args.confirmedCwd !== target.cwd) throw new Error('Verification cwd confirmation changed')
          if (!ports.assertTrusted || !ports.assertMutationReady) throw new Error('unsupported: verification mutation guards are not wired')
          ports.assertTrusted(target.cwd)
          // Cancellation can join the original run without releasing its resource slots.
          ports.assertMutationReady(target.cwd, op)
        }
      }
      const runSource = () => {
        const run = verification.listRuns(target.cwd, target.sessionPath ?? undefined).find(r => r.id === args.id)
        if (!run || run.cwd !== target.cwd || (target.sessionPath != null && run.sessionPath !== target.sessionPath) || run.revision !== args.expectedRevision) throw new Error('Stale verification source id/revision')
        return run
      }
      const slot = `${target.cwd}\0${op === 'verification.cancel' ? `cancel:${args.id}` : op}`
      if (pending.has(slot)) throw new Error('Verification actual request is pending')
      pending.add(slot)
      let completed = false
      try {
        check()
        let payload: NativeP4VerificationPayload
        switch (op) {
          case 'verification.discover': payload = { plan: await verification.discover(target.cwd) }; break
          case 'verification.list': payload = { runs: verification.listRuns(target.cwd, target.sessionPath ?? undefined) }; break
          case 'verification.detail': payload = { run: runSource() }; break
          case 'verification.start':
            check()
            {
              const run = await verification.start(target.cwd, { kinds: args.kinds, sessionPath: target.sessionPath ?? undefined }, undefined, check)
              completed = true
              if (run.cwd !== target.cwd || run.sessionPath !== (target.sessionPath ?? undefined)) throw new Error('Another session owns verification')
              payload = { run }; break
            }
          case 'verification.cancel':
            runSource(); check()
            payload = { run: await verification.cancel(args.id!) }; completed = true
            await verification.waitForRun?.(args.id!); break
          case 'verification.policy.get':
            if (!verification.getPolicy) throw new Error('unsupported: verification policy')
            payload = { policy: verification.getPolicy(target.cwd) }; break
          case 'verification.policy.set': {
            if (!verification.setPolicy) throw new Error('unsupported: verification policy')
            const { autoRun, autoRepair, maxRepairAttempts, selectedKinds } = args
            payload = { policy: await verification.setPolicy(target.cwd, {
              ...(autoRun === undefined ? {} : { autoRun }), ...(autoRepair === undefined ? {} : { autoRepair }),
              ...(maxRepairAttempts === undefined ? {} : { maxRepairAttempts }), ...(selectedKinds === undefined ? {} : { selectedKinds })
            }, check) }; completed = true; break
          }
          case 'verification.repair': {
            const source = runSource()
            if (!target.sessionPath || source.state !== 'failed' || !source.repairPrompt || !ports.repair) throw new Error('Repair requires a failed run from the selected persisted session')
            const guard = () => { check(); runSource() }
            payload = { repairRunId: await ports.repair(source, guard) }; completed = true; break
          }
        }
        assertCurrent()
        return payload
      } catch (error) {
        if (completed) return { operationCompleted: true }
        throw error
      } finally {
        pending.delete(slot)
      }
    }
  } satisfies NativeBusinessDomain
  return { ...domain, request: domain.execute }
}
