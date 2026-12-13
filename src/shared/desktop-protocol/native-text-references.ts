import { parseDesktopJson } from './handshake'
import { isNativeReferencePath } from './native-references'
import { nativeConversationTarget, type NativeConversationTarget } from './native-conversation'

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
  // Prepared paths share the original project-relative path structure.
  if (!isNativeReferencePath(value)) return false
  const name = value.split('/').at(-1)!.toLowerCase()
  return filenames.has(name) || extensions.has(name.slice(name.lastIndexOf('.') + 1))
}
export function isNativeTextReferenceId(value: unknown): value is string {
  return typeof value === 'string' && /^reference-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value)
}
export function validateNativeTextReferenceIds(value: unknown): string[] {
  if (!Array.isArray(value) || !value.every(isNativeTextReferenceId)
    || new Set(value).size !== value.length) throw new Error('Invalid native text reference IDs')
  return [...value]
}
export function parseNativeTextReferenceParams<M extends NativeTextReferenceMethod>(method: M, raw: unknown): NativeTextReferenceParameters[M] {
  // The enclosing G1 transport enforces its actual 1 MiB encoded frame.
  const parsed = parseDesktopJson(raw, 1024 * 1024)
  return validateNativeTextReferenceParams(method, parsed.ok ? parsed.value : undefined)
}
export function validateNativeTextReferenceParams<M extends NativeTextReferenceMethod>(method: M, p: unknown): NativeTextReferenceParameters[M] {
  const prepare = method === 'references.prepare'
  const preview = method === 'references.preview'
  if ((!prepare && !preview && method !== 'references.release') || !p || typeof p !== 'object' || Array.isArray(p)
    || !Object.hasOwn(p, 'target') || !Object.hasOwn(p, prepare ? 'path' : preview ? 'id' : 'ids')) throw new Error('Invalid native text reference parameters')
  const record = p as Record<string, unknown>
  const target = nativeConversationTarget(record.target)
  if (prepare) {
    if (!isNativeTextReferencePath(record.path)) throw new Error('Invalid native text reference path')
    return { target, path: record.path } as NativeTextReferenceParameters[M]
  }
  if (preview) {
    if (!isNativeTextReferenceId(record.id)) throw new Error('Invalid native text reference ID')
    return { target, id: record.id } as NativeTextReferenceParameters[M]
  }
  return { target, ids: validateNativeTextReferenceIds(record.ids) } as NativeTextReferenceParameters[M]
}
