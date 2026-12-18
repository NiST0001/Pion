import { isDeepStrictEqual } from 'node:util'
import { NATIVE_TEXT_METHODS, validateNativeTextParams, receiptPayload, textField, type NativeTextMethod, type NativeTextOperation } from './native-text-transport'
import { canonicalUnsigned, parseDesktopJson } from './handshake'
import { validateNativeClipboardAck, type NativeClipboardAck } from './native-clipboard'
import { validateNativeBusinessRequest, type NativeBusinessRequest } from './native-business'
import { validateNativeHistoryParams, type NativeHistoryParameters } from './native-history'
import { validateNativeWorkspaceParams, type NativeWorkspaceParameters } from './native-workspace'
import { validateProjectDelete, validateProjectMutation, validateProjectRename, validateProjectSelection, type ProjectDelete, type ProjectRename } from './native-project-picker'
import { validateNativeConversationParams, type NativeConversationParameters } from './native-conversation'
import { validateNativeReadingParams, type NativeReadingParameters } from './native-reading'
import { validateNativeDisplayFavoriteSetParams, type NativeDisplayFavoriteSetParams, validateNativeDisplayReadParams, validateNativeDisplayCollectionsParams, type NativeDisplayReadParams, type NativeDisplayCollectionsParams } from './native-display-settings'
import { selectedDraftParams, type SelectedDraftParams, validateNativeDraftParams, validateNativeDraftListParams, type NativeDraftParameters, type NativeDraftListParams } from './native-drafts'
import { validateNativeRemoteResourceParams, type NativeRemoteResourceParams } from './native-remote-resources'
import { validateNativeGeneratedImageParams, type NativeGeneratedImageParameters } from './native-generated-images'
import { validateNativeAttachmentParams, type NativeAttachmentParameters } from './native-attachments'
import { validateNativeQueueParams, validateNativeQueuePreviewParams, type NativeQueueParameters, type NativeQueuePreviewParams } from './native-queue'
import { validateNativeReferenceParams, type NativeReferenceParameters } from './native-references'
import { validateNativeTextReferenceParams, type NativeTextReferenceParameters } from './native-text-references'
import { validateNativeAttachmentPreviewParams, type NativeAttachmentPreviewParams } from './native-attachment-preview'
import type { CapabilitySettingsUpdate } from '../capability-settings'
import { isToolPermissionCategory, type ExtensionUiResponse, type ToolPermissionResolution, type ToolPermissionRules } from '../types'
import { validateQuestionSettings } from '../question-settings'
import type { StartVerificationOptions } from '../operations'
import { parseNativeDockEdit, type NativeDisplayResponse, type NativeDockEdit } from '../native-display-settings'
import { normalizeDockLayout } from '../native-layout-migration'

export const AGENT_METHODS = ['display.read', 'display.collections', 'display.favorite.set', 'display.layout.set', 'clipboard.ack', 'business.request', 'control.status', 'agent.start', 'agent.stop', 'agent.send', 'agent.abort', 'agent.queue', 'agent.mode.set', 'agent.yolo.set',
  'resources.preview', 'resources.open', 'generated.list', 'generated.preview', 'generated.reference', 'references.list', 'references.prepare', 'references.release', 'references.preview', 'attachments.prepare', 'attachments.recall', 'attachments.importClipboard', 'attachments.release', 'attachments.preview', 'queue.preview', 'queue.remove', 'queue.edit', 'queue.send', 'queue.move',
  'project.list', 'project.worktrees', 'project.catalog', 'project.add', 'project.remove', 'project.delete', 'project.rename', 'project.select', 'conversation.select', 'conversation.start', 'conversation.resume', 'conversation.send', 'conversation.abort', 'reading.get', 'reading.set', 'drafts.load', 'drafts.bind', 'drafts.save', 'drafts.clear', 'drafts.discardLocal', 'drafts.list',
  ...NATIVE_TEXT_METHODS,
  'session.state', 'session.list', 'session.switch', 'session.new', 'session.entries', 'session.history.page', 'session.history.index',
  'pending.target', 'permission.pending', 'permission.resolve', 'permission.policy.get', 'permission.policy.set', 'project.trust.get', 'project.trust.set',
  'question.pending', 'question.resolve', 'question.settings.get', 'question.settings.set', 'capability.get', 'capability.update',
  'git.status', 'verification.discover', 'verification.list', 'verification.start', 'verification.cancel'] as const
export type AgentMethod = typeof AGENT_METHODS[number]
export interface AgentDomainParameters extends NativeHistoryParameters, NativeWorkspaceParameters, NativeConversationParameters, NativeReadingParameters, NativeAttachmentParameters, NativeReferenceParameters, NativeTextReferenceParameters, NativeGeneratedImageParameters {
  'project.add': { cwd: string }
  'project.remove': { cwd: string }
  'project.delete': ProjectDelete
  'project.rename': ProjectRename
  'project.select': { target: NativeConversationParameters['conversation.select']['target'] & { sessionPath: null; sessionId: null }; viewEpoch: number }
  'pending.target': { kind: 'permission' | 'question'; requestId: string; cwd: string; sessionPath: string }
  'display.read': NativeDisplayReadParams
  'display.collections': NativeDisplayCollectionsParams
  'display.favorite.set': NativeDisplayFavoriteSetParams
  'display.layout.set': { expected: Pick<NativeDisplayResponse, 'layout' | 'visibility'>; next: NativeDockEdit }
  'clipboard.ack': NativeClipboardAck
  'resources.preview': NativeRemoteResourceParams
  'resources.open': NativeRemoteResourceParams
  'drafts.list': NativeDraftListParams
  'drafts.discardLocal': NativeDraftParameters['drafts.discardLocal']
  'drafts.bind': SelectedDraftParams<'drafts.bind'>
  'drafts.load': SelectedDraftParams<'drafts.load'>
  'drafts.save': SelectedDraftParams<'drafts.save'>
  'drafts.clear': SelectedDraftParams<'drafts.clear'>
  'business.request': NativeBusinessRequest
  'attachments.preview': NativeAttachmentPreviewParams
  'queue.preview': NativeQueuePreviewParams
  'queue.remove': NativeQueueParameters
  'queue.edit': NativeQueueParameters
  'queue.send': NativeQueueParameters
  'queue.move': NativeQueueParameters
  'git.status': { cwd: string }
  'verification.discover': { cwd: string; force?: boolean }
  'verification.list': { cwd?: string; sessionPath?: string } | null
  'verification.start': { cwd: string; options?: StartVerificationOptions }
  'verification.cancel': { runId: string }
}
export type AgentDomainRequest = { [M in keyof AgentDomainParameters]:
  { kind: 'request'; id: number; method: M; params: AgentDomainParameters[M] }
}[keyof AgentDomainParameters]
export interface AgentRequest { kind: 'request'; id: number; method: AgentMethod; params: unknown }
type TextReceiptRequest<M extends NativeTextOperation, K extends keyof AgentDomainParameters[M]> =
  { kind: 'request'; id: number; method: M; params: Omit<AgentDomainParameters[M], K> & Record<K, { textReceipt: string }> }
export type ParsedAgentRequest = AgentDomainRequest
  | TextReceiptRequest<'conversation.send', 'message'> | TextReceiptRequest<'drafts.save', 'text'>
  | (AgentRequest & { method: NativeTextMethod; params: Record<string, unknown> })
  | (AgentRequest & { method: Exclude<AgentMethod, keyof AgentDomainParameters | NativeTextMethod> })
/** Private G1 continuation of one encoded response; sequence starts at zero. */
export interface AgentResponseChunk { kind: 'response-chunk'; id: number; sequence: number; done: boolean; data: string }
/** Negotiated eventChunks continuation; eventSequence is the original event sequence. */
export interface AgentEventChunk { kind: 'event-chunk'; eventSequence: number; sequence: number; done: boolean; data: string }
/** Project-scoped refresh hint. Project contents stay on the business request path. */
export interface CreationProjectChange {
  projectId: string; revision: number
  job?: { id: string; running: boolean; progress?: string }
}
export interface CreationRenderProgress { ticket: number; frame: number; total: number }
export const AGENT_HELLO = JSON.stringify({ kind: 'desktop-hello', bootstrap: 1,
  versions: [{ major: 1, minor: 0, supported: ['control', 'agent'], required: ['control', 'agent'] }] })

const fields = (value: unknown, keys: readonly string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && keys.every(key => Object.hasOwn(value, key))
function displayLayoutEdit(value: unknown): value is AgentDomainParameters['display.layout.set'] {
  if (!fields(value, ['expected', 'next'])
    || !fields(value.expected, ['layout', 'visibility'])) return false
  const { layout, visibility } = value.expected
  if (!fields(visibility, [])
    || Object.values(visibility).some(visible => typeof visible !== 'boolean') || visibility.chat === false) return false
  try {
    // Reuse the layout validators, but keep both wire values intact for the store's CAS.
    return (layout === null || isDeepStrictEqual(layout, normalizeDockLayout(layout)))
      && isDeepStrictEqual(value.next, parseNativeDockEdit(value.next))
  } catch { return false }
}
const text = (value: unknown): value is string =>
  typeof value === 'string' && value.length > 0 && !value.includes('\0')
const resolution = (value: unknown): value is ToolPermissionResolution =>
  value === 'deny' || value === 'allow-once' || value === 'allow-session' || value === 'allow-project'
function answer(value: unknown): ExtensionUiResponse {
  if (fields(value, ['customAnswer'])) {
    if (Object.keys(value).length === 1 && text(value.customAnswer) && value.customAnswer.trim()) return { customAnswer: value.customAnswer }
  } else if (fields(value, ['cancelled']) && value.cancelled === true) return { cancelled: true }
  else if (fields(value, ['value']) && typeof value.value === 'string') return { value: value.value }
  else if (fields(value, ['confirmed']) && typeof value.confirmed === 'boolean') return { confirmed: value.confirmed }
  throw new Error('Invalid question answer')
}
const rules = (value: unknown): value is Partial<ToolPermissionRules> | null => {
  if (value === null) return true
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false
  return Object.entries(value).every(([key, decision]) => isToolPermissionCategory(key)
    && (decision === 'allow' || decision === 'ask' || decision === 'deny'))
}
const capabilityUpdate = (v: unknown): v is CapabilitySettingsUpdate => {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return false
  const p = v as Record<string, unknown>
  if (!fields(p, ['expectedRevision', 'catalogueRevision', 'change'])
    || ('cwd' in p && !text(p.cwd)) || typeof p.expectedRevision !== 'number' || !Number.isSafeInteger(p.expectedRevision)
    || p.expectedRevision < 0 || !text(p.catalogueRevision)) return false
  const c = p.change
  return (fields(c, ['type', 'preset']) && c.type === 'preset' && ['minimal', 'standard', 'no-skills'].includes(c.preset as string))
    || (fields(c, ['type', 'id', 'enabled']) && c.type === 'toggle' && text(c.id) && typeof c.enabled === 'boolean')
}
const pick = (value: object, keys: readonly string[]) =>
  Object.fromEntries(keys.filter(key => Object.hasOwn(value, key)).map(key => [key, (value as Record<string, unknown>)[key]]))
const verificationOptions = (value: unknown): value is StartVerificationOptions => {
  if (!fields(value, [])) return false
  return (!('kinds' in value) || (Array.isArray(value.kinds)
    && value.kinds.every(kind => ['typecheck', 'lint', 'test', 'build'].includes(kind))
    && new Set(value.kinds).size === value.kinds.length))
    && (!('sessionPath' in value) || text(value.sessionPath))
    && (!('sourceRunId' in value) || text(value.sourceRunId))
    && (!('repairAttempt' in value) || (typeof value.repairAttempt === 'number'
      && Number.isSafeInteger(value.repairAttempt) && value.repairAttempt >= 0))
}

function dockTreeField(path: readonly string[]): boolean {
  return path.length >= 5 && path[0] === 'params' && (path[1] === 'expected' || path[1] === 'next')
    && path[2] === 'layout' && path[3] === 'root'
    && path.slice(4, -1).every(key => key === 'first' || key === 'second')
}

function parameterNumber(method: unknown, path: readonly string[], value: number, token: string): boolean {
  if (method === 'reading.set' && path.length === 3 && path[1] === 'position' && path[2] === 'offset') {
    return Number.isFinite(value) && !Object.is(value, -0)
  }
  if (method === 'display.layout.set' && path.at(-1) === 'ratio' && dockTreeField(path)) return Number.isFinite(value)
  return canonicalUnsigned(value, token)
}

/** Additional cached-source bits in pion:display-invalidated. Consumers reread
 * only the corresponding existing caches, without invoking mutations. */
export const AGENT_CACHED_DISPLAY_DOMAINS: Readonly<Record<string, number>> = Object.freeze({
  'pion:git-snapshot': 16,
  'pion:verification-runs': 32,
  'pion:native-generated-image': 64,
  'pion:subagent-sessions': 128
})

/** The event never entered the transport output queue. Its capability owner may
 * settle this attempt as not-dispatched; this says nothing about prior events. */
export class AgentEventNotDispatchedError extends Error {}
export class AgentRequestParameterError extends Error {
  constructor(readonly requestId: number, options?: ErrorOptions) { super('Invalid agent parameters', options) }
}
export function parseAgentRequest(input: string): ParsedAgentRequest {
  // Keep scanning after a bad parameter number: a valid envelope can still
  // receive a per-request error. A duplicate key or bad ticket remains fatal.
  let badNumber = false
  const parsed = parseDesktopJson(input, undefined, envelope => ({
    number(path, value, token) {
      if (path[0] !== 'params') return
      const request = envelope as AgentRequest
      // Positions, gain and animation values can be signed or fractional. Tickets stay canonical.
      if (request.method === 'business.request' && (request.params as NativeBusinessRequest)?.domain === 'creation'
        && path[1] === 'args') badNumber ||= !Number.isFinite(value)
      else badNumber ||= !parameterNumber(request.method, path, value, token)
      return true
    }
  }))
  return checkedRequest(parsed.ok ? parsed.value : undefined, badNumber)
}

export function validateAgentRequest(value: unknown): ParsedAgentRequest {
  return checkedRequest(value, false)
}

function checkedRequest(v: unknown, badNumber: boolean): ParsedAgentRequest {
  if (!fields(v, ['kind', 'id', 'method', 'params']) || v.kind !== 'request' || typeof v.id !== 'number'
    || !Number.isSafeInteger(v.id) || v.id < 1 || !AGENT_METHODS.includes(v.method as AgentMethod)) throw new Error('Invalid agent request')
  const id = v.id, method = v.method as AgentMethod
  if (badNumber) throw new AgentRequestParameterError(id)
  const request = (params: unknown) => ({ kind: 'request', id, method, params }) as ParsedAgentRequest
  try {
    if (NATIVE_TEXT_METHODS.includes(method as NativeTextMethod)) return request(validateNativeTextParams(method as NativeTextMethod, v.params))
    const receipt = receiptPayload(method, v.params)
    if (receipt) return request({ ...receipt.original, [textField(method as NativeTextOperation)]: { textReceipt: receipt.id } })
    return request(agentParameters(method, v.params))
  } catch (cause) { throw new AgentRequestParameterError(id, { cause }) }
}

function agentParameters(method: AgentMethod, p: unknown): unknown {
  switch (method) {
    case 'clipboard.ack': return validateNativeClipboardAck(p)
    case 'resources.preview': case 'resources.open': return validateNativeRemoteResourceParams(p, method === 'resources.open')
    case 'generated.list': case 'generated.preview': case 'generated.reference':
      return validateNativeGeneratedImageParams(method, p)
    case 'drafts.list': return validateNativeDraftListParams(p)
    case 'drafts.discardLocal': return validateNativeDraftParams(method, p)
    case 'drafts.load': case 'drafts.bind': case 'drafts.save': case 'drafts.clear': return selectedDraftParams(method, p)
    case 'business.request': return validateNativeBusinessRequest(p)
    case 'control.status':
      if (fields(p, ['startupProject']) && p.startupProject === true) return { startupProject: true }
      if (p === null) return null
      break
    case 'agent.stop': case 'agent.abort': case 'session.state': case 'session.new':
    case 'session.entries': case 'permission.pending': case 'question.pending': case 'question.settings.get':
      if (p === null) return null
      break
    case 'session.list': case 'capability.get':
      if (p === null) return null
      if (fields(p, ['cwd']) && text(p.cwd)) return { cwd: p.cwd }
      break
    case 'agent.start': case 'permission.policy.get': case 'project.trust.get': case 'git.status':
      if (fields(p, ['cwd']) && text(p.cwd)) return { cwd: p.cwd }
      break
    case 'project.trust.set':
      if (fields(p, ['cwd', 'trusted']) && text(p.cwd) && (typeof p.trusted === 'boolean' || p.trusted === null))
        return { cwd: p.cwd, trusted: p.trusted }
      break
    case 'session.history.page': case 'session.history.index':
      // The outer frame parser already rejected duplicate keys and invalid numeric tokens.
      return validateNativeHistoryParams(method, p)
    case 'session.switch':
      if (fields(p, ['sessionPath']) && text(p.sessionPath)) return { sessionPath: p.sessionPath }
      break
    case 'agent.send': case 'agent.queue':
      if (fields(p, ['message']) && text(p.message)) return { message: p.message }
      break
    case 'agent.mode.set':
      if (fields(p, ['mode']) && (p.mode === 'build' || p.mode === 'plan')) return { mode: p.mode }
      break
    case 'agent.yolo.set':
      if (fields(p, ['enabled']) && typeof p.enabled === 'boolean') return { enabled: p.enabled }
      break
    case 'references.list': return validateNativeReferenceParams(method, p)
    case 'references.prepare': case 'references.release': case 'references.preview': return validateNativeTextReferenceParams(method, p)
    case 'attachments.preview': return validateNativeAttachmentPreviewParams(p)
    case 'attachments.prepare': case 'attachments.recall': case 'attachments.importClipboard': case 'attachments.release': return validateNativeAttachmentParams(method, p)
    case 'queue.preview': return validateNativeQueuePreviewParams(p)
    case 'queue.remove': case 'queue.edit': case 'queue.send': case 'queue.move': return validateNativeQueueParams(method, p)
    case 'project.list': case 'project.worktrees': case 'project.catalog': return validateNativeWorkspaceParams(method, p)
    case 'project.add': case 'project.remove': return validateProjectMutation(p)
    case 'project.delete': return validateProjectDelete(p)
    case 'project.rename': return validateProjectRename(p)
    case 'project.select': return validateProjectSelection(p)
    case 'conversation.select': case 'conversation.start': case 'conversation.resume': case 'conversation.send': case 'conversation.abort':
      return validateNativeConversationParams(method, p)
    case 'display.read': return validateNativeDisplayReadParams(p)
    case 'display.collections': return validateNativeDisplayCollectionsParams(p)
    case 'display.layout.set':
      if (displayLayoutEdit(p)) return { expected: p.expected, next: p.next }
      break
    case 'display.favorite.set': return validateNativeDisplayFavoriteSetParams(p)
    case 'reading.get': case 'reading.set': return validateNativeReadingParams(method, p)
    case 'pending.target':
      if (fields(p, ['kind', 'requestId', 'cwd', 'sessionPath']) && (p.kind === 'permission' || p.kind === 'question')
        && text(p.requestId) && text(p.cwd) && text(p.sessionPath)) return pick(p, ['kind', 'requestId', 'cwd', 'sessionPath'])
      break
    case 'permission.resolve':
      if (fields(p, ['requestId', 'resolution']) && text(p.requestId) && resolution(p.resolution))
        return { requestId: p.requestId, resolution: p.resolution }
      break
    case 'question.resolve':
      if (fields(p, ['requestId', 'response']) && text(p.requestId)) return { requestId: p.requestId, response: answer(p.response) }
      break
    case 'question.settings.set': return validateQuestionSettings(p)
    case 'permission.policy.set':
      if (fields(p, ['cwd', 'updates']) && text(p.cwd) && rules(p.updates)) return { cwd: p.cwd, updates: p.updates }
      break
    case 'capability.update':
      if (capabilityUpdate(p)) return { ...pick(p, ['cwd', 'expectedRevision', 'catalogueRevision']),
        change: pick(p.change, p.change.type === 'preset' ? ['type', 'preset'] : ['type', 'id', 'enabled']) }
      break
    case 'verification.discover':
      if (fields(p, ['cwd']) && text(p.cwd) && (!('force' in p) || typeof p.force === 'boolean')) return pick(p, ['cwd', 'force'])
      break
    case 'verification.list':
      if (p === null) return null
      if (fields(p, []) && (!('cwd' in p) || text(p.cwd)) && (!('sessionPath' in p) || text(p.sessionPath)))
        return pick(p, ['cwd', 'sessionPath'])
      break
    case 'verification.start':
      if (fields(p, ['cwd']) && text(p.cwd)) {
        if (!('options' in p)) return { cwd: p.cwd }
        if (verificationOptions(p.options)) return { cwd: p.cwd, options: pick(p.options, ['kinds', 'sessionPath', 'sourceRunId', 'repairAttempt']) }
      }
      break
    case 'verification.cancel':
      if (fields(p, ['runId']) && text(p.runId)) return { runId: p.runId }
      break
  }
  throw new Error('Invalid agent parameters')
}
export function isAgentAccept(input: string): boolean {
  const parsed = parseDesktopJson(input)
  const v = parsed.ok ? parsed.value : undefined
  return fields(v, ['kind', 'major', 'minor', 'families']) && v.kind === 'desktop-accept' && v.major === 1 && v.minor === 0
    && Array.isArray(v.families) && v.families.length === 2 && v.families[0] === 'agent' && v.families[1] === 'control'
}
