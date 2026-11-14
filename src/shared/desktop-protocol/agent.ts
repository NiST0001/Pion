import { parseDesktopJson } from './handshake'
import { parseNativeClipboardAck, type NativeClipboardAck } from './native-clipboard'
import { parseNativeBusinessRequest, type NativeBusinessRequest } from './native-business'
import { parseNativeHistoryParams, type NativeHistoryParameters } from './native-history'
import { parseNativeWorkspaceParams, type NativeWorkspaceParameters } from './native-workspace'
import { parseNativeConversationParams, type NativeConversationParameters } from './native-conversation'
import { parseNativeReadingParams, type NativeReadingParameters } from './native-reading'
import { parseNativeDisplayReadParams, parseNativeDisplayCollectionsParams, type NativeDisplayReadParams, type NativeDisplayCollectionsParams } from './native-display-settings'
import { parseNativeDraftParams, parseNativeDraftListParams, type NativeDraftParameters, type NativeDraftListParams } from './native-drafts'
import { parseNativeRemoteResourceParams, type NativeRemoteResourceParams } from './native-remote-resources'
import { parseNativeAttachmentParams, type NativeAttachmentParameters } from './native-attachments'
import { parseNativeQueueParams, type NativeQueueParameters } from './native-queue'
import { parseNativeReferenceParams, type NativeReferenceParameters } from './native-references'
import { parseNativeTextReferenceParams, type NativeTextReferenceParameters } from './native-text-references'
import { parseNativeAttachmentPreviewParams, type NativeAttachmentPreviewParams } from './native-attachment-preview'
import type { CapabilitySettingsUpdate } from '../capability-settings'
import type { ExtensionUiResponse, ToolPermissionResolution, ToolPermissionRules } from '../types'
import { validateQuestionSettings } from '../question-settings'
import type { StartVerificationOptions } from '../operations'
import type { CreateWorkflowRequest } from '../workflows'

export const AGENT_METHODS = ['display.read', 'display.collections', 'clipboard.ack', 'business.request', 'control.status', 'agent.start', 'agent.stop', 'agent.send', 'agent.abort', 'agent.queue', 'agent.mode.set', 'agent.yolo.set',
  'resources.preview', 'resources.open', 'generated.list', 'generated.preview', 'generated.reference', 'references.list', 'references.prepare', 'references.release', 'attachments.prepare', 'attachments.release', 'attachments.preview', 'queue.remove', 'queue.edit', 'queue.send',
  'project.list', 'project.worktrees', 'conversation.select', 'conversation.send', 'conversation.abort', 'reading.get', 'reading.set', 'drafts.load', 'drafts.bind', 'drafts.save', 'drafts.clear', 'drafts.list',
  'session.state', 'session.list', 'session.switch', 'session.new', 'session.entries', 'session.history.page', 'session.history.index',
  'permission.pending', 'permission.resolve', 'permission.policy.get', 'permission.policy.set', 'project.trust.get', 'project.trust.set',
  'question.pending', 'question.resolve', 'question.settings.get', 'question.settings.set', 'capability.get', 'capability.update',
  'git.status', 'verification.discover', 'verification.list', 'verification.start', 'verification.cancel',
  'workflow.list', 'workflow.create', 'workflow.start', 'workflow.cancel'] as const
export type AgentMethod = typeof AGENT_METHODS[number]
export interface AgentDomainParameters extends NativeHistoryParameters, NativeWorkspaceParameters, NativeConversationParameters, NativeReadingParameters, NativeAttachmentParameters, NativeReferenceParameters, NativeTextReferenceParameters {
  'display.read': NativeDisplayReadParams
  'display.collections': NativeDisplayCollectionsParams
  'clipboard.ack': NativeClipboardAck
  'resources.preview': NativeRemoteResourceParams
  'resources.open': NativeRemoteResourceParams
  'generated.list': { target: NativeConversationParameters['conversation.select']['target'] }
  'generated.preview': { target: NativeConversationParameters['conversation.select']['target']; id: string }
  'generated.reference': { target: NativeConversationParameters['conversation.select']['target']; id: string }
  'drafts.list': NativeDraftListParams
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
  'workflow.list': { cwd: string } | null
  'workflow.create': CreateWorkflowRequest
  'workflow.start': { id: string }
  'workflow.cancel': { id: string }
}
export type AgentDomainRequest = { [M in keyof AgentDomainParameters]:
  { kind: 'request'; id: number; method: M; params: AgentDomainParameters[M] }
}[keyof AgentDomainParameters]
export interface AgentRequest { kind: 'request'; id: number; method: AgentMethod; params: unknown }
export const AGENT_HELLO = JSON.stringify({ kind: 'desktop-hello', bootstrap: 1,
  versions: [{ major: 1, minor: 0, supported: ['control', 'agent'], required: ['control', 'agent'] }] })

const fields = (value: unknown, keys: readonly string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key))
const text = (value: unknown, max = 4096): value is string =>
  typeof value === 'string' && value.length > 0 && value.length <= max && !value.includes('\0')
const optionalCwd = (p: unknown): boolean => p === null || (fields(p, ['cwd']) && text(p.cwd))
const resolution = (value: unknown): value is ToolPermissionResolution =>
  value === 'deny' || value === 'allow-once' || value === 'allow-session' || value === 'allow-project'
const response = (value: unknown): value is ExtensionUiResponse =>
  (fields(value, ['value']) && typeof value.value === 'string' && value.value.length <= 12000)
  || (fields(value, ['customAnswer']) && text(value.customAnswer, 12000) && value.customAnswer.trim().length > 0)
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
    || p.expectedRevision < 0 || !text(p.catalogueRevision, 512)) return false
  const c = p.change
  return (fields(c, ['type', 'preset']) && c.type === 'preset' && ['minimal', 'standard', 'no-skills'].includes(c.preset as string))
    || (fields(c, ['type', 'id', 'enabled']) && c.type === 'toggle' && text(c.id, 512) && typeof c.enabled === 'boolean')
}
const optionalFields = (value: unknown, required: readonly string[], optional: readonly string[]): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
  && required.every(key => Object.hasOwn(value, key))
  && Object.keys(value).every(key => required.includes(key) || optional.includes(key))
const verificationOptions = (value: unknown): value is StartVerificationOptions => {
  if (!optionalFields(value, [], ['kinds', 'sessionPath', 'sourceRunId', 'repairAttempt'])) return false
  return (!('kinds' in value) || (Array.isArray(value.kinds) && value.kinds.length <= 4
    && value.kinds.every(kind => ['typecheck', 'lint', 'test', 'build'].includes(kind))
    && new Set(value.kinds).size === value.kinds.length))
    && (!('sessionPath' in value) || text(value.sessionPath))
    && (!('sourceRunId' in value) || text(value.sourceRunId, 512))
    && (!('repairAttempt' in value) || (typeof value.repairAttempt === 'number'
      && Number.isSafeInteger(value.repairAttempt) && value.repairAttempt >= 0))
}
const workflowCreate = (value: unknown): value is CreateWorkflowRequest =>
  fields(value, ['cwd', 'goal']) && text(value.cwd) && text(value.goal, 8000) && value.goal.trim().length > 0

export function parseAgentRequest(input: string): AgentRequest {
  const parsed = parseDesktopJson(input, 1024 * 1024, 'reading-offset')
  const v = parsed.ok ? parsed.value : undefined
  if (!fields(v, ['kind', 'id', 'method', 'params']) || v.kind !== 'request' || typeof v.id !== 'number'
    || !Number.isSafeInteger(v.id) || v.id < 1 || !AGENT_METHODS.includes(v.method as AgentMethod)) throw new Error('Invalid agent request')
  const p = v.params
  let valid = false
  switch (v.method) {
    case 'clipboard.ack': parseNativeClipboardAck(JSON.stringify(p)); valid = true; break
    case 'resources.preview': case 'resources.open': parseNativeRemoteResourceParams(JSON.stringify(p)); valid = true; break
    case 'generated.list': case 'generated.preview': case 'generated.reference': {
      const withId = v.method !== 'generated.list'
      if (!fields(p, withId ? ['target', 'id'] : ['target'])) break
      parseNativeConversationParams('conversation.select', JSON.stringify({ target: p.target }))
      valid = !withId || (typeof p.id === 'string' && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(p.id))
      break
    }
    case 'drafts.list': parseNativeDraftListParams(JSON.stringify(p)); valid = true; break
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
    case 'control.status': case 'agent.stop': case 'agent.abort': case 'session.state': case 'session.new':
    case 'session.entries': case 'permission.pending': case 'question.pending': case 'question.settings.get': valid = p === null; break
    case 'agent.start': case 'permission.policy.get': case 'project.trust.get': valid = fields(p, ['cwd']) && text(p.cwd); break
    case 'project.trust.set': valid = fields(p, ['cwd', 'trusted']) && text(p.cwd)
      && (typeof p.trusted === 'boolean' || p.trusted === null); break
    case 'session.list': case 'capability.get': valid = optionalCwd(p); break
    case 'session.history.page': case 'session.history.index':
      // The outer frame parser already rejected duplicate keys and invalid numeric tokens.
      parseNativeHistoryParams(v.method, JSON.stringify(p)); valid = true; break
    case 'session.switch': valid = fields(p, ['sessionPath']) && text(p.sessionPath); break
    case 'agent.send': case 'agent.queue': valid = fields(p, ['message']) && text(p.message, 12000); break
    case 'agent.mode.set': valid = fields(p, ['mode']) && (p.mode === 'build' || p.mode === 'plan'); break
    case 'agent.yolo.set': valid = fields(p, ['enabled']) && typeof p.enabled === 'boolean'; break
    case 'references.list': parseNativeReferenceParams(v.method, JSON.stringify(p)); valid = true; break
    case 'references.prepare': case 'references.release': parseNativeTextReferenceParams(v.method, JSON.stringify(p)); valid = true; break
    case 'attachments.preview': parseNativeAttachmentPreviewParams(JSON.stringify(p)); valid = true; break
    case 'attachments.prepare': case 'attachments.release': parseNativeAttachmentParams(v.method, JSON.stringify(p)); valid = true; break
    case 'queue.remove': case 'queue.edit': case 'queue.send': parseNativeQueueParams(v.method, JSON.stringify(p)); valid = true; break
    case 'project.list': case 'project.worktrees': parseNativeWorkspaceParams(v.method, JSON.stringify(p)); valid = true; break
    case 'conversation.select': case 'conversation.send': case 'conversation.abort':
      parseNativeConversationParams(v.method, JSON.stringify(p)); valid = true; break
    case 'display.read': parseNativeDisplayReadParams(JSON.stringify(p)); valid = true; break
    case 'display.collections': parseNativeDisplayCollectionsParams(JSON.stringify(p)); valid = true; break
    case 'reading.get': case 'reading.set': parseNativeReadingParams(v.method, JSON.stringify(p)); valid = true; break
    case 'permission.resolve': valid = fields(p, ['requestId', 'resolution']) && text(p.requestId, 512) && resolution(p.resolution); break
    case 'question.resolve': valid = fields(p, ['requestId', 'response']) && text(p.requestId, 512) && response(p.response); break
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
    case 'verification.cancel': valid = fields(p, ['runId']) && text(p.runId, 512); break
    case 'workflow.list': valid = optionalCwd(p); break
    case 'workflow.create': valid = workflowCreate(p); break
    case 'workflow.start': case 'workflow.cancel': valid = fields(p, ['id']) && text(p.id, 512); break
  }
  if (!valid) throw new Error('Invalid agent parameters')
  return v as unknown as AgentRequest
}
export function isAgentAccept(input: string): boolean {
  const parsed = parseDesktopJson(input)
  const v = parsed.ok ? parsed.value : undefined
  return fields(v, ['kind', 'major', 'minor', 'families']) && v.kind === 'desktop-accept' && v.major === 1 && v.minor === 0
    && Array.isArray(v.families) && v.families.length === 2 && v.families[0] === 'agent' && v.families[1] === 'control'
}
