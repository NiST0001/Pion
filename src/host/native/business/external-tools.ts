import { randomUUID } from 'node:crypto'
import { readFile, stat } from 'node:fs/promises'
import { isAbsolute, join } from 'node:path'
import { JsonSettingsStore, writeAtomicJson } from '../../../main/atomic-json-file'
import { CommandRunner } from '../../../main/command-runner'
import { findTool, toolCommand, toolNames, type ToolName, type ToolPaths } from '../../../main/external-tools'

function paths(value: unknown): ToolPaths {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('无效的工具配置')
  const result: ToolPaths = {}
  for (const key of toolNames) {
    if (!Object.hasOwn(value, key)) continue
    const path = (value as ToolPaths)[key]
    if (typeof path !== 'string' || path.includes('\0') || (path && !isAbsolute(path))) throw new Error('请填写程序的绝对路径')
    if (path) result[key] = path
  }
  return result
}

export class ExternalTools extends JsonSettingsStore {
  private readonly file: string
  constructor(profile: string) {
    super('External tools')
    this.file = join(profile, 'pion-external-tools.json')
  }
  private async load() {
    try { return paths(JSON.parse(await readFile(this.file, 'utf8'))) }
    catch (error) { if ((error as NodeJS.ErrnoException).code === 'ENOENT') return {}; throw error }
  }
  private async snapshot(paths: ToolPaths) {
    const entries = await Promise.all(toolNames.map(async tool => [tool, await findTool(tool, '')]))
    return { paths, automatic: Object.fromEntries(entries) }
  }
  read() {
    return this.enqueue(async () => {
      try { return await this.snapshot(await this.load()) }
      catch { return { error: '外部工具配置读取失败，请修复 pion-external-tools.json 后重新打开设置。' } }
    })
  }
  save(value: unknown, guard: () => void) {
    return this.enqueue(async () => {
      await this.load()
      const saved = paths(value)
      await writeAtomicJson(this.file, saved, guard)
      return this.snapshot(saved)
    })
  }
  async check(name: unknown, path: unknown, guard: () => void) {
    const tool = toolNames.find(key => key === name)
    if (!tool || typeof path !== 'string') throw new Error('请选择工具')
    if (path && (!isAbsolute(path) || path.includes('\0'))) return { result: '请填写程序的绝对路径' }
    const file = await findTool(tool, path)
    if (!file || !await stat(file).then(s => s.isFile(), () => false)) return { result: '未找到程序，请检查路径' }
    const args = tool === 'jimeng-novel' ? ['version', '--json', '--full']
      : tool === 'git' || tool === 'python' ? ['--version'] : ['-version']
    let command
    try { command = await toolCommand(tool, file, args) }
    catch { return { result: '即梦启动器无效，请选择 .exe 或 npm 生成的 .cmd' } }
    guard()
    const output = { stdout: '', stderr: '' }
    const status = await new CommandRunner().run(randomUUID(), { ...command, cwd: process.cwd() }, chunk => {
      output[chunk.stream] += chunk.text
    })
    const version = versionLine(tool, output.stdout.trim() || output.stderr.trim())
    return { result: `${status.exitCode === 0 && version ? version : '版本检测失败'} · ${file}` }
  }
}

function versionLine(tool: ToolName, output: string): string {
  if (tool !== 'jimeng-novel') return output.split(/[\r\n]/, 1)[0] ?? ''
  try {
    const reply = JSON.parse(output)
    if (reply.status !== 'error' && typeof reply.data?.version === 'string') return reply.data.version
  } catch { /* Version probing uses the same JSON receipt as generation. */ }
  return ''
}
