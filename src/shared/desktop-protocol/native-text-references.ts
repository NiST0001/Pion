import { parseDesktopJson } from './handshake'
import { isNativeReferencePath } from './native-references'
import { parseNativeConversationParams, type NativeConversationTarget } from './native-conversation'

export const NATIVE_TEXT_REFERENCE_LIMITS = Object.freeze({ count: 32, bytes: 1024 * 1024, messageBytes: 24 * 1024 * 1024, groups: 8 })
// File.text-compatible replacement decoding can turn each source byte into
// a three-byte U+FFFD. This bounds derived snapshots, retaining the raw input cap.
export const NATIVE_TEXT_REFERENCE_SNAPSHOT_BYTES = 3 * NATIVE_TEXT_REFERENCE_LIMITS.bytes
// Fits the ordinary G1 frame even with worst-case JSON escaping.
export const NATIVE_TEXT_REFERENCE_PREVIEW_BYTES = 8 * 1024
export interface NativeTextReferencePreview { id: string; text: string; truncated: boolean }
export interface NativeTextReferenceReceipt {
  id: string
  name: string
  path: string
  byteLength: number
  mimeType: 'text/plain'
}
export interface NativeTextReferenceParameters {
  'references.prepare': { target: NativeConversationTarget; path: string }
  'references.release': { target: NativeConversationTarget; ids: string[] }
  'references.preview': { target: NativeConversationTarget; id: string }
}
export type NativeTextReferenceMethod = keyof NativeTextReferenceParameters
const extensions = new Set('bash c cc cfg conf cpp cs csharp css csv dockerfile env go graphql gql h hpp htm html ini java js json jsonc jsx kt less lock log markdown md mdx mjs mts patch php py rb rs sass scss sh sql svelte swift toml ts tsx txt vue xml yaml yml zsh'.split(' '))
const filenames = new Set('.editorconfig .env .gitattributes .gitignore .gitmodules .npmrc dockerfile gemfile license makefile procfile rakefile readme'.split(' '))
export function isNativeTextReferencePath(value: unknown): value is string {
  // Candidate and prepared paths share metadata safety, including every .git
  // component, bidi/control characters and the same bounded relative path.
  if (!isNativeReferencePath(value)) return false
  const name = value.split('/').at(-1)!.toLowerCase()
  return filenames.has(name) || extensions.has(name.slice(name.lastIndexOf('.') + 1))
}
export function isNativeTextReferenceId(value: unknown): value is string {
  return typeof value === 'string' && /^reference-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value)
}
export function validateNativeTextReferenceIds(value: unknown): string[] {
  if (!Array.isArray(value) || value.length > NATIVE_TEXT_REFERENCE_LIMITS.count || !value.every(isNativeTextReferenceId)
    || new Set(value).size !== value.length) throw new Error('Invalid native text reference IDs')
  return [...value]
}
export function parseNativeTextReferenceParams<M extends NativeTextReferenceMethod>(method: M, raw: unknown): NativeTextReferenceParameters[M] {
  const parsed = parseDesktopJson(raw, 32 * 1024)
  const p = parsed.ok ? parsed.value : undefined
  const prepare = method === 'references.prepare'
  const preview = method === 'references.preview'
  if ((!prepare && !preview && method !== 'references.release') || !p || typeof p !== 'object' || Array.isArray(p)
    || Object.keys(p).length !== 2 || !Object.hasOwn(p, 'target') || !Object.hasOwn(p, prepare ? 'path' : preview ? 'id' : 'ids')) throw new Error('Invalid native text reference parameters')
  const record = p as Record<string, unknown>
  const target = parseNativeConversationParams('conversation.select', JSON.stringify({ target: record.target })).target
  if (prepare ? !isNativeTextReferencePath(record.path) : false) throw new Error('Invalid native text reference path')
  if (preview && !isNativeTextReferenceId(record.id)) throw new Error('Invalid native text reference ID')
  if (!prepare && !preview) validateNativeTextReferenceIds(record.ids)
  return { ...record, target } as unknown as NativeTextReferenceParameters[M]
}
