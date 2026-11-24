import type { ToolPermissionCategory, ToolPermissionRequest } from '../types'
import type { QuestionSettings } from '../question-settings'
import type { SessionTask } from '../types'
import type { GeneratedImageDetails } from '../image-generation'

/** FD3-only transaction header. Peer fields correlate; captured pipe owns authority.
 * This is a first-party runtime/software boundary: a hostile same-process SDK
 * plugin with direct inherited-FD access is outside its trust model. Private
 * receipt identity, transfer IDs and nonces provide no OS authentication. */
export interface NativeGeneratedImageTransfer {
  runtimeId: string
  toolCallId: string
  cwd: string
  sha256: string
  chunks: number
  details: GeneratedImageDetails
}
export const GENERATED_IMAGE_CHUNK_BYTES = 6 * 1024
export const GENERATED_IMAGE_TRANSFER_BYTES = 16 * 1024 * 1024

/** FD3-only proof for a positively acknowledged byte transfer on the same pipe. */
export interface NativeGeneratedImageAppendProof {
  transferId: number
  runtimeId: string
  toolCallId: string
  sessionPath: string
  sessionId: string
  assistantEntryId: string
  toolResultEntryId: string
}

export function parseNativeGeneratedImageAppendProof(input: unknown): NativeGeneratedImageAppendProof {
  const proof = input as NativeGeneratedImageAppendProof
  const textKeys = ['runtimeId', 'toolCallId', 'sessionPath', 'sessionId', 'assistantEntryId', 'toolResultEntryId'] as const
  if (!proof || typeof proof !== 'object' || Array.isArray(proof)
    || Object.keys(proof).length !== textKeys.length + 1 || !Object.hasOwn(proof, 'transferId')
    || !Number.isSafeInteger(proof.transferId) || proof.transferId < 1
    || textKeys.some(key => {
      const value = proof[key]
      return !Object.hasOwn(proof, key) || typeof value !== 'string' || value.length === 0 || value.length > 4096 || value.includes('\0')
    }) || proof.assistantEntryId === proof.toolResultEntryId) throw new Error('Invalid generated image append proof')
  return { ...proof }
}

/** Full selected SDK branch, emitted only by the owned factory callback. */
export interface NativeTaskRuntimeSnapshot {
  runtimeId: string
  revision: number
  cwd: string
  sessionPath: string
  sessionId: string
  leafId: string | null
  tasks: SessionTask[]
}

export function parseNativeTaskRuntimeSnapshot(input: unknown): NativeTaskRuntimeSnapshot {
  const row = input as NativeTaskRuntimeSnapshot
  const text = (value: unknown): value is string => typeof value === 'string' && value.length > 0 && value.length <= 4096 && !value.includes('\0')
  if (!row || typeof row !== 'object' || Array.isArray(row)
    || Object.keys(row).sort().join(',') !== 'cwd,leafId,revision,runtimeId,sessionId,sessionPath,tasks'
    || !text(row.runtimeId) || !text(row.cwd) || !text(row.sessionPath) || !text(row.sessionId)
    || (row.leafId !== null && !text(row.leafId)) || !Number.isSafeInteger(row.revision) || row.revision < 1
    || !Array.isArray(row.tasks) || row.tasks.length > 2048) throw new Error('Invalid native task receipt')
  const ids = new Set<string>()
  for (const task of row.tasks) {
    if (!task || typeof task !== 'object' || Array.isArray(task)
      || Object.keys(task).some(key => !['id', 'title', 'status', 'activeForm', 'description'].includes(key))
      || !(typeof task.id === 'string' ? text(task.id) : Number.isSafeInteger(task.id))
      || !text(task.title) || !['pending', 'in_progress', 'completed', 'deleted'].includes(task.status)
      || (task.activeForm !== undefined && (typeof task.activeForm !== 'string' || task.activeForm.length > 4096))
      || (task.description !== undefined && (typeof task.description !== 'string' || task.description.length > 8192))
      || ids.has(String(task.id))) throw new Error('Invalid native task row')
    ids.add(String(task.id))
  }
  return structuredClone(row)
}

/** Private inherited runtime pipe, never renderer-authored authority. */
export interface PolicyExecutionRequest {
  toolCallId: string
  toolName: string
  cwd: string
  categories: ToolPermissionCategory[]
  permission?: Pick<ToolPermissionRequest, 'toolName' | 'category' | 'policyCategories' | 'summary' | 'detail' | 'risks' | 'canRemember' | 'subagent'>
}

export interface PermissionRuntimeChannel {
  beginExecution(request: PolicyExecutionRequest): Promise<{ leaseId: string }>
  endExecution(leaseId: string): Promise<void>
  getQuestionSettings(): Promise<QuestionSettings>
  /** Internal runtime composition; never placed on the extension facade. */
  publishNativeTasks?(snapshot: NativeTaskRuntimeSnapshot | null): Promise<void>
  /** Available only when the captured native owner explicitly enables it. */
  generatedImagesEnabled?: boolean
  /** Resolves to the admitted transfer ID after the commit ACK. */
  publishGeneratedImage?(header: NativeGeneratedImageTransfer, bytes: Uint8Array): Promise<number>
  bindGeneratedImage?(proof: NativeGeneratedImageAppendProof): Promise<void>
  retire(): void
  shutdown(): Promise<void>
}
