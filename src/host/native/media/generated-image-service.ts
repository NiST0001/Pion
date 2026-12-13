import { nativeConversationTarget as target, sameScope, sameTarget, type NativeConversationTarget } from '../../../shared/desktop-protocol/native-conversation'
import { validateNativeGeneratedImageParams } from '../../../shared/desktop-protocol/native-generated-images'
import type { NativeBoundGeneratedImageMetadata, NativeGeneratedImageMetadata, NativeGeneratedImagePreview } from '../../../shared/native-generated-images'
import { NativeGeneratedImageStore, type NativeGeneratedImageBindingProof, type NativeGeneratedImageClaimer } from './generated-images'

export type NativeGeneratedImageScope = Pick<NativeConversationTarget, 'cwd' | 'sessionPath' | 'sessionId'>
export interface NativeGeneratedImageServicePorts {
  owner: { assertCurrent(): void }
  captureClaim(target: NativeConversationTarget, ownerGuard: () => void): NativeGeneratedImageClaimer | null
  selectedTarget(): NativeConversationTarget | null
  canonicalTarget(target: NativeConversationTarget): NativeConversationTarget
  assertSelected(target: NativeConversationTarget): () => void
  publish(channel: 'pion:native-generated-image', payload: { target: NativeConversationTarget; metadata: NativeGeneratedImageMetadata }): void | Promise<void>
}
function fail(): never { throw new Error('Native generated image source rejected') }
const uuid = (value: unknown): value is string => typeof value === 'string'
  && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i.test(value)
function metadata(value: NativeGeneratedImageMetadata): NativeGeneratedImageMetadata {
  if (Object.getPrototypeOf(value) !== Object.prototype || !uuid(value.id)
    || !Number.isSafeInteger(value.width) || value.width < 1 || value.width > 4096
    || !Number.isSafeInteger(value.height) || value.height < 1 || value.height > 4096
    || value.width * value.height > 16_000_000 || !Number.isSafeInteger(value.byteLength)
    || value.byteLength < 1 || value.byteLength > 16 * 1024 * 1024 || value.resolvedModel !== null
    || !['gpt-image-2', 'gpt-image-2.5-flare', 'gpt-image-2.5-sunburst'].includes(value.requestedModel)) fail()
  return { id: value.id, width: value.width, height: value.height, byteLength: value.byteLength,
    requestedModel: value.requestedModel, resolvedModel: null }
}

/** Connection-private adapter. Only the real FD3 observer invokes retain; peer
 * requests never carry a source receipt, bytes, path or a source-selection epoch.
 * Capturing the claim uses owner authority alone so background output retains its
 * actual scope. Selection authority is acquired separately for each UI operation.
 */
export function createNativeGeneratedImageService(ports: NativeGeneratedImageServicePorts) {
  let retired = false
  let closing: Promise<void> | undefined
  const claims = new WeakMap<object, NativeGeneratedImageClaimer>()
  const scopes = new Map<string, NativeGeneratedImageScope>()
  const pending = new Set<Promise<unknown>>()
  const owner = (): void => { ports.owner.assertCurrent(); if (retired) fail() }
  const store = new NativeGeneratedImageStore(ports.owner, receipt => {
    const claim = claims.get(receipt)
    claims.delete(receipt)
    return claim?.(receipt)
  })
  const track = <T>(operation: Promise<T>): Promise<T> => {
    pending.add(operation)
    void operation.then(() => pending.delete(operation), () => pending.delete(operation))
    return operation
  }
  const selection = (intent: NativeConversationTarget) => {
    owner()
    const selectedGuard = ports.assertSelected(intent)
    const scope = target(ports.canonicalTarget(intent))
    const guard = () => {
      owner(); selectedGuard()
      const active = ports.selectedTarget()
      if (!active || !sameTarget(active, scope) || !sameTarget(target(ports.canonicalTarget(intent)), scope)) fail()
    }
    guard()
    return { scope, guard }
  }
  const image = (params: { target: NativeConversationTarget; id: string }) => {
    const selected = selection(params.target)
    const scope = scopes.get(params.id)
    if (!scope || !sameScope(scope, selected.scope)) fail()
    metadata(store.describe(ports.owner, params.id, selected.guard))
    return selected
  }
  function list(input: unknown) {
    const params = validateNativeGeneratedImageParams('generated.list', input)
    if (params.binding) fail()
    const { scope, guard } = selection(params.target)
    const images: NativeGeneratedImageMetadata[] = []
    for (const [id, retainedScope] of scopes) {
      if (!sameScope(scope, retainedScope)) continue
      guard()
      try { images.push(metadata(store.describe(ports.owner, id, guard))) }
      catch { guard() } // A retired private source is absent; other sources remain readable.
    }
    guard()
    return { target: params.target, images }
  }
  function projectPreview(params: { target: NativeConversationTarget; id: string }, result: NativeGeneratedImagePreview) {
    const thumbnail = result.thumbnail
    return { target: params.target, id: params.id, thumbnail: { ...thumbnail } }
  }
  function preview(input: unknown) {
    const params = validateNativeGeneratedImageParams('generated.preview', input)
    if (params.binding) fail()
    const { guard } = image(params)
    return track(store.preview(ports.owner, params.id, guard).then(result => {
      guard()
      return projectPreview(params, result)
    }))
  }
  function listBound(input: unknown, beforePublish: () => Promise<void>) {
    const params = validateNativeGeneratedImageParams('generated.list', input)
    const binding = params.binding ?? fail()
    const { scope, guard } = selection(params.target)
    return track(Promise.resolve().then(async () => {
      guard()
      await beforePublish()
      guard()
      let match: { id: string; proof: NativeGeneratedImageBindingProof } | undefined
      for (const [id, retainedScope] of scopes) {
        if (!sameScope(scope, retainedScope)) continue
        let proof: NativeGeneratedImageBindingProof | null
        try { proof = await store.verifyBinding(ports.owner, id, scope, binding, guard) }
        catch { guard(); continue }
        if (!proof) continue
        if (match) fail() // Ambiguous retention: no candidate may claim this row.
        match = { id, proof }
      }
      guard()
      const images: NativeBoundGeneratedImageMetadata[] = []
      if (match) {
        match.proof.assertCurrent()
        images.push({ ...metadata(store.describe(ports.owner, match.id, guard)), binding: match.proof.binding })
      }
      match?.proof.assertCurrent()
      return { target: params.target, images }
    }))
  }
  function previewBound(input: unknown, beforePublish: () => Promise<void>) {
    const params = validateNativeGeneratedImageParams('generated.preview', input)
    const binding = params.binding ?? fail()
    const { scope, guard } = image(params)
    return track(Promise.resolve().then(async () => {
      guard()
      const verify = async () => {
        try { return await store.verifyBinding(ports.owner, params.id, scope, binding, guard) ?? fail() }
        catch { return fail() }
      }
      const before = await verify()
      before.assertCurrent()
      const result = await store.preview(ports.owner, params.id, before.assertCurrent)
      // Keep the last writer await ahead of the final current-branch read.
      await beforePublish()
      before.assertCurrent()
      const after = await verify()
      if (before.binding.assistantEntryId !== after.binding.assistantEntryId) fail()
      const value = projectPreview(params, result)
      before.assertCurrent(); after.assertCurrent()
      return value
    }))
  }
  function selectReference(input: unknown) {
    const params = validateNativeGeneratedImageParams('generated.reference', input)
    const { guard } = image(params)
    const reference = store.selectReference(ports.owner, params.id, guard)
    guard()
    return { target: params.target, id: reference.id, path: reference.path, mimeType: reference.mimeType }
  }
  function retain(receipt: object, actualScope: NativeGeneratedImageScope): Promise<void> {
    // This scope is supplied exclusively by the actual FD3 owner. Revision 1 is
    // a local lookup correlation, never a peer selection credential.
    owner()
    const scope = target({ cwd: actualScope.cwd, sessionPath: actualScope.sessionPath,
      sessionId: actualScope.sessionId, selectionRevision: 1 })
    const claim = ports.captureClaim(scope, owner)
    if (!claim || !receipt || typeof receipt !== 'object' || claims.has(receipt)) fail()
    claims.set(receipt, claim)
    let retained: NativeGeneratedImageMetadata
    try { retained = store.retain(ports.owner, receipt, owner) }
    finally { claims.delete(receipt) }
    scopes.set(retained.id, { cwd: scope.cwd, sessionPath: scope.sessionPath, sessionId: scope.sessionId })
    // Retention has succeeded. A failed/stale UI projection preserves the saved
    // file, original usage and private retained entry; it never requests retry.
    return track(Promise.resolve().then(async () => {
      try {
        const active = ports.selectedTarget()
        if (!active || !sameScope(active, scope)) return
        const intent = target(active)
        const { guard } = selection(intent)
        const projected = metadata(store.describe(ports.owner, retained.id, guard))
        const payload = { target: intent, metadata: projected }
        guard()
        await ports.publish('pion:native-generated-image', payload)
      } catch { /* Explicit metadata refresh can recover a retained source. */ }
    }))
  }
  function retire(): void { retired = true; store.retire() }
  function shutdown(): Promise<void> {
    if (!closing) {
      retire()
      closing = (async () => {
        await Promise.allSettled([...pending])
        await store.shutdown()
        scopes.clear()
      })()
    }
    return closing
  }
  return { retain, list, listBound, preview, previewBound, selectReference, retire, shutdown }
}
