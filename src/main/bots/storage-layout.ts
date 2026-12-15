import { join } from 'node:path'

export function homeDirectoryBase(name: string): string {
  let value = name.normalize('NFKC').replace(/[\\/<>:"|?*\u0000-\u001f\u007f-\u009f]/g, '_').trim().replace(/[. ]+$/g, '')
  if (value === '.' || value === '..' || value.toLowerCase() === '.git') value = 'Bot'
  return value.replace(/[. ]+$/g, '') || 'Bot'
}

export function botStoragePaths(root: string) {
  return { root, summary: join(root, 'bot.json'), postgres: join(root, 'postgres'),
    sessions: join(root, 'sessions'), files: join(root, 'files'), soul: join(root, 'SOUL.md'),
    rule: join(root, 'RULE.md'), runtime: join(root, 'runtime'), memoryModels: join(root, 'memory-models.json') }
}
export type BotPaths = ReturnType<typeof botStoragePaths>
