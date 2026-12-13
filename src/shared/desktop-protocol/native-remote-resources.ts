import { isAllowedExternalLink } from '../external-link'
import { parseDesktopJson } from './handshake'
import { nativeConversationTarget, type NativeConversationTarget } from './native-conversation'

export interface NativeRemoteResourceParams { target: NativeConversationTarget; url: string }
export interface NativeRemoteResourceOpened { target: NativeConversationTarget; sourceUrl: string; opened: true }
export interface NativeRemoteResourcePreview {
  target: NativeConversationTarget
  sourceUrl: string
  thumbnail: { mimeType: 'image/png'; width: number; height: number; data: string }
}
/** URL syntax only; the existing host owns the explicit request and network IO. */
export function parseNativeRemoteResourceUrl(value: unknown): URL {
  if (typeof value !== 'string' || value.length === 0) throw new Error('Invalid remote resource URL')
  const url = new URL(value)
  if (!['http:', 'https:'].includes(url.protocol) || !url.hostname) throw new Error('Invalid remote resource URL')
  return url
}
/** Accept raw JSON, preserving duplicate-key rejection and avoiding getters. */
export function parseNativeRemoteResourceParams(raw: unknown, open = false): NativeRemoteResourceParams {
  const parsed = parseDesktopJson(raw)
  return validateNativeRemoteResourceParams(parsed.ok ? parsed.value : undefined, open)
}
export function validateNativeRemoteResourceParams(p: unknown, open = false): NativeRemoteResourceParams {
  if (!p || typeof p !== 'object' || Array.isArray(p)
    || !Object.hasOwn(p, 'target') || !Object.hasOwn(p, 'url')) throw new Error('Invalid remote resource parameters')
  const record = p as Record<string, unknown>
  if (open) {
    if (!isAllowedExternalLink(record.url)) throw new Error('Invalid external URL')
  } else parseNativeRemoteResourceUrl(record.url)
  const target = nativeConversationTarget(record.target)
  return { target, url: record.url as string }
}
