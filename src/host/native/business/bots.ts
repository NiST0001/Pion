import type { BotCollection } from '../../../main/bots/collection'
import type { ProviderVisibilityStore } from '../../../main/provider-visibility'
import type { MemoryInput } from '../../../main/memory/bot-memory'
import { providerEmbedding } from '../../../main/memory/embeddings'
import { botSettings, dailyDefault, type BotDraft, type BotModel } from '../../../shared/bots'
import { botPlugins } from '../../../main/bots/plugins'
import { chatPort, localModels, localProvider } from '../../../main/bots/local-models'
import type { NativeBusinessDomain } from './types'

interface Input extends MemoryInput {
  port?: number; botId: string; draft: BotDraft; directory?: string; archived: boolean
}

export function createBotsDomain(bots: BotCollection, visibility: Pick<ProviderVisibilityStore, 'filterModels'>,
  models: () => Promise<BotModel[]>, extensions: () => Promise<string[]>,
  listProjects: (current: () => void) => Promise<{ cwd: string; title: string }[]>): NativeBusinessDomain {
  return {
    domain: 'bots', operations: ['list', 'banks', 'local', 'plugins', 'projects', 'read', 'create', 'save', 'copy', 'archive', 'open', 'status', 'memory', 'detail', 'remember', 'update', 'forget'],
    async execute(operation, args, context) {
      const input = args as Input
      try {
        if (operation === 'projects') return { items: await listProjects(context.assertCurrent) }
        if (operation === 'plugins') {
          const items = botPlugins(await extensions()).map(({ id, name }) => ({ id, name }))
          const pluginIds = input.botId ? await (await bots.get(input.botId)).plugins() : []
          return { items, pluginIds }
        }
        if (operation === 'local') {
          const port = input.port ?? chatPort
          const { chat, embeddings } = await localModels(port)
          if (port !== chatPort) return { chatProvider: null, models: [], embeddings }
          const choices = await visibility.filterModels(chat.map(({ id }) => ({ provider: localProvider, id })))
          return { chatProvider: localProvider, chatHidden: chat.length > 0 && !choices.length, models: choices, embeddings }
        }
        if (operation === 'banks') return { items: await bots.list() }
        if (operation === 'list') {
          // Runtime snapshots can still contain unloaded LM Studio instances.
          // Only the live local directory supplies that provider's choices.
          const catalog = await models().then(rows => visibility.filterModels(rows.filter(m => m.provider !== localProvider)))
            .then(models => ({ models }), error => ({ modelError: error instanceof Error ? error.message : '模型目录读取失败' }))
          return { items: await bots.list(), ...catalog, defaultDirectory: bots.root, draft: { name: '', description: '', instructions: '',
            tools: ['read', 'grep', 'find', 'ls'], model: null, settings: botSettings('direct'), maintenance: dailyDefault, autoSoul: false, rule: '', soul: '', embedding: null } }
        }
        if (operation === 'open') {
          const { cwd, sessionId, sessionPath, name } = await bots.open(input.botId)
          return { cwd, sessionId, sessionPath, name }
        }
        if (operation === 'create' || operation === 'save') {
          const draft = { ...input.draft, name: input.draft.name.trim() }
          if (!draft.name || !draft.model?.id) throw new Error('请填写名称并选择模型')
          const embedding = draft.embedding
          if (embedding?.provider) draft.embedding = providerEmbedding(embedding.provider, embedding.identifier, embedding.dimensions)
          const bot = operation === 'create' ? await bots.create(draft, input.directory) : await (await bots.get(input.botId)).save(draft)
          return { bot, items: await bots.list() }
        }
        const repo = await bots.get(input.botId)
        if (operation === 'status') return await bots.status(repo)
        if (operation === 'read') return { bot: await repo.read() }
        if (operation === 'archive') return { bot: await repo.archive(input.archived), items: await bots.list() }
        if (operation === 'copy') {
          const bot = await repo.read()
          delete bot.settings.reflection
          bot.maintenance = dailyDefault
          bot.autoSoul = false
          bot.pluginIds = await repo.plugins()
          return { bot: await bots.create({ ...bot, name: bot.name + ' 副本' }), items: await bots.list() }
        }
        return await bots.memories(repo).manage(operation, input)
      } catch (error) {
        return { error: error instanceof Error ? error.message : '智能体操作失败' }
      }
    }
  }
}
