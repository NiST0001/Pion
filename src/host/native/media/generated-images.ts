import { Buffer } from 'node:buffer'
import { randomUUID } from 'node:crypto'
import { isAbsolute, resolve, relative, sep } from 'node:path'
import { validateImageReferencePaths, type GeneratedImageDetails } from '../../../shared/image-generation'
import {
  NATIVE_GENERATED_IMAGE_LIMITS as L, type NativeGeneratedImageMetadata,
  type NativeGeneratedImagePreview, type NativeGeneratedImageReference, type NativeGeneratedImageBinding
} from '../../../shared/native-generated-images'
import type { NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { parseNativeGeneratedImageBinding } from '../../../shared/desktop-protocol/native-generated-images'
import { snapshotGeneratedPngBytes } from '../../../main/agent/generated-image-bytes'
import { assertGeneratedPngData } from '../../../main/agent/png-validation'
import { decodeNativePreviewPng, encodeNativePreviewPng, scaleNativePreview } from './attachment-preview-codec'

/** Private owner/backend/client/run/generation provenance is captured by the
 * Bridge claimer. This object is never accepted from the wire or tool output. */
export interface NativeGeneratedImageSource {
  cwd: string
  bytes: Uint8Array
  details: GeneratedImageDetails
  assertCurrent(): void
  /** Only set by the bridge for a correlated builtin execution. */
  toolCallId?: string
  verifyBinding?: NativeGeneratedImageBindingVerifier
}

export interface NativeGeneratedImageBindingProof {
  binding: NativeGeneratedImageBinding
  /** Synchronous lease for publication and decode boundaries. */
  assertCurrent(): void
}
/** Read the owning SDK's current exact branch (or a verified exact snapshot).
 * Prove that this receipt's successful append matches the selector, including
 * the assistant row when provided. No path/text matching, backend creation,
 * or waiting for an unfinished tool to append. Return null if unavailable. */
export type NativeGeneratedImageBindingVerifier = (target: Readonly<NativeConversationTarget>,
  binding: Readonly<NativeGeneratedImageBinding>, assertCurrent: () => void) =>
  NativeGeneratedImageBindingProof | null | Promise<NativeGeneratedImageBindingProof | null>

export type NativeGeneratedImageClaimer = (receipt: object) => NativeGeneratedImageSource | undefined
interface Entry {
  source: Pick<NativeGeneratedImageSource, 'assertCurrent' | 'toolCallId' | 'verifyBinding'>
  details: GeneratedImageDetails
  bytes: Uint8Array
  metadata: NativeGeneratedImageMetadata
  path: string
  preview?: NativeGeneratedImagePreview
}

/** A private memory store. No filesystem reads, model/auth access or SDK calls.
 * Composition wires onGeneratedImage to retain and projects only its metadata. */
export class NativeGeneratedImageStore {
  private retired = false
  private entries = new Map<string, Entry>()
  private bytes = 0
  private pending = new Set<Promise<unknown>>()
  constructor(private readonly owner: object, private readonly claim: NativeGeneratedImageClaimer) {}
  private check(owner: object, guard: () => void): void {
    if (owner !== this.owner || this.retired) throw new Error('Generated image owner retired')
    guard()
    if (this.retired) throw new Error('Generated image owner retired')
  }
  retain(owner: object, receipt: object, guard: () => void): NativeGeneratedImageMetadata {
    this.check(owner, guard)
    // The source receipt is consumed even if validation or capacity then fails.
    const source = this.claim(receipt)
    if (!source) throw new Error('Generated image source unverified')
    source.assertCurrent()
    const bytes = snapshotGeneratedPngBytes(source.bytes)
    const details = { ...source.details }
    // Validate the cross-boundary snapshot independently of builtin provenance.
    assertGeneratedPngData(bytes, { width: details.width, height: details.height })
    if (details.provider !== 'openai-codex' || details.mimeType !== 'image/png'
      || details.byteLength !== bytes.byteLength || !isAbsolute(source.cwd)) throw new Error('Invalid generated image source')
    const [path] = validateImageReferencePaths([details.path])
    const canonical = relative(source.cwd, resolve(source.cwd, path))
    if (!canonical || canonical.startsWith(`..${sep}`) || canonical === '..' || isAbsolute(canonical)) throw new Error('Invalid generated image path')
    if (this.entries.size >= L.entries || this.bytes + bytes.byteLength > L.retainedBytes) throw new Error('Generated image retention budget exceeded')
    this.check(owner, guard)
    source.assertCurrent()
    const metadata: NativeGeneratedImageMetadata = { id: randomUUID(), width: details.width, height: details.height,
      byteLength: bytes.byteLength, requestedModel: details.requestedModel, resolvedModel: null }
    this.entries.set(metadata.id, { source: { assertCurrent: source.assertCurrent, toolCallId: source.toolCallId,
      verifyBinding: source.verifyBinding }, details, bytes, metadata, path })
    this.bytes += bytes.byteLength
    return { ...metadata }
  }
  private entry(owner: object, id: string, guard: () => void): Entry {
    this.check(owner, guard)
    const entry = this.entries.get(id)
    if (!entry) throw new Error('Generated image unavailable')
    entry.source.assertCurrent()
    return entry
  }
  /** Revalidate the privately captured source for metadata-only refreshes. */
  describe(owner: object, id: string, guard: () => void): NativeGeneratedImageMetadata {
    return { ...this.entry(owner, id, guard).metadata }
  }
  async verifyBinding(owner: object, id: string, target: NativeConversationTarget, binding: NativeGeneratedImageBinding,
    guard: () => void): Promise<NativeGeneratedImageBindingProof | null> {
    const entry = this.entry(owner, id, guard)
    const verify = entry.source.verifyBinding
    if (entry.source.toolCallId !== binding.toolCallId || !verify) return null
    const check = () => { if (this.entry(owner, id, guard) !== entry) throw new Error('Generated image source retired') }
    const proof = await verify(Object.freeze({ ...target }), Object.freeze({ ...binding }), check)
    check()
    if (!proof) return null
    const actual = parseNativeGeneratedImageBinding(proof.binding)
    if (actual.toolCallId !== binding.toolCallId || actual.resultEntryId !== binding.resultEntryId
      || (binding.assistantEntryId !== undefined && actual.assistantEntryId !== binding.assistantEntryId)) return null
    const assertCurrent = () => { check(); proof.assertCurrent() }
    assertCurrent()
    return { binding: actual, assertCurrent }
  }
  preview(owner: object, id: string, guard: () => void): Promise<NativeGeneratedImagePreview> {
    const entry = this.entry(owner, id, guard)
    if (entry.preview) return Promise.resolve({ id, thumbnail: { ...entry.preview.thumbnail } })
    if (this.pending.size) throw new Error('Generated image preview pending')
    const operation = Promise.resolve().then(async () => {
      this.entry(owner, id, guard)
      const raster = scaleNativePreview(await decodeNativePreviewPng(entry.bytes))
      this.entry(owner, id, guard)
      const encoded = await encodeNativePreviewPng(raster)
      const verified = await decodeNativePreviewPng(encoded, true)
      if (verified.width !== raster.width || verified.height !== raster.height || encoded.byteLength > 96 * 1024) throw new Error('Invalid generated preview')
      this.entry(owner, id, guard)
      const preview: NativeGeneratedImagePreview = { id, thumbnail: { mimeType: 'image/png', width: verified.width,
        height: verified.height, data: Buffer.from(encoded).toString('base64') } }
      entry.preview = preview
      return { id, thumbnail: { ...preview.thumbnail } }
    })
    this.pending.add(operation)
    void operation.then(() => this.pending.delete(operation), () => this.pending.delete(operation))
    return operation
  }
  /** Call only for the explicit Reference button. No automatic draft insertion. */
  selectReference(owner: object, id: string, guard: () => void): NativeGeneratedImageReference {
    const entry = this.entry(owner, id, guard)
    return { id, path: entry.path, mimeType: 'image/png' }
  }
  release(owner: object, id: string, guard: () => void): void {
    const entry = this.entry(owner, id, guard)
    if (this.pending.size) throw new Error('Generated image preview pending')
    this.entries.delete(id)
    this.bytes -= entry.bytes.byteLength
  }
  retire(): void { this.retired = true }
  async shutdown(): Promise<void> {
    this.retire()
    await Promise.allSettled([...this.pending])
    this.entries.clear()
    this.bytes = 0
  }
}
