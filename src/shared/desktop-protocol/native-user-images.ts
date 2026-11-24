import type { NativeAttachmentPreviewResponse } from './native-attachment-preview'

export const NATIVE_USER_IMAGES = '_pionUserImages'
export const NATIVE_USER_IMAGE_LIMITS = Object.freeze({ perMessage: 4, wireBytes: 96 * 1024 })

/** Display-only receipt on a verified native history page's user message. */
export interface NativeUserImages {
  version: 1
  items: Array<{
    /** Zero-based index in the original SDK content array, before text projection. */
    partIndex: number
    /** Independently generated PNG; null represents unavailable preview pixels. */
    thumbnail: NativeAttachmentPreviewResponse['thumbnail'] | null
  }>
  /** Additional eligible image blocks beyond the per-message display cap. */
  omitted: number
}
