import type { SlashCommandInfo } from './types'

/** Pi's 24 core commands, its desktop diagnostics/router entries, and Oneiron commands.
 * Resource commands (extensions, prompt templates and skills) remain SDK-owned. */
export const DESKTOP_SLASH_COMMANDS: SlashCommandInfo[] = [
  { name: 'settings', description: '打开 Oneiron 设置', source: 'builtin' },
  { name: 'model', description: '选择模型，可指定 provider/model', source: 'builtin' },
  { name: 'thinking', description: '选择思考级别，可指定 level', source: 'builtin' },
  { name: 'scoped-models', description: '查看轮换范围，指定模型列表、all 或 next', source: 'builtin' },
  { name: 'login', description: '打开提供商认证，可指定提供商', source: 'builtin' },
  { name: 'logout', description: '打开提供商认证管理，显式选择后退出登录', source: 'builtin' },
  { name: 'new', description: '在当前项目中新建会话', source: 'builtin' },
  { name: 'resume', description: '打开已保存的会话列表', source: 'builtin' },
  { name: 'name', description: '设置当前会话名称，省略参数查看名称', source: 'builtin' },
  { name: 'session', description: '查看当前会话信息与统计', source: 'builtin' },
  { name: 'tree', description: '浏览会话树，指定条目 ID 切换分支', source: 'builtin' },
  { name: 'fork', description: '打开会话整理，选择用户消息分叉', source: 'builtin' },
  { name: 'clone', description: '复制当前活动分支为新会话', source: 'builtin' },
  { name: 'compact', description: '手动压缩上下文，可附加摘要要求', source: 'builtin' },
  { name: 'import', description: '导入当前项目的 JSONL 会话文件', source: 'builtin' },
  { name: 'copy', description: '复制最后一条助手回复', source: 'builtin' },
  { name: 'export', description: '导出当前会话，可指定 HTML 或 JSONL 路径', source: 'builtin' },
  { name: 'share', description: '确认后分享当前分支到 GitHub 私密 Gist', source: 'builtin' },
  { name: 'bug', description: '确认后向 Pi 提交问题描述与环境信息', source: 'builtin' },
  { name: 'trust', description: '打开项目安全与信任设置', source: 'builtin' },
  { name: 'reload', description: '重新加载扩展、技能、模板与配置', source: 'builtin' },
  { name: 'hotkeys', description: '查看 Oneiron 键盘快捷键', source: 'builtin' },
  { name: 'changelog', description: '查看 Pi SDK 更新日志', source: 'builtin' },
  { name: 'quit', description: '关闭 Oneiron 窗口', source: 'builtin' },
  { name: 'debug', description: '打开 Oneiron 桌面诊断', source: 'builtin' },
  { name: 'llama', description: '管理 llama.cpp 模型：list、load、unload、download', source: 'builtin' },
  { name: 'plan', description: '切换 Oneiron 只读计划模式，不直接执行实现', source: 'pion' },
  { name: 'yolo', description: '请求切换本会话 YOLO 工具权限模式', source: 'pion' },
  { name: 'verify', description: '打开项目自动验证面板', source: 'pion' },
  { name: 'stats', description: '查看所有会话的 Token 与费用使用总览', source: 'pion' },
  { name: 'queue', description: '展开或收起消息队列，Tab 加入队列', source: 'pion' },
  { name: 'keyword', description: '搜索当前会话：/keyword 关键词，n 下一处，Shift+N 上一处', source: 'pion' }
]

export const DESKTOP_SLASH_COMMAND_NAMES: string[] = DESKTOP_SLASH_COMMANDS.map((command) => command.name)

export const PENDING_PI_SLASH_COMMAND_NAMES: string[] = []

export const PI_RUNTIME_COMMANDS = ['scoped-models', 'tree', 'share', 'bug', 'reload', 'llama'] as const
export type PiRuntimeCommand = typeof PI_RUNTIME_COMMANDS[number]
export function isPiRuntimeCommand(name: string): name is PiRuntimeCommand {
  return PI_RUNTIME_COMMANDS.some(command => command === name)
}

export function isDesktopInspection(name: string, argument: string): boolean {
  return (name === 'tree' || name === 'scoped-models') && !argument
}

export function requiresDesktopConfirmation(name: string, argument: string): boolean {
  return name === 'share' || name === 'bug' || name === 'llama' || name === 'reload' || name === 'import'
    || (name === 'scoped-models' || name === 'tree') && !!argument
}

/** Pure desktop entry points plus the existing guarded Oneiron modes. Never use
 * backend mutations as sendDisabled exceptions just because they are native. */
export const PREPARATION_SLASH_COMMAND_NAMES: string[] = [
  'settings', 'resume', 'session', 'trust', 'hotkeys', 'changelog', 'debug',
  'plan', 'yolo', 'verify', 'stats', 'queue', 'keyword',
  ...PENDING_PI_SLASH_COMMAND_NAMES
]

export const RETIRED_SLASH_COMMAND_NOTICE = '/agents 已退役，草稿已保留。'

/** Keep the exact retired name reserved without advertising it as a command. */
export function isRetiredSlashCommand(text: string): boolean {
  return /^\/agents(?:\s|$)/i.test(text.trimStart())
}

const desktopCommandNames = new Set(DESKTOP_SLASH_COMMAND_NAMES)

/** Recognize complete native names only, including multiline arguments. The
 * desktop handler validates arguments; a newline must not turn a known native
 * command into a model prompt. Resources and prose remain SDK-owned. */
export function parseDesktopSlashCommand(text: string): { name: string; argument: string } | null {
  const trimmed = text.trim()
  const match = trimmed.match(/^\/([^\s]+)(?:\s+([\s\S]*))?$/)
  if (!match) return null
  const name = match[1].toLowerCase()
  if (!desktopCommandNames.has(name)) return null
  return { name, argument: (match[2] ?? '').trim() }
}
