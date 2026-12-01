import { fauxAssistantMessage, fauxProvider, fauxToolCall, InMemoryCredentialStore,
  type ClassifierModel, type ImageContent, type ImageModel, type ToolResultMessage, type UserMessage } from '@earendil-works/pi-ai'
import { ModelRuntime, SessionManager } from '@earendil-works/pi-coding-agent'
import { expect, it, vi } from 'vitest'
import { createLegacyDesktopHistoryBoundary } from '../../src/main/agent/legacy-desktop-history'
import { COMPUTER_USE_TAINT_ENTRY } from '../../src/shared/legacy-desktop-history'

const image: ImageContent = { type: 'image', mimeType: 'image/png', data: 'b3JkaW5hcnk=' }
const otherImage: ImageContent = { ...image, data: 'dW5rbm93bg==' }
const result: ToolResultMessage = { role: 'toolResult', toolName: 'mcp__art__render', toolCallId: 'render-1',
  content: [image], isError: false, timestamp: 3 }
const user: UserMessage = { role: 'user', content: 'Render a diagram', timestamp: 1 }
const denied = { stopReason: 'error', errorMessage: expect.stringMatching(/egress denied/) }

it('continues after an ordinary non-read tool image but rejects substituted bytes and unknown fork ancestry', async () => {
  const raw = await ModelRuntime.create({ credentials: new InMemoryCredentialStore(), modelsPath: null, refreshOnCreate: false })
  const faux = fauxProvider({ provider: 'ordinary-image-fixture', models: [{ id: 'fixture', input: ['text', 'image'] }] })
  raw.registerNativeProvider(faux.provider)
  const model = faux.getModel()
  const auth = vi.spyOn(raw, 'getAuth')
  const assistant = { ...fauxAssistantMessage(fauxToolCall(result.toolName, {}, { id: result.toolCallId }),
    { stopReason: 'toolUse', timestamp: 2 }), api: model.api, provider: model.provider, model: model.id }
  const manager = SessionManager.inMemory('/fixture')
  const { models } = createLegacyDesktopHistoryBoundary(raw, manager)
  for (const message of [user, assistant, result]) manager.appendMessage(message)
  const context = { messages: [user, assistant, structuredClone(result)] }
  faux.setResponses([fauxAssistantMessage('Diagram received')])
  await expect(models.completeSimple(model, context)).resolves.toMatchObject({ stopReason: 'stop' })

  const injected = { ...result, content: [otherImage] }
  await expect(models.completeSimple(model, { messages: [user, assistant, injected] })).resolves.toMatchObject(denied)
  const fork = SessionManager.inMemory('/fixture', { parentSession: '/not-read/parent.jsonl' })
  for (const message of context.messages) fork.appendMessage(message)
  // Even a request with the image omitted must not clear uncertain ancestry.
  await expect(createLegacyDesktopHistoryBoundary(raw, fork).models.completeSimple(model, { messages: [user] }))
    .resolves.toMatchObject(denied)
  expect(auth).toHaveBeenCalledTimes(1)
  expect(faux.state.callCount).toBe(1)
})

it('uses the child read image as evidence while honoring live parent taint and retirement', async () => {
  const raw = await ModelRuntime.create({ credentials: new InMemoryCredentialStore(), modelsPath: null, refreshOnCreate: false })
  const faux = fauxProvider({ provider: 'child-image-fixture', models: [{ id: 'fixture', input: ['text', 'image'] }] })
  raw.registerNativeProvider(faux.provider)
  const model = faux.getModel()
  const auth = vi.spyOn(raw, 'getAuth')
  const read: ToolResultMessage = { ...result, toolName: 'read', toolCallId: 'read-1' }
  const assistant = { ...fauxAssistantMessage(fauxToolCall(read.toolName, { path: 'diagram.png' }, { id: read.toolCallId }),
    { stopReason: 'toolUse', timestamp: 2 }), api: model.api, provider: model.provider, model: model.id }
  const parentRead = { ...read, content: [otherImage] }
  const childContext = { messages: [user, assistant, structuredClone(read)] }
  for (const revoke of ['taint', 'retire'] as const) {
    const parentManager = SessionManager.inMemory('/fixture')
    for (const message of [user, assistant, parentRead]) parentManager.appendMessage(message)
    const parent = createLegacyDesktopHistoryBoundary(raw, parentManager)
    const childManager = SessionManager.inMemory('/fixture')
    const child = parent.createChild(childManager)
    for (const message of [user, assistant, read]) childManager.appendMessage(message)
    const retiredChild = parent.createChild(SessionManager.inMemory('/fixture'))
    retiredChild.retire()
    await expect(retiredChild.models.streamSimple(model, { messages: [user] }).result()).resolves.toMatchObject(denied)

    faux.setResponses([fauxAssistantMessage('Image received')])
    await expect(child.models.streamSimple(model, childContext).result()).resolves.toMatchObject({ stopReason: 'stop' })
    // The call ID and bytes match an ordinary result in the parent only.
    await expect(child.models.streamSimple(model, { messages: [user, assistant, parentRead] }).result()).resolves.toMatchObject(denied)

    if (revoke === 'taint') parentManager.appendCustomEntry(COMPUTER_USE_TAINT_ENTRY, { version: 2 })
    else parent.retire()
    await expect(child.models.streamSimple(model, childContext).result()).resolves.toMatchObject(denied)
  }
  expect(auth).toHaveBeenCalledTimes(2)
  expect(faux.state.callCount).toBe(2)
})

it('keeps SDK one-shot operations and frozen provider map getters usable with ordinary history, then rechecks taint', async () => {
  const generateImages = vi.fn(async () => ({ stopReason: 'stop', output: [image] }))
  const classify = vi.fn(async () => ({ stopReason: 'stop', answers: {} }))
  const imageApi = Object.freeze({ generateImages })
  const readImages = vi.fn(() => Object.freeze({ fixture: imageApi }))
  const config = Object.freeze({ get images() { return readImages.call(this) } })
  const raw = { getRegisteredProviderConfig: () => config, generateImages, classify }
  const manager = SessionManager.inMemory('/fixture')
  manager.appendMessage(user)
  manager.appendMessage(result)
  const { models } = createLegacyDesktopHistoryBoundary(raw as unknown as ModelRuntime, manager)
  const imageModel = { api: 'fixture', provider: 'fixture', id: 'image' } as ImageModel<'fixture'>
  const classifier = { api: 'fixture', provider: 'fixture', id: 'classifier' } as ClassifierModel<'fixture'>
  const direct = models.getRegisteredProviderConfig('fixture')!
  expect(readImages).not.toHaveBeenCalled()
  const captured = direct.images!.fixture!
  expect(readImages.mock.contexts[0]).toBe(config)
  await expect(models.generateImages(imageModel, { input: [{ type: 'text', text: 'Diagram' }] })).resolves.toMatchObject({ stopReason: 'stop' })
  await expect(captured.generateImages(imageModel, { input: [structuredClone(image)] })).resolves.toMatchObject({ stopReason: 'stop' })
  expect(generateImages.mock.contexts[1]).toBe(imageApi)
  await expect(models.classify(classifier, { state: {}, questions: {}, images: [image] })).resolves.toMatchObject({ stopReason: 'stop' })
  await expect(models.classify(classifier, { state: {}, questions: {}, images: [otherImage] })).resolves.toMatchObject(denied)

  manager.appendCustomEntry(COMPUTER_USE_TAINT_ENTRY, { version: 2 })
  await expect(captured.generateImages(imageModel, { input: [image] })).resolves.toMatchObject({ ...denied, output: [] })
  await expect(models.classify(classifier, { state: {}, questions: {} })).resolves.toMatchObject({ ...denied, answers: {} })
  expect(generateImages).toHaveBeenCalledTimes(2)
  expect(classify).toHaveBeenCalledTimes(1)
})
