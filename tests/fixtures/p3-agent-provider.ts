// Test-only local provider. No network, credentials, or production entrypoint.
import { createFauxCore, fauxAssistantMessage, fauxToolCall, type FauxResponseStep } from '@earendil-works/pi-ai/providers/faux'

export const P3_MESSAGE = 'P3 isolated read write question'
export const P3_ABORT_MESSAGE = 'P3 isolated abort stream'
export const P3_RESULT = 'P3 isolated faux result\n'
export const P3_FINAL = 'P3 fixture complete'

export const P3_ATTACHMENTS_MESSAGE = 'P3 isolated ordered attachments'
export const P3_QUEUE_EDIT_MESSAGE = 'P3 isolated queue edited attachments'

export const P3_G3_REFERENCE = 'P3 G3 synthetic reference content.\n'
export const P3_G3_REFERENCE_MESSAGE = `P3 G3 reference\n\n[文件参考 @sample.txt]\n<reference-content>\n${P3_G3_REFERENCE}\n</reference-content>`
export const P3_G3_MESSAGES = ['P3 G3 images', 'P3 G3 stream A', 'P3 G3 stream B',
  'P3 G3 queue edit', 'P3 G3 queue remove', 'P3 G3 manual', 'P3 G3 queue send', 'P3 G3 finite stream'] as const

export function createP3AgentProvider(recordImages?: (message: string, images: { data: string; mimeType: string }[]) => Promise<void>, g3 = false) {
  // Keep the existing P1 test identity so isolated SDK settings match exactly.
  const core = createFauxCore({ api: 'pion-p1-fixture', provider: 'pion-p1-fixture',
    models: [{ id: 'pion-p1-fixture', ...(recordImages ? { input: ['text', 'image'] as ('text' | 'image')[] } : {}) }], tokensPerSecond: 32, tokenSize: { min: 3, max: 3 } })
  const step = (message: string, reply: ReturnType<typeof fauxAssistantMessage>): FauxResponseStep => (context, _options, _state, model) => {
    const latest = context.messages.filter(value => value.role === 'user').at(-1)
    const text = latest?.role === 'user' ? (typeof latest.content === 'string' ? latest.content
      : latest.content.filter(block => block.type === 'text').map(block => block.text).join('')) : undefined
    if (model.provider !== core.provider || model.id !== 'pion-p1-fixture' || model.api !== core.api || text !== message) {
      throw new Error('P3 fixture requires the exact local model and synthetic scenario message')
    }
    return reply
  }
  if (g3) {
    if (!recordImages) throw new Error('G3 requires private provider observation')
    const response: FauxResponseStep = async (context, _options, _state, model) => {
      const latest = context.messages.filter(value => value.role === 'user').at(-1)
      const text = latest && (typeof latest.content === 'string' ? latest.content
        : latest.content.filter(block => block.type === 'text').map(block => block.text).join(''))
      if (model.provider !== core.provider || model.id !== 'pion-p1-fixture' || model.api !== core.api
        || (text !== P3_G3_REFERENCE_MESSAGE && !P3_G3_MESSAGES.some(message => message === text))) {
        throw new Error('G3 requires exact local model and synthetic scenario text')
      }
      await recordImages(text!, latest && Array.isArray(latest.content) ? latest.content.filter(block => block.type === 'image') : [])
      return fauxAssistantMessage(text === 'P3 G3 stream A' || text === 'P3 G3 stream B'
        ? 'P3 G3 bounded abortable stream. '.repeat(1024)
        : text === 'P3 G3 finite stream' ? 'P3 G3 finite queue stream. '.repeat(16) : 'P3 G3 observed complete')
    }
    // Bounded allowance per real SDK backend, independent of cross-backend order.
    core.setResponses(Array.from({ length: 32 }, () => response))
    return core
  }
  if (recordImages) {
    const observed = (message: string, reply: ReturnType<typeof fauxAssistantMessage>): FauxResponseStep => async (context, options, state, model) => {
      const checked = step(message, reply)
      if (typeof checked !== 'function') throw new Error('Fixture response factory required')
      const value = await checked(context, options, state, model)
      const latest = context.messages.filter(value => value.role === 'user').at(-1)
      const images = latest && Array.isArray(latest.content) ? latest.content.filter(block => block.type === 'image') : []
      await recordImages(message, images)
      return value
    }
    core.setResponses([
      observed(P3_ATTACHMENTS_MESSAGE, fauxAssistantMessage('P3 attachment input observed')),
      observed(P3_ABORT_MESSAGE, fauxAssistantMessage('P3 local abortable stream. '.repeat(512))),
      observed(P3_QUEUE_EDIT_MESSAGE, fauxAssistantMessage('P3 edited attachment input observed')),
      observed('P3 isolated queue send stream', fauxAssistantMessage('P3 finite queue send stream. '.repeat(16))),
      observed(P3_QUEUE_EDIT_MESSAGE, fauxAssistantMessage('P3 promoted attachment input observed'))
    ])
    return core
  }
  core.setResponses([
    step(P3_MESSAGE, fauxAssistantMessage(fauxToolCall('read', { path: 'fixture.txt' }, { id: 'p3-read' }), { stopReason: 'toolUse' })),
    step(P3_MESSAGE, fauxAssistantMessage(fauxToolCall('write', { path: 'result.txt', content: P3_RESULT }, { id: 'p3-write' }), { stopReason: 'toolUse' })),
    step(P3_MESSAGE, fauxAssistantMessage(fauxToolCall('oneiron_ask_user', {
      question: 'Which synthetic P3 fixture answer should be recorded?', options: ['Synthetic alpha', 'Synthetic beta']
    }, { id: 'p3-question' }), { stopReason: 'toolUse' })),
    step(P3_MESSAGE, fauxAssistantMessage(P3_FINAL)),
    // Public faux streaming observes the actual AbortSignal between bounded chunks.
    // If abort is missing, this finite response eventually ends; probe still fails.
    step(P3_ABORT_MESSAGE, fauxAssistantMessage('P3 local abortable stream. '.repeat(512)))
  ])
  return core
}
