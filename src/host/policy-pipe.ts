import { Socket } from 'node:net'
import { createHash } from 'node:crypto'
import { assertGeneratedPngData } from '../main/agent/png-validation'
import { isCodexImageRequestModel, isCodexImageRequestQuality, isCodexImageRequestSize, validateImageReferencePaths } from '../shared/image-generation'
import { resolve } from 'node:path'
import type { Duplex } from 'node:stream'
import { TextDecoder } from 'node:util'
import type { ToolPermissionStore } from '../main/tool-permissions'
import type { ToolPermissionCategory } from '../shared/types'
import { CREATION_TOOL_NAME, CREATION_TOOL_OPERATIONS } from '../shared/capabilities'
import type { CreationCommand } from '../shared/creation'
import { validateQuestionSettings, type QuestionSettings } from '../shared/question-settings'
import { parseDesktopDocument } from '../shared/desktop-protocol/handshake'
import {
  GENERATED_IMAGE_CHUNK_BYTES as IMAGE_CHUNK,
  parseNativeGeneratedImageAppendProof, parseNativeTaskRuntimeSnapshot, parseNativeModeRuntimeFact, type NativeModeRuntimeFact,
  type NativeGeneratedImageAppendProof, type NativeGeneratedImageTransfer, type NativeTaskRuntimeSnapshot,
  type PermissionRuntimeChannel, type PolicyExecutionRequest
} from '../shared/desktop-protocol/policy-runtime'
import { encodeFrame, FrameDecoder } from './frame-codec'

const LIMIT = 1024 * 1024
const categories = new Set(['read', 'write', 'shell', 'network', 'external'])
function record(value: unknown): Record<string, any> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('Invalid policy frame')
  return value as Record<string, any>
}
function exact(value: Record<string, any>, keys: string[]): void {
  if (Object.keys(value).length !== keys.length || keys.some(key => !Object.hasOwn(value, key))) throw new Error('Invalid policy schema')
}
function bounded(value: unknown): value is string {
  return typeof value === 'string' && value.length > 0 && !value.includes('\0')
}
function transport(stream: Duplex, receive: (value: Record<string, any>) => void, broken: () => void,
  numericReply?: (id: number) => boolean) {
  const decoder = new FrameDecoder(LIMIT)
  const fragments: Uint8Array[] = []
  const utf8 = new TextDecoder('utf-8', { fatal: true })
  let failed = false
  let tail = Promise.resolve()
  const fail = () => { if (!failed) { failed = true; broken(); stream.destroy() } }
  stream.on('error', fail); stream.on('close', fail); stream.on('end', fail)
  stream.on('data', (chunk: Buffer) => {
    try {
      if (failed) throw new Error('Policy pipe closed')
      let offset = 0
      while (offset < chunk.length) {
        const part = decoder.read(chunk.subarray(offset)); offset += part.bytesRead
        if (part.frame) {
          // Writes are serialized per logical message. A leading NUL (never
          // present in JSON) marks a non-final binary fragment, including
          // splits within a UTF-8 character. Normal frames stay unchanged.
          if (part.frame[0] === 0 && part.frame.length === LIMIT) {
            fragments.push(part.frame.subarray(1))
            continue
          }
          const body = fragments.length ? Buffer.concat([...fragments, part.frame]) : part.frame
          fragments.length = 0
          const parsed = parseDesktopDocument(utf8.decode(body), value => {
            const envelope = record(value)
            if (envelope.kind === 'request' && envelope.method === 'creation.request') {
              return { number: (path, n) => path[0] === 'params' && path[1] === 'args' ? Number.isFinite(n) : undefined }
            }
            if (envelope.kind === 'response' && numericReply?.(envelope.id)) {
              return { number: (path, n) => path[0] === 'value' ? Number.isFinite(n) : undefined }
            }
          })
          if (!parsed.ok) throw new Error('Invalid policy JSON')
          receive(record(parsed.value))
        }
      }
    } catch { fail() }
  })
  return {
    fail,
    write(value: unknown, onWritten?: () => void): Promise<void> {
      if (failed) return Promise.reject(new Error('Policy pipe closed'))
      let body: Buffer
      try { body = Buffer.from(JSON.stringify(value)) }
      catch (error) { return Promise.reject(error) }
      const writeFrame = (payload: Uint8Array, final: boolean) => new Promise<void>((done, reject) => {
        if (failed) { reject(new Error('Policy pipe closed')); return }
        stream.write(encodeFrame(payload, LIMIT), error => {
          if (error || failed) { reject(error ?? new Error('Policy pipe closed')); return }
          try { if (final) onWritten?.(); done() } catch (cause) { reject(cause) }
        })
      })
      tail = tail.then(async () => {
        let offset = 0
        while (body.length - offset > LIMIT) {
          const fragment = Buffer.allocUnsafe(LIMIT)
          fragment[0] = 0
          offset += body.copy(fragment, 1, offset, offset + LIMIT - 1)
          await writeFrame(fragment, false)
        }
        await writeFrame(body.subarray(offset), true)
      })
      void tail.catch(fail)
      return tail
    },
    drain: () => tail
  }
}

export interface DesktopRuntimeRequest {
  name: import('../shared/slash-commands').PiRuntimeCommand | 'session-leaf' | 'image-on-branch'
    | 'fork-points' | 'rewind-entry' | 'rewind-mode' | 'task-edit'
  task?: import('../shared/desktop-protocol/native-p4-tasks').TaskEdit
  binding?: import('../shared/native-generated-images').NativeGeneratedImageBinding
  argument: string
  sessionId: string
  sessionPath: string
  leafId: string | null
}
type DesktopHandler = (request: DesktopRuntimeRequest) => Promise<string>

/** Authority is the actual fourth inherited pipe and its captured backend, not a JSON nonce. */
export function attachPolicyOwnerPipe(stream: Duplex, options: {
  cwd: string; store: ToolPermissionStore; assertCurrent(): void; questions(): Promise<QuestionSettings>
  bot?: import('../shared/bots').BotChannel
  creation?: { enabled(): boolean; call(command: CreationCommand): Promise<unknown> }
  authorize?(request: PolicyExecutionRequest, assertPipe: () => void): Promise<() => void>
  onRetire?(): void
  /** Captures original client/backend/run/epoch before any bytes are admitted. */
  generatedImageConsumer?(header: NativeGeneratedImageTransfer): ((bytes: Uint8Array, transferId: number) => Promise<void>) & { assertCurrent?(): void }
  /** Verifies the append against the original Bridge capture, after byte commit. */
  generatedImageBind?(proof: NativeGeneratedImageAppendProof): void
}) {
  const { generatedImageConsumer, generatedImageBind } = options
  let retired = false, exited = false, hello = false, lastId = 0
  let processClose: Promise<void> | undefined
  // Retain original acknowledged call identities for this pipe.
  const acknowledgedImages = new Map<number, {
    runtimeId: string; toolCallId: string; acknowledgedAfterRequestId: number
  }>()
  let nativeMode: NativeModeRuntimeFact | undefined
  let nativeTasks: NativeTaskRuntimeSnapshot | undefined
  let nativeTaskRuntime: string | undefined
  let nativeTaskRevision = 0
  // Reverse requests have their own IDs, separate from runtime permission calls.
  let desktopId = 0
  const desktop = new Map<number, { resolve(text: string): void; reject(error: Error): void }>()
  const retire = () => {
    if (retired) return
    retired = true
    for (const flight of desktop.values()) flight.reject(new Error('Desktop runtime retired'))
    desktop.clear()
    nativeTasks = undefined
    nativeMode = undefined
    acknowledgedImages.clear()
    options.onRetire?.()
  }
  // A disconnected partial transaction stays held until verified process exit.
  type ImageTransfer = { id: number; header: NativeGeneratedImageTransfer; bytes: Buffer; offset: number; sequence: number;
    committing: boolean; consume: ReturnType<NonNullable<typeof generatedImageConsumer>> }
  let image: ImageTransfer | undefined
  const imageCalls = new Set<string>()
  let imageSerial = 0, imageRequestInFlight = false
  const leases = new Map<string, { release(): void; creationCall?: string }>()
  const pending = new Set<Promise<unknown>>()
  let readyResolve!: () => void, readyReject!: (error: Error) => void
  const ready = new Promise<void>((yes, no) => { readyResolve = yes; readyReject = no })
  void ready.catch(() => {})
  const assertCurrent = () => {
    if (retired || exited) throw new Error('Policy owner retired')
    options.assertCurrent()
  }
  const io = transport(stream, message => {
    if (!hello) {
      exact(message, ['kind', 'version'])
      if (message.kind !== 'policy-hello' || message.version !== 1) throw new Error('Policy version')
      assertCurrent(); hello = true
      void io.write({ kind: 'policy-ready', version: 1, ...(generatedImageConsumer ? { generatedImages: true } : {}) }).then(readyResolve, readyReject)
      return
    }
    if (message.kind === 'desktop-result') {
      const flight = desktop.get(message.id)
      if (!flight) return
      desktop.delete(message.id)
      if (typeof message.text === 'string') flight.resolve(message.text)
      else flight.reject(new Error('Desktop command failed'))
      return
    }
    exact(message, ['kind', 'id', 'method', 'params'])
    if (message.kind !== 'request' || !Number.isSafeInteger(message.id) || message.id <= lastId) throw new Error('Policy identity')
    lastId = message.id
    const isImageRequest = typeof message.method === 'string' && message.method.startsWith('generatedImage.')
    if (isImageRequest) {
      if (imageRequestInFlight) throw new Error('Concurrent generated image transaction')
      imageRequestInFlight = true
    }
    let commitAttempt: ImageTransfer | undefined
    const operation = Promise.resolve().then(async () => {
      if (message.method === 'execution.end') {
        const p = record(message.params); exact(p, ['leaseId'])
        if (!bounded(p.leaseId) || !leases.has(p.leaseId)) throw new Error('Unknown execution receipt')
        leases.get(p.leaseId)!.release(); leases.delete(p.leaseId)
        return null
      }
      assertCurrent()
      if (message.method === 'generatedImage.begin') {
        if (!generatedImageConsumer || image) throw new Error('Generated image lane unavailable')
        const p = record(message.params); exact(p, ['runtimeId', 'toolCallId', 'cwd', 'sha256', 'chunks', 'details'])
        const d = record(p.details)
        exact(d, ['version', 'provider', 'requestedModel', 'resolvedModel', 'path', 'mimeType', 'byteLength', 'width', 'height', 'previewAvailable', 'operation', 'requestedSize', 'requestedQuality', 'referenceCount'])
        if (!bounded(p.runtimeId) || !bounded(p.toolCallId) || !bounded(p.cwd) || resolve(p.cwd) !== resolve(options.cwd)
          || typeof p.sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(p.sha256)
          || d.version !== 2 || d.provider !== 'openai-codex' || d.resolvedModel !== null || d.mimeType !== 'image/png'
          || !isCodexImageRequestModel(d.requestedModel) || !isCodexImageRequestSize(d.requestedSize) || !isCodexImageRequestQuality(d.requestedQuality)
          || !Number.isSafeInteger(d.byteLength) || d.byteLength < 1
          || !Number.isSafeInteger(d.width) || !Number.isSafeInteger(d.height) || d.width < 1 || d.height < 1
          || d.width > 4096 || d.height > 4096 || d.width * d.height > 16_000_000
          || typeof d.previewAvailable !== 'boolean' || !['generate', 'edit'].includes(d.operation)
          || !Number.isSafeInteger(d.referenceCount) || d.referenceCount < 0 || d.referenceCount > 5
          || (d.operation === 'generate') !== (d.referenceCount === 0)
          || p.chunks !== Math.ceil(d.byteLength / IMAGE_CHUNK)) throw new Error('Invalid generated image transfer')
        validateImageReferencePaths([d.path])
        if (!/\.png$/i.test(d.path)) throw new Error('Invalid generated image format')
        const callKey = JSON.stringify([p.runtimeId, p.toolCallId])
        if (imageCalls.has(callKey)) throw new Error('Generated image call already admitted')
        const header = structuredClone(p) as NativeGeneratedImageTransfer
        const consume = generatedImageConsumer(header)
        consume.assertCurrent?.()
        imageCalls.add(callKey)
        image = { id: ++imageSerial, header, consume, bytes: Buffer.alloc(d.byteLength), offset: 0, sequence: 0, committing: false }
        return { transferId: image.id }
      }
      if (message.method === 'generatedImage.chunk') {
        const p = record(message.params); exact(p, ['transferId', 'sequence', 'data'])
        if (!image || image.committing || p.transferId !== image.id || p.sequence !== image.sequence || typeof p.data !== 'string'
          || p.data.length > IMAGE_CHUNK * 4 / 3 || !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(p.data)) throw new Error('Invalid generated image chunk')
        image.consume.assertCurrent?.()
        const part = Buffer.from(p.data, 'base64')
        if (part.toString('base64') !== p.data || part.length !== Math.min(IMAGE_CHUNK, image.bytes.length - image.offset)
          || !part.length || image.sequence >= image.header.chunks) throw new Error('Generated image chunk budget')
        part.copy(image.bytes, image.offset); image.offset += part.length; image.sequence++
        return null
      }
      if (message.method === 'generatedImage.commit') {
        const p = record(message.params); exact(p, ['transferId'])
        const transfer = image
        if (!transfer || transfer.committing || p.transferId !== transfer.id || transfer.offset !== transfer.bytes.length || transfer.sequence !== transfer.header.chunks
          || createHash('sha256').update(transfer.bytes).digest('hex') !== transfer.header.sha256) throw new Error('Incomplete generated image')
        transfer.consume.assertCurrent?.()
        transfer.committing = true
        commitAttempt = transfer
        assertGeneratedPngData(transfer.bytes, { width: transfer.header.details.width, height: transfer.header.details.height })
        await transfer.consume(transfer.bytes, transfer.id)
        assertCurrent()
        // Cleared only after the response callback below positively drains.
        return null
      }
      if (message.method === 'generatedImage.bind') {
        const proof = parseNativeGeneratedImageAppendProof(message.params)
        const receipt = acknowledgedImages.get(proof.transferId)
        if (!generatedImageBind || !receipt || message.id <= receipt.acknowledgedAfterRequestId
          || receipt.runtimeId !== proof.runtimeId || receipt.toolCallId !== proof.toolCallId) {
          throw new Error('Generated image has no matching acknowledged transfer')
        }
        // Consume before dispatch, including on an explicit Bridge rejection.
        acknowledgedImages.delete(proof.transferId)
        generatedImageBind(proof)
        return null
      }
      if (message.method === 'bot.request' && options.bot) return options.bot(message.params)
      if (message.method === 'creation.enabled') return options.creation?.enabled() ?? false
      if (message.method === 'creation.request') {
        const p = record(message.params); exact(p, ['toolCallId', 'op', 'args'])
        const args = record(p.args)
        if (!options.creation?.enabled() || nativeMode?.mode === 'plan' || !CREATION_TOOL_OPERATIONS.includes(p.op)
          || ['source', 'actor', 'cwd', 'sessionPath', 'sessionId', 'botId'].some(key => Object.hasOwn(args, key))) {
          throw new Error('Creation operation unavailable')
        }
        // Only an admitted SDK execute on this pipe may consume its own call.
        const lease = [...leases.values()].find(entry => entry.creationCall === p.toolCallId)
        if (!lease?.creationCall) throw new Error('Creation execution unavailable')
        delete lease.creationCall
        const result = await options.creation.call({ op: p.op, args })
        assertCurrent()
        return result
      }
      if (message.method === 'nativeMode.publish') {
        if (message.params === null) { nativeMode = undefined; return null }
        const fact = parseNativeModeRuntimeFact(message.params)
        if (resolve(fact.cwd) !== resolve(options.cwd)
          || (nativeMode && (nativeMode.runtimeId !== fact.runtimeId || fact.revision <= nativeMode.revision))) throw new Error('Native mode source retired')
        nativeMode = fact
        return null
      }
      if (message.method === 'nativeTasks.publish') {
        // This captured connection is the software owner boundary. Runtime IDs
        // correlate replacement; peer strings alone never select another pipe.
        if (message.params === null) {
          nativeTasks = undefined; nativeTaskRuntime = undefined; nativeTaskRevision = 0
          return null
        }
        const snapshot = parseNativeTaskRuntimeSnapshot(message.params)
        if (resolve(snapshot.cwd) !== resolve(options.cwd)
          || (nativeTaskRuntime !== undefined && snapshot.runtimeId !== nativeTaskRuntime)
          || snapshot.revision <= nativeTaskRevision) throw new Error('Native task source retired')
        nativeTaskRuntime = snapshot.runtimeId; nativeTaskRevision = snapshot.revision
        nativeTasks = snapshot
        return null
      }
      if (message.method === 'questions.get') {
        if (message.params !== null) throw new Error('Invalid question read')
        const settings = validateQuestionSettings(await options.questions())
        assertCurrent(); return settings
      }
      if (message.method !== 'execution.begin') throw new Error('Unknown policy operation')
      const p = record(message.params); exact(p, ['toolCallId', 'toolName', 'cwd', 'categories', ...(Object.hasOwn(p, 'permission') ? ['permission'] : [])])
      if (!bounded(p.toolCallId) || !bounded(p.toolName) || !bounded(p.cwd) || resolve(p.cwd) !== resolve(options.cwd)
        || !Array.isArray(p.categories) || new Set(p.categories).size !== p.categories.length
        || p.categories.some((category: unknown) => !categories.has(category as string))) throw new Error('Invalid execution scope')
      if (p.permission !== undefined) {
        const meta = record(p.permission)
        exact(meta, ['toolName', 'category', 'policyCategories', 'summary', 'detail', 'risks', 'canRemember', ...(Object.hasOwn(meta, 'subagent') ? ['subagent'] : [])])
        if (meta.toolName !== p.toolName || !categories.has(meta.category) || !Array.isArray(meta.policyCategories)
          || meta.policyCategories.length !== p.categories.length || meta.policyCategories.some((category: unknown) => !p.categories.includes(category))
          || !bounded(meta.summary) || !bounded(meta.detail)
          || typeof meta.canRemember !== 'boolean' || (meta.subagent !== undefined && typeof meta.subagent !== 'boolean')
          || !Array.isArray(meta.risks) || meta.risks.some((risk: unknown) => !['outside-workspace', 'sensitive-path', 'destructive-command'].includes(risk as string))) throw new Error('Invalid permission receipt')
      }
      if (p.toolName === CREATION_TOOL_NAME && (!options.creation?.enabled() || nativeMode?.mode === 'plan')) {
        throw new Error('Creation tool unavailable')
      }
      if (!options.authorize) throw new Error('Policy authorization port unavailable')
      const authorization = await options.authorize(p as unknown as PolicyExecutionRequest, assertCurrent)
      const lease = await options.store.beginExecution(options.cwd, p.categories as ToolPermissionCategory[], () => { assertCurrent(); authorization() })
      // Never release a possibly delivered admission on disconnect. Actual SDK
      // execute end, or its verified process exit, owns release.
      leases.set(lease.leaseId, p.toolName === CREATION_TOOL_NAME ? { ...lease, creationCall: p.toolCallId } : lease)
      return { leaseId: lease.leaseId }
    })
    // Keep the slot through the actual response write callback, including failure.
    // Waiting on the already-settled operation here would spin while a write stalls.
    const response = operation.then(
      value => {
        if (isImageRequest) imageRequestInFlight = false
        return io.write({ kind: 'response', id: message.id, ok: true, value }, () => {
          if (commitAttempt && image === commitAttempt) {
            const { id, header: { runtimeId, toolCallId }, bytes } = commitAttempt
            bytes.fill(0); image = undefined
            // A request received before this write completed cannot bind, even
            // if its queued operation happens to run after the callback.
            if (!retired && generatedImageBind) acknowledgedImages.set(id, { runtimeId, toolCallId, acknowledgedAfterRequestId: lastId })
          }
        })
      },
      () => {
        if (isImageRequest) imageRequestInFlight = false
        return io.write({ kind: 'response', id: message.id, ok: false }, () => {
          // Explicit refusal after commit is a positive software receipt. The file
          // and provider usage already succeeded; no retry or new Images request.
          if (commitAttempt && image === commitAttempt) { commitAttempt.bytes.fill(0); image = undefined }
        })
      }
    ).catch(() => {})
    pending.add(response)
    void response.then(() => pending.delete(response))
  }, () => { retire(); readyReject(new Error('Policy pipe disconnected')) })
  return {
    ready,
    retire,
    async runDesktop(request: DesktopRuntimeRequest): Promise<string> {
      assertCurrent()
      const id = ++desktopId
      const result = new Promise<string>((resolve, reject) => desktop.set(id, { resolve, reject }))
      void io.write({ kind: 'desktop', id, request }).catch(error => {
        desktop.get(id)?.reject(error)
        desktop.delete(id)
      })
      return result
    },
    readNativeMode(): NativeModeRuntimeFact | undefined {
      try { assertCurrent() } catch { return undefined }
      return nativeMode ? { ...nativeMode } : undefined
    },
    readNativeTasks(): NativeTaskRuntimeSnapshot | undefined {
      try { assertCurrent() } catch { return undefined }
      return nativeTasks ? structuredClone(nativeTasks) : undefined
    },
    /** Call only with captured child exit and all inherited stdio closed. */
    confirmProcessExit(): Promise<void> {
      return processClose ??= Promise.resolve().then(async () => {
        retire(); exited = true
        while (pending.size) await Promise.allSettled([...pending])
        for (const lease of leases.values()) lease.release()
        leases.clear()
        image?.bytes.fill(0); image = undefined
        stream.destroy()
      })
    }
  }
}

export function connectPermissionRuntimeChannel(stream: Duplex, runDesktop?: DesktopHandler): { channel: PermissionRuntimeChannel; ready: Promise<void> } {
  let retired = false, id = 0, connected = false, generatedImages = false
  const desktopWork = new Set<Promise<void>>()
  let imagePending = false
  const pending = new Map<number, { method: string; resolve(value: any): void; reject(error: Error): void }>()
  let yes!: () => void, no!: (error: Error) => void
  const ready = new Promise<void>((resolveReady, rejectReady) => { yes = resolveReady; no = rejectReady })
  void ready.catch(() => {})
  const io = transport(stream, message => {
    if (!connected) {
      exact(message, ['kind', 'version', ...(Object.hasOwn(message, 'generatedImages') ? ['generatedImages'] : [])])
      if (message.generatedImages !== undefined && message.generatedImages !== true) throw new Error('Invalid image negotiation')
      generatedImages = message.generatedImages === true
      if (message.kind !== 'policy-ready' || message.version !== 1) throw new Error('Policy version')
      connected = true; yes(); return
    }
    if (message.kind === 'desktop' && runDesktop) {
      const reply = { kind: 'desktop-result', id: message.id }
      if (retired) return
      const work = runDesktop(message.request).then(text => io.write({ ...reply, text }), () => io.write(reply)).catch(() => {})
      desktopWork.add(work)
      void work.then(() => desktopWork.delete(work))
      return
    }
    if (message.ok === true) exact(message, ['kind', 'id', 'ok', 'value'])
    else exact(message, ['kind', 'id', 'ok'])
    if (message.kind !== 'response' || typeof message.ok !== 'boolean' || !Number.isSafeInteger(message.id)) throw new Error('Policy reply')
    const request = pending.get(message.id)
    if (!request) throw new Error('Unknown policy reply')
    pending.delete(message.id)
    if (message.ok) request.resolve(message.value)
    else request.reject(new Error('Policy owner denied operation'))
  }, () => {
    retired = true; const error = new Error('Policy pipe disconnected')
    no(error)
    for (const request of pending.values()) request.reject(error)
    pending.clear()
  }, id => {
    // Bot recall distances and SDK usage costs can be fractional.
    const method = pending.get(id)?.method
    return method === 'creation.request' || method === 'bot.request'
  })
  void io.write({ kind: 'policy-hello', version: 1 }).catch(no)
  const request = async (method: string, params: unknown, ending = false): Promise<any> => {
    await ready
    if ((retired && !ending) || id === Number.MAX_SAFE_INTEGER) throw new Error('Policy channel unavailable')
    const requestId = ++id
    const result = new Promise<any>((resolveRequest, rejectRequest) => pending.set(requestId, { method, resolve: resolveRequest, reject: rejectRequest }))
    void io.write({ kind: 'request', id: requestId, method, params }).catch(error => {
      pending.get(requestId)?.reject(error); pending.delete(requestId)
    })
    return result
  }
  return { ready, channel: {
    get generatedImagesEnabled() { return generatedImages },
    async publishGeneratedImage(header, bytes) {
      if (!generatedImages || imagePending) throw new Error('Generated image channel unavailable')
      imagePending = true
      try {
        const reply = record(await request('generatedImage.begin', header)); exact(reply, ['transferId'])
        const transferId: unknown = reply.transferId
        if (typeof transferId !== 'number' || !Number.isSafeInteger(transferId) || transferId < 1) { io.fail(); throw new Error('Invalid generated image admission') }
        for (let offset = 0, sequence = 0; offset < bytes.byteLength; offset += IMAGE_CHUNK, sequence++) {
          const ack = await request('generatedImage.chunk', { transferId, sequence,
            data: Buffer.from(bytes.subarray(offset, offset + IMAGE_CHUNK)).toString('base64') })
          if (ack !== null) { io.fail(); throw new Error('Invalid generated image chunk ACK') }
        }
        const ack = await request('generatedImage.commit', { transferId })
        if (ack !== null) { io.fail(); throw new Error('Invalid generated image commit ACK') }
        return transferId
      } finally { imagePending = false }
    },
    async bindGeneratedImage(proof) {
      if (!generatedImages || imagePending) throw new Error('Generated image channel unavailable')
      const params = parseNativeGeneratedImageAppendProof(proof)
      imagePending = true
      try {
        const ack = await request('generatedImage.bind', params)
        if (ack !== null) { io.fail(); throw new Error('Invalid generated image bind ACK') }
      } finally { imagePending = false }
    },
    async beginExecution(input: PolicyExecutionRequest) {
      const reply = await request('execution.begin', input)
      try {
        const value = record(reply); exact(value, ['leaseId'])
        if (!bounded(value.leaseId)) throw new Error('Invalid execution admission')
        return { leaseId: value.leaseId }
      } catch (error) { io.fail(); throw error }
    },
    async endExecution(leaseId) {
      const reply = await request('execution.end', { leaseId }, true)
      if (reply !== null) { io.fail(); throw new Error('Invalid execution completion') }
    },
    async getQuestionSettings() {
      const reply = await request('questions.get', null)
      try { return validateQuestionSettings(reply) } catch (error) { io.fail(); throw error }
    },
    bot: operation => request('bot.request', operation),
    creation: {
      enabled: () => request('creation.enabled', null),
      call: (toolCallId, { op, args }) => request('creation.request', { toolCallId, op, args })
    },
    async publishNativeMode(fact) {
      const reply = await request('nativeMode.publish', fact)
      if (reply !== null) throw new Error('Invalid native mode acknowledgement')
    },
    async publishNativeTasks(snapshot) {
      const reply = await request('nativeTasks.publish', snapshot)
      if (reply !== null) throw new Error('Invalid native task acknowledgement')
    },
    retire() { retired = true },
    async shutdown() { retired = true; await Promise.allSettled(desktopWork); await io.drain(); stream.end() }
  } }
}

export async function openPermissionRuntimeChannel(runDesktop?: DesktopHandler) {
  const connection = connectPermissionRuntimeChannel(new Socket({ fd: 3, readable: true, writable: true }), runDesktop)
  await connection.ready
  return connection.channel
}
