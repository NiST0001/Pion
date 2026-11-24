import type { CodexImageRequestModel } from './image-generation'

/** Exact SDK row selector for inline generated previews. Gallery callers omit it. */
export interface NativeGeneratedImageBinding {
  toolCallId: string
  resultEntryId: string
  assistantEntryId?: string
}

/** UI projection only. The original, path and full result details remain private. */
export interface NativeGeneratedImageMetadata {
  id: string
  width: number
  height: number
  byteLength: number
  requestedModel: CodexImageRequestModel
  resolvedModel: null
}
export interface NativeBoundGeneratedImageMetadata extends NativeGeneratedImageMetadata {
  binding: NativeGeneratedImageBinding
}
export interface NativeGeneratedImagePreview {
  id: string
  thumbnail: { mimeType: 'image/png'; width: number; height: number; data: string }
}
/** Produced only by an explicit reference-selection operation. It is a literal
 * validated project-relative path, never an opaque ID substituted for a path. */
export interface NativeGeneratedImageReference {
  id: string
  path: string
  mimeType: 'image/png'
}
export const NATIVE_GENERATED_IMAGE_LIMITS = Object.freeze({ entries: 8, retainedBytes: 32 * 1024 * 1024 })
