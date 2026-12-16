import { contentText, type Context, type ToolCall, type Usage } from '@earendil-works/pi-ai'
import { withMemoryModels } from './model-runtime'
import { emptyUsage } from '../agent/subagents'
import { registerLocalModels } from '../bots/local-models'

export type Meter = { provider: string; model: string; usage: Usage; kind?: string }
export interface ModelInput {
  system: string; provider: string; model: string; thinking: string; toolChoice: string
  messages: ({ role: 'user'; text: string } | { role: 'tool'; text: string; toolCallId: string; toolName: string; isError: boolean }
    | { role: 'assistant'; text: string; toolCalls: Omit<ToolCall, 'type'>[] })[]
  tools: NonNullable<Context['tools']>
}

// The model runs in Oneiron; only the structured result crosses the process boundary.
export async function extract(agentDir: string, input: ModelInput, meter: Meter[]) {
  return withMemoryModels(agentDir, async runtime => {
    await registerLocalModels(runtime, [{ provider: input.provider, id: input.model }])
    const model = runtime.getModel(input.provider, input.model)
    if (!model) throw new Error(`找不到记忆模型 ${input.provider}/${input.model}`)
    const timestamp = Date.now()
    const context: Context = { systemPrompt: input.system, tools: input.tools.map(t => ({ ...t, constrainedSampling: false })),
      messages: input.messages.map(m => {
        if (m.role === 'user') return { role: 'user', timestamp, content: m.text }
        if (m.role === 'tool') return { role: 'toolResult', timestamp, toolCallId: m.toolCallId, toolName: m.toolName,
          content: [{ type: 'text', text: m.text }], isError: m.isError }
        return { role: 'assistant', timestamp, api: model.api, provider: model.provider, model: model.id,
          content: [...(m.text ? [{ type: 'text' as const, text: m.text }] : []), ...m.toolCalls.map(c => ({ type: 'toolCall' as const, ...c }))],
          usage: emptyUsage(), stopReason: 'toolUse' }
      }) }
    const level = input.thinking === 'off' ? undefined : input.thinking
    const options = { maxRetries: 0,
      toolChoice: model.api === 'anthropic-messages' && input.toolChoice === 'required' ? 'any' : input.toolChoice,
      ...(model.api === 'anthropic-messages'
        ? { thinkingEnabled: !!level, effort: level }
        : model.api === 'pi-messages' ? { reasoning: level } : { reasoningEffort: level }) }
    const result = await runtime.complete(model, context, options)
    const { usage, provider } = result
    meter.push({ provider, model: result.model, usage })
    return { text: contentText(result.content), toolCalls: result.content.flatMap(block => block.type === 'toolCall'
      ? [{ id: block.id, name: block.name, arguments: block.arguments }] : []), stopReason: result.stopReason,
      dispatched: true, sdkSettled: true, transportComplete: true, outputWithheld: false,
      usage: { inputTokens: usage.input, outputTokens: usage.output, cacheReadTokens: usage.cacheRead, cacheWriteTokens: usage.cacheWrite } }
  })
}
