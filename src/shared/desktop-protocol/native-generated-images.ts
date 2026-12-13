import { parseDesktopJson } from './handshake'
import { nativeConversationTarget, type NativeConversationTarget } from './native-conversation'
import type { NativeGeneratedImageBinding } from '../native-generated-images'

export interface NativeGeneratedImageParameters {
  'generated.list': { target: NativeConversationTarget; binding?: NativeGeneratedImageBinding }
  'generated.preview': { target: NativeConversationTarget; id: string; binding?: NativeGeneratedImageBinding }
  'generated.reference': { target: NativeConversationTarget; id: string }
}

const validId = (value: unknown): value is string => typeof value === 'string'
  && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value)
const entryId = (value: unknown): value is string => typeof value === 'string' && value.length > 0 && !/[^!-~]/.test(value)
function fail(): never { throw new Error('Invalid native generated image request') }

export function parseNativeGeneratedImageBinding(value: unknown): NativeGeneratedImageBinding {
  if (!value || Object.getPrototypeOf(value) !== Object.prototype) fail()
  const v = value as Record<string, unknown>
  const assistant = Object.hasOwn(v, 'assistantEntryId')
  if (Object.keys(v).length !== (assistant ? 3 : 2) || !Object.hasOwn(v, 'toolCallId') || !Object.hasOwn(v, 'resultEntryId')
    || !entryId(v.toolCallId) || !entryId(v.resultEntryId) || (assistant && (!entryId(v.assistantEntryId) || v.resultEntryId === v.assistantEntryId))) fail()
  return { toolCallId: v.toolCallId, resultEntryId: v.resultEntryId, ...(assistant ? { assistantEntryId: v.assistantEntryId as string } : {}) }
}

export function parseNativeGeneratedImageParams<M extends keyof NativeGeneratedImageParameters>(method: M, raw: unknown): NativeGeneratedImageParameters[M] {
  const parsed = parseDesktopJson(raw)
  return validateNativeGeneratedImageParams(method, parsed.ok ? parsed.value : undefined)
}
export function validateNativeGeneratedImageParams<M extends keyof NativeGeneratedImageParameters>(method: M, p: unknown): NativeGeneratedImageParameters[M] {
  if (!p || Object.getPrototypeOf(p) !== Object.prototype) fail()
  const v = p as Record<string, unknown>
  const withId = method !== 'generated.list', bound = Object.hasOwn(v, 'binding')
  if (!Object.hasOwn(v, 'target') || Object.keys(v).length !== 1 + Number(withId) + Number(bound)
    || (withId && (!Object.hasOwn(v, 'id') || !validId(v.id))) || (bound && method === 'generated.reference')) fail()
  const target = nativeConversationTarget(v.target)
  const binding = bound ? parseNativeGeneratedImageBinding(v.binding) : undefined
  return { target, ...(withId ? { id: v.id as string } : {}), ...(binding ? { binding } : {}) } as NativeGeneratedImageParameters[M]
}
