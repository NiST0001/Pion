import { ONEIRON_TOOLS } from '../../shared/capabilities'
import { createHash } from 'node:crypto'
import { existsSync, realpathSync, statSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { DefaultResourceLoader, defineTool, SettingsManager, type ToolDefinition } from '@earendil-works/pi-coding-agent'
import { Type } from 'typebox'

// The resolved entry identifies a plugin independently of its display name.
export function botPlugins(paths: string[]) {
  return paths.flatMap(path => {
    if (path.startsWith('builtin:')) return []
    let entry = realpathSync(path)
    if (statSync(entry).isDirectory()) {
      const ts = join(entry, 'index.ts')
      entry = realpathSync(existsSync(ts) ? ts : join(entry, 'index.js'))
    }
    const name = /^index\.(ts|js)$/.test(basename(entry)) ? basename(dirname(entry)) : basename(entry)
    return [{ id: createHash('sha256').update(entry).digest('hex'), name, path: entry }]
  })
}

// Only register the dispatcher with the conversation. Selected tool factories
// have their own SDK loader; their hooks never join the action/stage loaders.
export function pluginDispatcher(cwd: string, agentDir: string, paths: string[], enabled: (name: string) => boolean) {
  const name = ONEIRON_TOOLS.pluginTool
  const tools = new Map<string, ToolDefinition>()
  let key: string | undefined, pending: Promise<string> | undefined
  let description = ''
  async function load(ids: string[]) {
    tools.clear()
    description = ''
    if (!ids.length) return description
    const selected = botPlugins(paths).filter(entry => ids.includes(entry.id))
    if (!selected.length) return description
    const loader = new DefaultResourceLoader({
      cwd, agentDir, settingsManager: SettingsManager.inMemory({ packages: [], extensions: [] }),
      noExtensions: true, noSkills: true, noThemes: true, noPromptTemplates: true, noContextFiles: true,
      additionalExtensionPaths: selected.map(entry => entry.path)
    })
    await loader.reload()
    const { extensions, errors } = loader.getExtensions()
    if (errors.length) throw new Error(errors.map(e => e.error).join('\n'))
    const options = []
    for (const extension of extensions) {
      const entry = selected.find(e => e.path === extension.resolvedPath)
      if (!entry) continue
      for (const { definition } of extension.tools.values()) {
        if (!enabled(definition.name)) continue
        tools.set(`${entry.id}/${definition.name}`, definition)
        options.push({ pluginId: entry.id, plugin: entry.name, toolName: definition.name,
          description: definition.description, arguments: definition.parameters })
      }
    }
    if (options.length) description = 'Run a selected plugin tool. Use the matching pluginId, toolName and arguments schema:\n' + JSON.stringify(options)
    return description
  }
  function prepare(ids: string[] = []) {
    const next = JSON.stringify(ids)
    if (pending && key === next) return pending
    key = next
    return pending = load(ids).catch(error => { pending = undefined; throw error })
  }
  const tool = defineTool({
    name, label: '智能体插件', description: 'Run one selected Pi plugin tool.',
    prepareLoadout: () => description ? { descriptions: { [name]: description } } : { hiddenDeclarations: [name] },
    parameters: Type.Object({ pluginId: Type.String(), toolName: Type.String(), arguments: Type.Record(Type.String(), Type.Any()) }),
    async execute(id, input, signal, update, ctx) {
      const target = tools.get(`${input.pluginId}/${input.toolName}`)
      if (!target) throw new Error('当前智能体未选择该插件工具')
      return target.execute(id, input.arguments, signal, update, ctx)
    }
  })
  return { tool, prepare }
}
