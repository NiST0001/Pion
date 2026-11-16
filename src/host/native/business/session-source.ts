import { randomUUID } from 'node:crypto'
import { basename, resolve } from 'node:path'
import { isSessionPublishedEvidence, type SessionPublishedEvidence } from '../../../main/agent/session-publication'
import type { AgentBridge } from '../../../main/agent/agent-bridge'
import type { ImageContent } from '../../../shared/types'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import type { NativeP4SessionEffect, NativeP4SessionMutation, NativeP4SessionMutationReceipt, NativeP4SessionTakeoverRequest } from '../../../shared/desktop-protocol/native-p4-sessions'
import type { NativeBusinessContext } from './types'
import type { createNativeConversationService } from '../conversation/conversation'
import type { NativeP4SessionSourcePort } from './sessions'

/** Composition creates this only from an admitted conversation.select. Identity
 * changes for every choice, including A->B->A; peer epochs only correlate it. */
export interface NativeP4SessionSelectionReceipt {
  readonly connection: object
  readonly selection: object
  readonly selectionEpoch: number
  readonly ownerId: number
  readonly target: Readonly<NativeConversationTarget>
  assertCurrent(): void
}
export interface NativeP4SessionSourceDependencies {
  connection: object
  bridge: Pick<AgentBridge, 'captureNativeSessionIntent'>
  conversation: Pick<ReturnType<typeof createNativeConversationService>, 'assertSelected' | 'withExternalMutation'>
  currentSelection(): NativeP4SessionSelectionReceipt | null
  /** Node DI verifies existing ProjectStore/Git exact-cwd registration. No creation. */
  validateDestination?(cwd: string, assertCurrent: () => void): Promise<() => void>
}
type Outcome = Omit<NativeP4SessionMutationReceipt, 'operation' | 'selectionEpoch' | 'selectionIntent' | 'displayCurrent'>
/** HOST-only original payload. No image data is projected to business/G1. */
export interface NativeP4SessionRetainedEffect {
  readonly effectId: string
  readonly kind?: 'new-draft'
  readonly target: Readonly<Omit<NativeConversationTarget, 'selectionRevision'>>
  readonly text: string
  readonly images: readonly ImageContent[]
}
export interface NativeP4SessionSourceFact {
  readonly operation: NativeP4SessionMutation
  readonly selectionEpoch: number
  readonly selectionIntent: number
  readonly phase: Outcome['phase']
  readonly retainedEffect: NativeP4SessionRetainedEffect | null
  readonly completed: boolean
  /** Known created path survives owner retirement; existence alone stays unknown. */
  readonly createdPath: string | null
  readonly publicationPhase?: 'published'
  /** HOST-only actual header/digests/source receipt; never project to business/G1. */
  readonly publication?: Readonly<SessionPublishedEvidence>
  readonly receipt?: Readonly<NativeP4SessionMutationReceipt>
}
const same = (a: Readonly<NativeConversationTarget>, b: Readonly<NativeConversationTarget>): boolean =>
  a.cwd === b.cwd && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId
  && a.selectionRevision === b.selectionRevision

/** Owner-retired accepted facts stay in the private journal. takeEffect is a
 * synchronous single-use root transaction, never an unguarded payload getter. */
export function createNativeP4SessionSource(ports: NativeP4SessionSourceDependencies): NativeP4SessionSourcePort & {
  retire(): void
  shutdown(): Promise<void>
  facts(): readonly NativeP4SessionSourceFact[]
  takeEffect<T>(request: NativeP4SessionTakeoverRequest, assertRootEmptyAndCurrent: () => void,
    adopt: (effect: NativeP4SessionRetainedEffect, oldIntentGuard: () => void) => T): T
  /** Clear private payload only after Root positively acknowledges application. */
  ackEffect(effectId: string, adoptedTarget: NativeConversationTarget, assertRootAdopted: () => void): void
} {
  let retired = false
  let pending: Promise<unknown> | undefined
  let unknown = false
  const journal: NativeP4SessionSourceFact[] = []
  const effects = new Map<string, { effect: NativeP4SessionRetainedEffect; guard(): void; ready: boolean; taking: boolean;
    selectionEpoch: number; selectionIntent: number; takenTarget?: NativeConversationTarget }>()
  const capture = (context: NativeBusinessContext, assertCurrent: () => void) => {
    if (retired || pending || unknown) throw new Error('Native session source closed, pending or unknown')
    context.assertCurrent()
    assertCurrent()
    const receipt = ports.currentSelection()
    const target = context.target
    if (!receipt || receipt.connection !== ports.connection || !target || !target.sessionPath || !target.sessionId
      || receipt.ownerId !== context.ownerId || !same(receipt.target, target)
      || !Number.isSafeInteger(receipt.selectionEpoch) || receipt.selectionEpoch <= 0
      || !receipt.connection || !receipt.selection) throw new Error('Actual native session selection receipt required')
    const snapshot = Object.freeze({ ...target })
    const connection = receipt.connection, selection = receipt.selection
    const epoch = receipt.selectionEpoch, ownerId = receipt.ownerId
    const conversationGuard = ports.conversation.assertSelected(snapshot)
    const guard = () => {
      if (retired || ports.currentSelection() !== receipt || !same(receipt.target, snapshot)
        || receipt.connection !== connection || receipt.selection !== selection
        || receipt.selectionEpoch !== epoch || receipt.ownerId !== ownerId) throw new Error('Native session selection retired')
      receipt.assertCurrent()
      context.assertCurrent()
      assertCurrent()
      conversationGuard()
    }
    guard()
    const bridge = ports.bridge.captureNativeSessionIntent(snapshot, context.ownerId, guard)
    return { receipt, target: snapshot, guard, bridge }
  }
  const track = <T>(work: Promise<T>): Promise<T> => {
    pending = work
    void work.then(() => { if (pending === work) pending = undefined }, () => { if (pending === work) pending = undefined })
    return work
  }
  const mutations: readonly NativeP4SessionMutation[] = Object.freeze([
    'rename', 'copy', 'fork', 'revert', 'delete', ...(ports.validateDestination ? ['migrate' as const] : [])
  ])
  return {
    mutations,
    availableMutations(context, assertCurrent) {
      if (unknown) return []
      try { capture(context, assertCurrent); return mutations }
      catch { context.assertCurrent(); assertCurrent(); return [] }
    },
    forkPoints(context, assertCurrent) {
      const lease = capture(context, assertCurrent)
      return track(Promise.resolve().then(async () => {
        lease.guard()
        const points = await lease.bridge.forkPoints()
        lease.guard()
        return points
      }))
    },
    capture(operation, args, context, assertCurrent) {
      if (!mutations.includes(operation) || unknown || args.confirmed !== true
        || (operation === 'rename' && (typeof args.name !== 'string' || !args.name.trim()
          || args.name.length > 120 || /[\r\n\0]/.test(args.name)))
        || ((operation === 'fork' || operation === 'revert') && !args.entryId)
        || (operation === 'revert' && args.expectedLeafId === undefined)
        || (operation === 'migrate' && (!ports.validateDestination || !args.destinationCwd))) throw new Error('Native session mutation unavailable')
      const lease = capture(context, assertCurrent)
      if (args.selectionEpoch !== lease.receipt.selectionEpoch
        || args.selectionIntent !== lease.target.selectionRevision) throw new Error('Native session intent retired')
      if (operation !== 'rename' && !Number.isSafeInteger(args.selectionIntent + 1)) throw new Error('Fresh selection revision exhausted')
      const intent = Object.freeze({ ...args })
      const selectionEpoch = args.selectionEpoch, selectionIntent = args.selectionIntent
      let used = false
      return {
        invoke() {
          if (used) return Promise.reject(new Error('Native session lease already invoked'))
          used = true
          if (pending || unknown) return Promise.reject(new Error('Native session source pending or unknown'))
          let invoked = false, committed = false, completed = false
          let warning: string | undefined
          let createdPath: string | null = null
          let publication: Readonly<SessionPublishedEvidence> | undefined
          let journalIndex = -1
          let effect: NativeP4SessionRetainedEffect | null = null
          let destinationGuard: (() => void) | undefined
          const original = Promise.resolve().then(async (): Promise<Outcome> => {
            try {
              lease.guard()
              if (operation === 'migrate') {
                destinationGuard = await ports.validateDestination!(intent.destinationCwd!, lease.guard)
                lease.guard()
                if (typeof destinationGuard !== 'function') throw new Error('Registered destination receipt required')
                destinationGuard()
              }
              await ports.conversation.withExternalMutation(lease.target, async laneGuard => {
                const guard = () => { laneGuard(); lease.guard(); destinationGuard?.() }
                guard()
                if (operation === 'rename') {
                  await lease.bridge.rename(intent.name!, {
                    beforeMutation() { guard(); invoked = true },
                    committed() { committed = true; completed = true }
                  })
                } else {
                  await lease.bridge.mutate(operation, intent, {
                    source: lease.target,
                    assertCurrent: guard,
                    beforeMutation() { guard(); invoked = true },
                    published(evidence) {
                      // No UI guard here: an actual file fact survives owner retirement.
                      // Weak identity is minted only by the shared helper, never JSON.
                      if (!invoked || publication || !['copy', 'fork', 'revert'].includes(operation)
                        || !isSessionPublishedEvidence(evidence)
                        || evidence.source.path !== lease.target.sessionPath
                        || evidence.source.sessionId !== lease.target.sessionId
                        || resolve(evidence.source.cwd) !== resolve(lease.target.cwd)
                        || resolve(evidence.header.cwd) !== resolve(lease.target.cwd)
                        || evidence.header.parentSession !== evidence.source.path
                        || evidence.header.id === evidence.source.sessionId
                        || evidence.path !== resolve(evidence.path) || evidence.path === evidence.source.path
                        || !basename(evidence.path).endsWith(`_${evidence.header.id}.jsonl`)
                        || (intent.expectedLeafId !== undefined && evidence.source.leafId !== intent.expectedLeafId)) {
                        throw new Error('Actual session publication source receipt required')
                      }
                      publication = evidence
                      createdPath = evidence.path
                      // Record immediately: a still-pending/unknown close may never
                      // settle this invoke, while the actual link already exists.
                      journalIndex = journal.length
                      journal.push(Object.freeze({ operation, selectionEpoch, selectionIntent,
                        phase: 'unknown', retainedEffect: null, completed: false, createdPath,
                        publicationPhase: 'published', publication }))
                    },
                    committed(path) {
                      if (publication && path !== publication.path) throw new Error('Session publication commit path mismatch')
                      committed = true; createdPath = path ?? null
                    },
                    realTarget(target, text, images) {
                      // Core calls after platform software publication + SDK header check.
                      // Never re-check UI here: late successful facts still belong here.
                      if (effect) throw new Error('Duplicate actual session effect')
                      effect = Object.freeze({ effectId: randomUUID(), target: Object.freeze({ ...target }), text,
                        images: Object.freeze(images.map(image => Object.freeze({ ...image }))) })
                      effects.set(effect.effectId, { effect, guard: lease.guard, ready: false, taking: false, selectionEpoch, selectionIntent })
                    },
                    newDraft(cwd) {
                      if (effect) throw new Error('Duplicate actual session effect')
                      effect = Object.freeze({ effectId: randomUUID(), kind: 'new-draft',
                        target: Object.freeze({ cwd, sessionPath: null, sessionId: null }), text: '', images: Object.freeze([]) })
                      effects.set(effect.effectId, { effect, guard: lease.guard, ready: false, taking: false, selectionEpoch, selectionIntent })
                    },
                    completed() { completed = true; if (effect) effects.get(effect.effectId)!.ready = true },
                    warning(message) { warning = message }
                  })
                }
              })
            } catch { /* Preserve published/file facts independently of stale display/errors. */ }
            const retained = effect as NativeP4SessionRetainedEffect | null
            let projection: NativeP4SessionEffect | undefined
            if (retained && completed) projection = { effectId: retained.effectId,
              adoptedTarget: { ...retained.target, selectionRevision: selectionIntent + 1 },
              ...(retained.kind ? { kind: retained.kind } : {}) }
            return { phase: committed ? 'accepted' : invoked ? 'unknown' : 'pre-mutation-rejected',
              ...(committed && !completed ? { partial: true as const } : {}),
              ...(warning ? { warning } : {}),
              ...(projection ? { effect: projection } : {}) }
          }).then(outcome => {
            if (outcome.phase === 'unknown' || (committed && !completed)) unknown = true
            const fact = Object.freeze({ operation, selectionEpoch, selectionIntent,
              phase: outcome.phase, retainedEffect: effect, completed, createdPath,
              ...(publication ? { publicationPhase: 'published' as const, publication } : {}) })
            if (journalIndex >= 0) journal[journalIndex] = fact
            else journal.push(fact)
            return outcome
          })
          return track(original)
        }
      }
    },
    takeEffect(request, assertRootEmptyAndCurrent, adopt) {
      const { effectId, target } = request
      const retained = effects.get(effectId)
      if (retired || pending || !retained?.ready || retained.taking
        || request.selectionEpoch !== retained.selectionEpoch || request.selectionIntent !== retained.selectionIntent
        || !Number.isSafeInteger(request.draftRevision) || request.draftRevision < 0
        || target.selectionRevision <= retained.selectionIntent
        || target.cwd !== retained.effect.target.cwd || target.sessionPath !== retained.effect.target.sessionPath
        || target.sessionId !== retained.effect.target.sessionId || !Number.isSafeInteger(target.selectionRevision)) {
        throw new Error('Native session effect unavailable or target changed')
      }
      let transactionOpen = true
      const guard = () => {
        if (!transactionOpen) throw new Error('Native effect transaction ended')
        retained.guard(); assertRootEmptyAndCurrent()
      }
      guard()
      retained.taking = true
      try {
        // adopt must synchronously guard, adopt a fresh conversation revision,
        // transfer private payload and update root choice. No await/JSON payload.
        const result = adopt(retained.effect, guard)
        if (result && typeof (result as { then?: unknown }).then === 'function') throw new Error('Synchronous effect adoption required')
        // Reserve exactly once. Keep original payload through response loss,
        // navigation/owner retirement, and until Root's explicit application ACK.
        retained.takenTarget = Object.freeze({ ...target })
        return result
      } finally {
        transactionOpen = false
        // A callback throw may follow a partial root commit. Retain the payload
        // but quarantine this attempt instead of replaying it. Preflight guard
        // failures above leave the untouched effect available for another take.
      }
    },
    ackEffect(effectId, adoptedTarget, assertRootAdopted) {
      const retained = effects.get(effectId)
      if (retired || pending || !retained?.takenTarget || !same(retained.takenTarget, adoptedTarget)) throw new Error('Native effect ACK mismatch')
      const guard = ports.conversation.assertSelected(adoptedTarget)
      guard(); assertRootAdopted(); guard()
      effects.delete(effectId)
      const index = journal.findIndex(fact => fact.retainedEffect?.effectId === effectId)
      if (index >= 0) journal[index] = Object.freeze({ ...journal[index], retainedEffect: null })
    },
    record(receipt) {
      const index = journal.findIndex(fact => !fact.receipt && fact.operation === receipt.operation
        && fact.selectionEpoch === receipt.selectionEpoch && fact.selectionIntent === receipt.selectionIntent
        && fact.phase === receipt.phase)
      const fact = journal[index]
      if (!fact || (receipt.effect && (!fact.completed || receipt.effect.effectId !== fact.retainedEffect?.effectId))) throw new Error('Native session fact receipt mismatch')
      journal[index] = Object.freeze({ ...fact, receipt: Object.freeze({ ...receipt }) })
    },
    facts() { return journal.slice() },
    retire() { retired = true },
    async shutdown() {
      retired = true
      await pending?.then(() => undefined, () => undefined)
      if (unknown) throw new Error('Native session file/FD completion unknown; preserve profile isolation')
    }
  }
}
