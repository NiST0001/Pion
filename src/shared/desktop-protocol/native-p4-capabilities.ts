import type { CapabilityChange } from '../capability-settings'
import type { ToolPermissionRules } from '../types'
import type { QuestionSettings } from '../question-settings'

export const NATIVE_P4_CAPABILITY_OPERATIONS = ['snapshot', 'update', 'policy.get', 'policy.set', 'policy.reset', 'question.get', 'question.set', 'mode.get', 'yolo.set', 'plan.set'] as const
export type NativeP4CapabilityOperation = typeof NATIVE_P4_CAPABILITY_OPERATIONS[number]
export interface NativeP4ModeMutationArgs { expectedBackendId: string; enabled: boolean; confirmed?: true }
export interface NativeP4PolicySnapshot {
  cwd: string
  policyRoot: string
  source: 'default' | 'local' | 'inherited'
  sourceCwd: string | null
  rules: ToolPermissionRules
  revision: string
}
export interface NativeP4PolicyResetArgs { expectedRevision: string }
export interface NativeP4PolicySetArgs extends NativeP4PolicyResetArgs { rules: Partial<ToolPermissionRules> }
export type NativeP4CapabilityArgs = Record<string, never>
  | { expectedRevision: number; catalogueRevision: string; change: CapabilityChange }
  | NativeP4PolicySetArgs | NativeP4PolicyResetArgs | QuestionSettings | NativeP4ModeMutationArgs
export const NATIVE_PERMISSION_CATEGORIES = ['read', 'write', 'shell', 'network', 'external'] as const
function invalid(): never { throw new Error('Invalid native capabilities parameters') }
function record(value: unknown, fields: readonly string[], partial = false): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)
    || ![Object.prototype, null].includes(Object.getPrototypeOf(value))) return invalid()
  const keys = Reflect.ownKeys(value)
  if ((!partial && keys.length !== fields.length) || (partial && !keys.length)) return invalid()
  for (const key of keys) {
    const d = Object.getOwnPropertyDescriptor(value, key)!
    if (typeof key !== 'string' || !fields.includes(key) || !d.enumerable || !Object.hasOwn(d, 'value')) return invalid()
  }
  return value as Record<string, unknown>
}
export function parseNativeP4CapabilityArgs(operation: string, value: unknown): NativeP4CapabilityArgs {
  if (!NATIVE_P4_CAPABILITY_OPERATIONS.includes(operation as NativeP4CapabilityOperation)) return invalid()
  if (['snapshot', 'policy.get', 'question.get', 'mode.get'].includes(operation)) return record(value, []) as Record<string, never>
  if (operation === 'update') {
    const p = record(value, ['expectedRevision', 'catalogueRevision', 'change'])
    if (typeof p.expectedRevision !== 'number' || !Number.isSafeInteger(p.expectedRevision) || p.expectedRevision < 0
      || typeof p.catalogueRevision !== 'string' || !/^[a-f0-9]{64}$/.test(p.catalogueRevision)) return invalid()
    const c = record(p.change, ['type', 'preset', 'id', 'enabled'], true)
    let change: CapabilityChange
    if (c.type === 'preset') {
      record(c, ['type', 'preset'])
      if (!['minimal', 'standard', 'no-skills'].includes(c.preset as string)) return invalid()
      change = { type: 'preset', preset: c.preset as 'minimal' | 'standard' | 'no-skills' }
    } else {
      record(c, ['type', 'id', 'enabled'])
      if (c.type !== 'toggle' || typeof c.enabled !== 'boolean' || typeof c.id !== 'string'
        || !/^(?:tool:[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}|(?:mcp|skill|extension):[a-f0-9]{64})$/.test(c.id)
        || ['tool:__proto__', 'tool:prototype', 'tool:constructor'].includes(c.id)) return invalid()
      change = { type: 'toggle', id: c.id, enabled: c.enabled }
    }
    return { expectedRevision: p.expectedRevision as number, catalogueRevision: p.catalogueRevision, change }
  }
  if (operation === 'policy.set' || operation === 'policy.reset') {
    const p = record(value, operation === 'policy.set' ? ['expectedRevision', 'rules'] : ['expectedRevision'])
    const expectedRevision = p.expectedRevision
    if (typeof expectedRevision !== 'string' || !/^[a-f0-9]{64}$/.test(expectedRevision)) return invalid()
    if (operation === 'policy.reset') return { expectedRevision }
    const r = record(p.rules, NATIVE_PERMISSION_CATEGORIES, true)
    const rules: Partial<ToolPermissionRules> = {}
    for (const key of NATIVE_PERMISSION_CATEGORIES) if (Object.hasOwn(r, key)) {
      if (!['allow', 'ask', 'deny'].includes(r[key] as string)) return invalid()
      rules[key] = r[key] as ToolPermissionRules[typeof key]
    }
    return { expectedRevision, rules }
  }
  if (operation === 'question.set') {
    const p = record(value, ['timeoutMinutes'])
    if (p.timeoutMinutes !== null && (typeof p.timeoutMinutes !== 'number' || !Number.isInteger(p.timeoutMinutes) || p.timeoutMinutes < 1 || p.timeoutMinutes > 300)) return invalid()
    return { timeoutMinutes: p.timeoutMinutes as number | null }
  }
  const enablingYolo = operation === 'yolo.set' && value !== null && typeof value === 'object'
    && Object.getOwnPropertyDescriptor(value, 'enabled')?.value === true
  const p = record(value, enablingYolo ? ['expectedBackendId', 'enabled', 'confirmed'] : ['expectedBackendId', 'enabled'])
  if (typeof p.expectedBackendId !== 'string' || !p.expectedBackendId.length || p.expectedBackendId.length > 256
    || /[\p{Cc}\u202a-\u202e\u2066-\u2069]/u.test(p.expectedBackendId)
    || typeof p.enabled !== 'boolean' || (enablingYolo && p.confirmed !== true)) return invalid()
  return { expectedBackendId: p.expectedBackendId, enabled: p.enabled, ...(enablingYolo ? { confirmed: true as const } : {}) }
}
