import { isDeepStrictEqual } from 'node:util'
import { NATIVE_TEXT_METHODS, parseNativeTextParams, receiptPayload, type NativeTextMethod } from './native-text-transport'
import { parseDesktopJson, type DesktopJsonTokenRules } from './handshake'
import { parseNativeClipboardAck, type NativeClipboardAck } from './native-clipboard'
import { parseNativeBusinessRequest, type NativeBusinessRequest } from './native-business'
import { parseNativeHistoryParams, type NativeHistoryParameters } from './native-history'
import { parseNativeWorkspaceParams, type NativeWorkspaceParameters } from './native-workspace'
import { parseProjectMutation, parseProjectSelection } from './native-project-picker'
import { parseNativeConversationParams, type NativeConversationParameters } from './native-conversation'
import { parseNativeReadingParams, type NativeReadingParameters } from './native-reading'
import { parseNativeDisplayFavoriteSetParams, type NativeDisplayFavoriteSetParams, parseNativeDisplayReadParams, parseNativeDisplayCollectionsParams, type NativeDisplayReadParams, type NativeDisplayCollectionsParams } from './native-display-settings'
import { parseNativeDraftParams, parseNativeDraftListParams, type NativeDraftParameters, type NativeDraftListParams } from './native-drafts'
import { parseNativeRemoteResourceParams, type NativeRemoteResourceParams } from './native-remote-resources'
import { parseNativeGeneratedImageParams, type NativeGeneratedImageParameters } from './native-generated-images'
import { parseNativeAttachmentParams, type NativeAttachmentParameters } from './native-attachments'
import { parseNativeQueueParams, type NativeQueueParameters } from './native-queue'
import { parseNativeReferenceParams, type NativeReferenceParameters } from './native-references'
import { parseNativeTextReferenceParams, type NativeTextReferenceParameters } from './native-text-references'
import { parseNativeAttachmentPreviewParams, type NativeAttachmentPreviewParams } from './native-attachment-preview'
import type { CapabilitySettingsUpdate } from '../capability-settings'
import type { ExtensionUiResponse, ToolPermissionResolution, ToolPermissionRules } from '../types'
import { validateQuestionSettings } from '../question-settings'
import type { StartVerificationOptions } from '../operations'
import { parseNativeDockEdit, type NativeDisplayResponse, type NativeDockEdit } from '../native-display-settings'
import { DOCK_PANELS, normalizeDockLayout } from '../native-layout-migration'

export const AGENT_METHODS = ['display.read', 'display.collections', 'display.favorite.set', 'display.layout.set', 'clipboard.ack', 'business.request', 'control.status', 'agent.start', 'agent.stop', 'agent.send', 'agent.abort', 'agent.queue', 'agent.mode.set', 'agent.yolo.set',
  'resources.preview', 'resources.open', 'generated.list', 'generated.preview', 'generated.reference', 'references.list', 'references.prepare', 'references.release', 'references.preview', 'attachments.prepare', 'attachments.importClipboard', 'attachments.release', 'attachments.preview', 'queue.remove', 'queue.edit', 'queue.send',
  'project.list', 'project.worktrees', 'project.catalog', 'project.add', 'project.remove', 'project.select', 'conversation.select', 'conversation.start', 'conversation.resume', 'conversation.send', 'conversation.abort', 'reading.get', 'reading.set', 'drafts.load', 'drafts.bind', 'drafts.save', 'drafts.clear', 'drafts.discardLocal', 'drafts.list',
  ...NATIVE_TEXT_METHODS,
  'session.state', 'session.list', 'session.switch', 'session.new', 'session.entries', 'session.history.page', 'session.history.index',
  'pending.target', 'permission.pending', 'permission.resolve', 'permission.policy.get', 'permission.policy.set', 'project.trust.get', 'project.trust.set',
  'question.pending', 'question.resolve', 'question.settings.get', 'question.settings.set', 'capability.get', 'capability.update',
  'git.status', 'verification.discover', 'verification.list', 'verification.start', 'verification.cancel'] as const
export type AgentMethod = typeof AGENT_METHODS[number]
export interface AgentDomainParameters extends NativeHistoryParameters, NativeWorkspaceParameters, NativeConversationParameters, NativeReadingParameters, NativeAttachmentParameters, NativeReferenceParameters, NativeTextReferenceParameters, NativeGeneratedImageParameters {
  'project.add': { cwd: string }
  'project.remove': { cwd: string }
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
  'drafts.bind': NativeDraftParameters['drafts.bind'] & { target: NativeConversationParameters['conversation.select']['target'] }
  'drafts.load': NativeDraftParameters['drafts.load'] & { target: NativeConversationParameters['conversation.select']['target'] }
  'drafts.save': NativeDraftParameters['drafts.save'] & { target: NativeConversationParameters['conversation.select']['target'] }
  'drafts.clear': NativeDraftParameters['drafts.clear'] & { target: NativeConversationParameters['conversation.select']['target'] }
  'business.request': NativeBusinessRequest
  'attachments.preview': NativeAttachmentPreviewParams
  'queue.remove': NativeQueueParameters
  'queue.edit': NativeQueueParameters
  'queue.send': NativeQueueParameters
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
/** Private G1 continuation of one encoded response; sequence starts at zero. */
export interface AgentResponseChunk { kind: 'response-chunk'; id: number; sequence: number; done: boolean; data: string }
/** Negotiated eventChunks continuation; eventSequence is the original event sequence. */
export interface AgentEventChunk { kind: 'event-chunk'; eventSequence: number; sequence: number; done: boolean; data: string }
export const AGENT_HELLO = JSON.stringify({ kind: 'desktop-hello', bootstrap: 1,
  versions: [{ major: 1, minor: 0, supported: ['control', 'agent'], required: ['control', 'agent'] }] })

const fields = (value: unknown, keys: readonly string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && keys.every(key => Object.hasOwn(value, key))
function displayLayoutEdit(value: unknown): value is AgentDomainParameters['display.layout.set'] {
  if (!fields(value, ['expected', 'next'])
    || !fields(value.expected, ['layout', 'visibility'])) return false
  const { layout, visibility } = value.expected
  if (!optionalFields(visibility, [], DOCK_PANELS)
    || Object.values(visibility).some(visible => typeof visible !== 'boolean') || visibility.chat === false) return false
  try {
    // Reuse the layout validators, but keep both wire values intact for the store's CAS.
    return (layout === null || isDeepStrictEqual(layout, normalizeDockLayout(layout)))
      && isDeepStrictEqual(value.next, parseNativeDockEdit(value.next))
  } catch { return false }
}
const text = (value: unknown): value is string =>
  typeof value === 'string' && value.length > 0 && !value.includes('\0')
const optionalCwd = (p: unknown): boolean => p === null || (fields(p, ['cwd']) && text(p.cwd))
const resolution = (value: unknown): value is ToolPermissionResolution =>
  value === 'deny' || value === 'allow-once' || value === 'allow-session' || value === 'allow-project'
const response = (value: unknown): value is ExtensionUiResponse =>
  (fields(value, ['value']) && typeof value.value === 'string')
  || (fields(value, ['customAnswer']) && text(value.customAnswer) && value.customAnswer.trim().length > 0)
  || (fields(value, ['confirmed']) && typeof value.confirmed === 'boolean')
  || (fields(value, ['cancelled']) && value.cancelled === true)
const rules = (value: unknown): value is Partial<ToolPermissionRules> | null => {
  if (value === null) return true
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false
  return Object.entries(value).every(([key, decision]) => ['read', 'write', 'shell', 'network', 'external'].includes(key)
    && (decision === 'allow' || decision === 'ask' || decision === 'deny'))
}
const capabilityUpdate = (v: unknown): v is CapabilitySettingsUpdate => {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return false
  const p = v as Record<string, unknown>
  if (!(fields(p, ['expectedRevision', 'catalogueRevision', 'change']) || fields(p, ['cwd', 'expectedRevision', 'catalogueRevision', 'change']))
    || ('cwd' in p && !text(p.cwd)) || typeof p.expectedRevision !== 'number' || !Number.isSafeInteger(p.expectedRevision)
    || p.expectedRevision < 0 || !text(p.catalogueRevision)) return false
  const c = p.change
  return (fields(c, ['type', 'preset']) && c.type === 'preset' && ['minimal', 'standard', 'no-skills'].includes(c.preset as string))
    || (fields(c, ['type', 'id', 'enabled']) && c.type === 'toggle' && text(c.id) && typeof c.enabled === 'boolean')
}
const optionalFields = (value: unknown, required: readonly string[], _optional: readonly string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && required.every(key => Object.hasOwn(value, key))
const verificationOptions = (value: unknown): value is StartVerificationOptions => {
  if (!optionalFields(value, [], ['kinds', 'sessionPath', 'sourceRunId', 'repairAttempt'])) return false
  return (!('kinds' in value) || (Array.isArray(value.kinds) && value.kinds.length <= 4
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

function agentTokenRules(envelope: unknown): DesktopJsonTokenRules | undefined {
  if (!fields(envelope, ['kind', 'id', 'method', 'params']) || envelope.kind !== 'request') return
  if (envelope.method === 'reading.set') return {
    number(path, value) {
      if (path.length === 3 && path[0] === 'params' && path[1] === 'position' && path[2] === 'offset') {
        return Number.isFinite(value) && !Object.is(value, -0)
      }
    }
  }
  if (envelope.method === 'display.layout.set') return {
    // Only split ratios in the two CAS trees; the layout validator checks bounds.
    number: (path, value) => path.at(-1) === 'ratio' && dockTreeField(path) ? Number.isFinite(value) : undefined,
    // Four nested splits in the five-panel tree put the last leaf fields at depth 9.
    extraDepth: path => path.length === 9 && (path[8] === 'type' || path[8] === 'panel') && dockTreeField(path)
  }
}

/** Additional cached-source bits in pion:display-invalidated. Consumers reread
 * only the corresponding existing caches, without invoking mutations. */
export const AGENT_CACHED_DISPLAY_DOMAINS: Readonly<Record<string, number>> = Object.freeze({
  'pion:git-snapshot': 16,
  'pion:verification-runs': 32,
  'pion:native-generated-image': 64
})

/** The event never entered the transport output queue. Its capability owner may
 * settle this attempt as not-dispatched; this says nothing about prior events. */
export class AgentEventNotDispatchedError extends Error {}
export class AgentRequestParameterError extends Error {
  constructor(readonly requestId: number, options?: ErrorOptions) { super('Invalid agent parameters', options) }
}
export function parseAgentRequest(input: string): AgentRequest {
  const parsed = parseDesktopJson(input, 1024 * 1024, agentTokenRules)
  if (!parsed.ok) {
    // Keep canonical envelope identity checks while distinguishing a parameter
    // numeric rejection from broken JSON/framing. Duplicate keys remain invalid.
    const envelope = parseDesktopJson(input, 1024 * 1024, () => ({
      number: path => path[0] === 'params' ? true : undefined
    }))
    const value = envelope.ok ? envelope.value : undefined
    if (fields(value, ['kind', 'id', 'method', 'params']) && value.kind === 'request'
      && typeof value.id === 'number' && Number.isSafeInteger(value.id) && value.id > 0
      && AGENT_METHODS.includes(value.method as AgentMethod)) throw new AgentRequestParameterError(value.id)
  }
  const v = parsed.ok ? parsed.value : undefined
  if (!fields(v, ['kind', 'id', 'method', 'params']) || v.kind !== 'request' || typeof v.id !== 'number'
    || !Number.isSafeInteger(v.id) || v.id < 1 || !AGENT_METHODS.includes(v.method as AgentMethod)) throw new Error('Invalid agent request')
  try {
  if (NATIVE_TEXT_METHODS.includes(v.method as NativeTextMethod)) {
    parseNativeTextParams(v.method as NativeTextMethod, JSON.stringify(v.params))
    return v as unknown as AgentRequest
  }
  const receipt = receiptPayload(v.method as string, v.params)
  const p = receipt?.original ?? v.params
  let valid = false
  switch (v.method) {
    case 'clipboard.ack': parseNativeClipboardAck(JSON.stringify(p)); valid = true; break
    case 'resources.preview': case 'resources.open': parseNativeRemoteResourceParams(JSON.stringify(p), v.method === 'resources.open'); valid = true; break
    case 'generated.list': case 'generated.preview': case 'generated.reference':
      parseNativeGeneratedImageParams(v.method, JSON.stringify(p)); valid = true; break
    case 'drafts.list': parseNativeDraftListParams(JSON.stringify(p)); valid = true; break
    case 'drafts.discardLocal': parseNativeDraftParams(v.method, JSON.stringify(p)); valid = true; break
    case 'drafts.load': case 'drafts.bind': case 'drafts.save': case 'drafts.clear': {
      if (!p || typeof p !== 'object' || Array.isArray(p) || !Object.hasOwn(p, 'target')) break
      const { target: rawTarget, ...data } = p as Record<string, unknown>
      const target = parseNativeConversationParams('conversation.select', JSON.stringify({ target: rawTarget })).target
      const draft = parseNativeDraftParams(v.method, JSON.stringify(data))
      valid = target.cwd === draft.key.cwd && (v.method === 'drafts.clear'
        || (target.sessionPath === draft.key.sessionPath && target.sessionId === draft.key.sessionId))
      break
    }
    case 'business.request': parseNativeBusinessRequest(JSON.stringify(p)); valid = true; break
    case 'control.status': valid = p === null || (fields(p, ['startupProject']) && p.startupProject === true); break
    case 'agent.stop': case 'agent.abort': case 'session.state': case 'session.new':
    case 'session.entries': case 'permission.pending': case 'question.pending': case 'question.settings.get': valid = p === null; break
    case 'agent.start': case 'permission.policy.get': case 'project.trust.get': valid = fields(p, ['cwd']) && text(p.cwd); break
    case 'project.trust.set': valid = fields(p, ['cwd', 'trusted']) && text(p.cwd)
      && (typeof p.trusted === 'boolean' || p.trusted === null); break
    case 'session.list': case 'capability.get': valid = optionalCwd(p); break
    case 'session.history.page': case 'session.history.index':
      // The outer frame parser already rejected duplicate keys and invalid numeric tokens.
      parseNativeHistoryParams(v.method, JSON.stringify(p)); valid = true; break
    case 'session.switch': valid = fields(p, ['sessionPath']) && text(p.sessionPath); break
    case 'agent.send': case 'agent.queue': valid = fields(p, ['message']) && typeof p.message === 'string' && p.message.length > 0 && !p.message.includes('\0'); break
    case 'agent.mode.set': valid = fields(p, ['mode']) && (p.mode === 'build' || p.mode === 'plan'); break
    case 'agent.yolo.set': valid = fields(p, ['enabled']) && typeof p.enabled === 'boolean'; break
    case 'references.list': parseNativeReferenceParams(v.method, JSON.stringify(p)); valid = true; break
    case 'references.prepare': case 'references.release': case 'references.preview': parseNativeTextReferenceParams(v.method, JSON.stringify(p)); valid = true; break
    case 'attachments.preview': parseNativeAttachmentPreviewParams(JSON.stringify(p)); valid = true; break
    case 'attachments.prepare': case 'attachments.importClipboard': case 'attachments.release': parseNativeAttachmentParams(v.method, JSON.stringify(p)); valid = true; break
    case 'queue.remove': case 'queue.edit': case 'queue.send': parseNativeQueueParams(v.method, JSON.stringify(p)); valid = true; break
    case 'project.list': case 'project.worktrees': case 'project.catalog': parseNativeWorkspaceParams(v.method, JSON.stringify(p)); valid = true; break
    case 'project.add': case 'project.remove': parseProjectMutation(JSON.stringify(p)); valid = true; break
    case 'project.select': parseProjectSelection(JSON.stringify(p)); valid = true; break
    case 'conversation.select': case 'conversation.start': case 'conversation.resume': case 'conversation.send': case 'conversation.abort':
      parseNativeConversationParams(v.method, JSON.stringify(p)); valid = true; break
    case 'display.read': parseNativeDisplayReadParams(JSON.stringify(p)); valid = true; break
    case 'display.collections': parseNativeDisplayCollectionsParams(JSON.stringify(p)); valid = true; break
    case 'display.layout.set': valid = displayLayoutEdit(p); break
    case 'display.favorite.set': parseNativeDisplayFavoriteSetParams(JSON.stringify(p)); valid = true; break
    case 'reading.get': case 'reading.set': parseNativeReadingParams(v.method, JSON.stringify(p)); valid = true; break
    case 'pending.target': valid = fields(p, ['kind', 'requestId', 'cwd', 'sessionPath'])
      && (p.kind === 'permission' || p.kind === 'question') && text(p.requestId)
      && text(p.cwd) && text(p.sessionPath); break
    case 'permission.resolve': valid = fields(p, ['requestId', 'resolution']) && text(p.requestId) && resolution(p.resolution); break
    case 'question.resolve': valid = fields(p, ['requestId', 'response']) && text(p.requestId) && response(p.response); break
    case 'question.settings.set':
      try { validateQuestionSettings(p); valid = fields(p, ['timeoutMinutes']) } catch { valid = false }
      break
    case 'permission.policy.set': valid = fields(p, ['cwd', 'updates']) && text(p.cwd) && rules(p.updates); break
    case 'capability.update': valid = capabilityUpdate(p); break
    case 'git.status': valid = fields(p, ['cwd']) && text(p.cwd); break
    case 'verification.discover': valid = optionalFields(p, ['cwd'], ['force']) && text(p.cwd)
      && (!('force' in p) || typeof p.force === 'boolean'); break
    case 'verification.list': valid = p === null || (optionalFields(p, [], ['cwd', 'sessionPath'])
      && (!('cwd' in p) || text(p.cwd)) && (!('sessionPath' in p) || text(p.sessionPath))); break
    case 'verification.start': valid = optionalFields(p, ['cwd'], ['options']) && text(p.cwd)
      && (!('options' in p) || verificationOptions(p.options)); break
    case 'verification.cancel': valid = fields(p, ['runId']) && text(p.runId); break
  }
  if (!valid) throw new Error('Invalid agent parameters')
  return v as unknown as AgentRequest
  } catch (cause) { throw new AgentRequestParameterError(v.id as number, { cause }) }
}
export function isAgentAccept(input: string): boolean {
  const parsed = parseDesktopJson(input)
  const v = parsed.ok ? parsed.value : undefined
  return fields(v, ['kind', 'major', 'minor', 'families']) && v.kind === 'desktop-accept' && v.major === 1 && v.minor === 0
    && Array.isArray(v.families) && v.families.length === 2 && v.families[0] === 'agent' && v.families[1] === 'control'
}
