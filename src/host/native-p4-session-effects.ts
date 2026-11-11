import type { NativeConversationTarget } from '../shared/desktop-protocol/native-conversation'
import { parseNativeConversationParams } from '../shared/desktop-protocol/native-conversation'
import type { NativeP4SessionTakeoverRequest } from '../shared/desktop-protocol/native-p4-sessions'
import type { NativeBusinessContext } from './native-business-types'
import type { NativeAttachmentStore } from './native-attachments'
import type { createNativeConversationService } from './native-conversation'
import type { createNativeP4SessionSource } from './native-p4-session-source'

export const SESSION_EFFECT_OPERATIONS = ['effect.take', 'effect.ack'] as const
export interface NativeSessionEffectPublication { readonly payload: unknown; assertPublishable(): void }
/** Echo the original request envelope while guarding the actual NEW selection.
 * AgentService's special sessions-effect path calls this at final publication;
 * the ordinary old-target guard would retire a successfully adopted response. */
export function publishNativeSessionEffectResponse(envelope: { domain: 'sessions'; operation: string; target: NativeConversationTarget | null; intentRevision: number }, result: NativeSessionEffectPublication) {
  if (!(SESSION_EFFECT_OPERATIONS as readonly string[]).includes(envelope.operation)) throw new Error('Invalid effect publication')
  result.assertPublishable()
  return { ...envelope, payload: result.payload }
}
interface Take extends NativeP4SessionTakeoverRequest { rootEmpty: true; viewEpoch: number }
interface Ack { effectId: string; target: NativeConversationTarget; viewEpoch: number; draftRevision: number; appliedReceipt: number }
type EffectArgs = Take | Ack
function record(value: unknown, keys: string[]): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Object.getPrototypeOf(value) !== Object.prototype) throw new Error('Invalid effect arguments')
  const fields = Object.getOwnPropertyDescriptors(value)
  if (Reflect.ownKeys(value).length !== keys.length || keys.some(key => !fields[key]?.enumerable || !('value' in fields[key]))) throw new Error('Invalid effect arguments')
  return value as Record<string, unknown>
}
const integer = (n: unknown, min = 1): n is number => typeof n === 'number' && Number.isSafeInteger(n) && n >= min
export function parseSessionEffectArgs(operation: string, args: unknown): EffectArgs {
  const take = operation === 'effect.take'
  if (!take && operation !== 'effect.ack') throw new Error('Unsupported session effect operation')
  const value = record(args, take ? ['effectId', 'target', 'viewEpoch', 'draftRevision', 'selectionEpoch', 'selectionIntent', 'rootEmpty']
    : ['effectId', 'target', 'viewEpoch', 'draftRevision', 'appliedReceipt'])
  if (typeof value.effectId !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._:-]{0,511}$/.test(value.effectId)
    || !integer(value.viewEpoch) || !integer(value.draftRevision, 0)
    || (take ? value.rootEmpty !== true || !integer(value.selectionEpoch) || !integer(value.selectionIntent) : !integer(value.appliedReceipt))) throw new Error('Invalid session effect receipt')
  const rawTarget = record(value.target, ['cwd', 'sessionPath', 'sessionId', 'selectionRevision'])
  const target = parseNativeConversationParams('conversation.select', JSON.stringify({ target: rawTarget })).target
  // Null/null is a structural candidate only. The private retained kind below
  // supplies its authority; requests carry no allowNewDraft flag.
  if ((target.sessionPath === null) !== (target.sessionId === null)) throw new Error('Invalid effect target identity')
  return { ...value, target } as unknown as EffectArgs
}
const same = (a: NativeConversationTarget | null, b: NativeConversationTarget) => !!a && a.cwd === b.cwd
  && a.sessionPath === b.sessionPath && a.sessionId === b.sessionId && a.selectionRevision === b.selectionRevision
export interface NativeSessionEffectPorts {
  source: Pick<ReturnType<typeof createNativeP4SessionSource>, 'takeEffect' | 'ackEffect'>
  conversation: Pick<ReturnType<typeof createNativeConversationService>, 'assertSelected'> & {
    adopt(target: NativeConversationTarget, guard: () => void, options?: Readonly<{ allowNewDraft: true }>): NativeConversationTarget
  }
  attachments: Pick<NativeAttachmentStore, 'importImages'>
  owner: object
  /** Actual connection/owner/view receipt; must not consult the retired old selection. */
  assertOwner(ownerId: number, viewEpoch: number): void
  /** Synchronous composition publication of the actual adopted selection receipt. */
  adopted(target: NativeConversationTarget, viewEpoch: number, ownerId: number): void
  /** Check the actual private selection receipt; application is Root's explicit
   * numeric ACK correlation, never a claim that Node inspected the GPU draft. */
  assertAdopted(target: NativeConversationTarget, viewEpoch: number, ownerId: number,
    application?: Readonly<{ effectId: string; draftRevision: number; appliedReceipt: number }>): void
}
/** Deliberately separate from ordinary business old-target publication. The
 * response factory retains a NEW-selection guard after adopt; composition must
 * use it instead of NativeBusinessContext.assertCurrent after execute returns. */
export function createNativeP4SessionEffects(ports: NativeSessionEffectPorts) {
  const taken = new Map<string, { target: NativeConversationTarget; ownerId: number; viewEpoch: number; draftRevision: number }>()
  return {
    operations: SESSION_EFFECT_OPERATIONS,
    parse: parseSessionEffectArgs,
    execute(operation: string, raw: unknown, context: NativeBusinessContext) {
      const args = parseSessionEffectArgs(operation, raw)
      ports.assertOwner(context.ownerId, args.viewEpoch)
      if (operation === 'effect.take') {
        const request = args as Take
        if (!context.target || context.target.selectionRevision !== request.selectionIntent || taken.has(request.effectId)) throw new Error('Effect source selection mismatch')
        context.assertCurrent()
        return ports.source.takeEffect(request, () => { context.assertCurrent(); ports.assertOwner(context.ownerId, request.viewEpoch) }, (effect, guard) => {
          guard()
          // Reserve headroom inside the 1 MiB G1 frame, including JSON escaping.
          // Reject over-budget originals; never silently clip a retained draft.
          const newDraft = effect.kind === 'new-draft'
          if (newDraft ? request.target.sessionPath !== null || request.target.sessionId !== null || effect.text !== '' || effect.images.length !== 0
            : !request.target.sessionPath || !request.target.sessionId) throw new Error('Actual effect target required')
          if (typeof effect.text !== 'string' || effect.text.length > 12_000 || effect.text.includes('\0')
            || Buffer.byteLength(JSON.stringify(effect.text), 'utf8') > 512 * 1024) throw new Error('Effect text exceeds native composer budget')
          // Stage complete private bytes before changing NativeConvo selection.
          const attachments = ports.attachments.importImages(ports.owner, request.target, request.effectId, effect.images, guard, Buffer.byteLength(effect.text, 'utf8'))
          if (Buffer.byteLength(JSON.stringify({ target: request.target, text: effect.text, attachments }), 'utf8') > 512 * 1024) throw new Error('Effect payload exceeds native frame budget')
          guard()
          const target = ports.conversation.adopt(request.target, guard, newDraft ? { allowNewDraft: true } : undefined)
          taken.set(request.effectId, { target, ownerId: context.ownerId, viewEpoch: request.viewEpoch, draftRevision: request.draftRevision })
          ports.adopted(target, request.viewEpoch, context.ownerId)
          const assertPublishable = () => { ports.assertOwner(context.ownerId, request.viewEpoch); ports.conversation.assertSelected(target)(); ports.assertAdopted(target, request.viewEpoch, context.ownerId) }
          assertPublishable()
          return { payload: { phase: 'taken', effectId: request.effectId, target, ...(newDraft ? { kind: 'new-draft' } : {}), text: effect.text, attachments,
            draftRevision: request.draftRevision, viewEpoch: request.viewEpoch }, assertPublishable }
        })
      }
      context.assertCurrent()
      const request = args as Ack, receipt = taken.get(request.effectId)
      if (!receipt || receipt.ownerId !== context.ownerId || receipt.viewEpoch !== request.viewEpoch
        || receipt.draftRevision !== request.draftRevision || request.appliedReceipt !== request.draftRevision + 1
        || !same(context.target, request.target) || !same(receipt.target, request.target)) throw new Error('Effect application ACK mismatch')
      const assertPublishable = () => { ports.assertOwner(context.ownerId, request.viewEpoch); ports.assertAdopted(request.target, request.viewEpoch, context.ownerId,
        { effectId: request.effectId, draftRevision: request.draftRevision, appliedReceipt: request.appliedReceipt }); ports.conversation.assertSelected(request.target)() }
      ports.source.ackEffect(request.effectId, request.target, assertPublishable)
      taken.delete(request.effectId)
      return { payload: { phase: 'acknowledged', effectId: request.effectId, target: request.target, appliedReceipt: request.appliedReceipt }, assertPublishable }
    }
  }
}
