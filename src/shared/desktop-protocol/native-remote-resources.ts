import { isAllowedExternalLink } from '../external-link'
import { parseDesktopJson } from './handshake'
import { parseNativeConversationParams, type NativeConversationTarget } from './native-conversation'

export const NATIVE_REMOTE_RESOURCE_LIMITS = Object.freeze({
  urlCharacters: 4096, requestCharacters: 32 * 1024,
  sourceBytes: 8 * 1024 * 1024, sourceDimension: 4096, sourcePixels: 16_000_000,
  dimension: 512, bytes: 96 * 1024, deadlineMs: 15_000
})
export interface NativeRemoteResourceParams { target: NativeConversationTarget; url: string }
export interface NativeRemoteResourceOpened { target: NativeConversationTarget; sourceUrl: string; opened: true }
export interface NativeRemoteResourcePreview {
  target: NativeConversationTarget
  sourceUrl: string
  thumbnail: { mimeType: 'image/png'; width: number; height: number; data: string }
}
/** Lexical admission only; the host separately validates DNS and pins connect.
 * These application checks provide no OS network sandbox. */
export function parseNativeRemoteResourceUrl(value: unknown): URL {
  if (typeof value !== 'string' || value.length === 0 || value.length > NATIVE_REMOTE_RESOURCE_LIMITS.urlCharacters
    || /[\u0000-\u0020\u007f-\u009f\\]/u.test(value) || !/^https?:\/\//.test(value)
    || /^https?:\/\/[^/?#]*@/.test(value)
    || /%(?:0[0-9a-f]|1[0-9a-f]|7f|8[0-9a-f]|9[0-9a-f])/i.test(value)) throw new Error('Invalid remote resource URL')
  const url = new URL(value)
  if (!['http:', 'https:'].includes(url.protocol) || !url.hostname || url.username || url.password || url.hash
    || /(?:^|\.)(?:localhost|local|internal|home|lan|test|invalid|onion)\.?$/i.test(url.hostname)
    || url.hostname.endsWith('.')) throw new Error('Invalid remote resource URL')
  return url
}
/** Accept raw JSON, preserving duplicate-key rejection and avoiding getters. */
export function parseNativeRemoteResourceParams(raw: unknown, open = false): NativeRemoteResourceParams {
  const parsed = parseDesktopJson(raw, NATIVE_REMOTE_RESOURCE_LIMITS.requestCharacters)
  const p = parsed.ok ? parsed.value : undefined
  if (!p || typeof p !== 'object' || Array.isArray(p) || Object.keys(p).length !== 2
    || !Object.hasOwn(p, 'target') || !Object.hasOwn(p, 'url')) throw new Error('Invalid remote resource parameters')
  const record = p as Record<string, unknown>
  if (open) {
    if (!isAllowedExternalLink(record.url)) throw new Error('Invalid external URL')
  } else parseNativeRemoteResourceUrl(record.url)
  const target = parseNativeConversationParams('conversation.select', JSON.stringify({ target: record.target })).target
  return { target, url: record.url as string }
}
