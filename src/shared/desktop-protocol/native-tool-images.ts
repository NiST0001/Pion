import type { NativeUserImages } from './native-user-images'

export const NATIVE_TOOL_IMAGES = '_pionToolImages'

/** Optional display-only receipt on the original toolResult of a verified page.
 * `assistantEntryId` is the SDK row that owns the call, even across pages. */
export type NativeToolImages = { version: 1; assistantEntryId: string } & (
  | ({ kind: 'inline' } & Pick<NativeUserImages, 'items' | 'omitted'>)
  | { kind: 'generated-unavailable' }
)
