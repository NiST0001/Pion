import type { RendererMigrationSnapshot } from '../../../shared/native-data-migration'
import { normalizeDockLayout } from '../../../shared/native-layout-migration'
const fixed = new Map<string, RendererMigrationSnapshot['entries'][number]['kind']>([
  ['pion:dock-layout-v1', 'layout'], ['pion:dock-layout-v2', 'layout'], ['pion:dock-layout-v3', 'layout'],
  ['pion:dock-visibility-v1', 'visibility'], ['pion:session-favorites-v1', 'favorites'],
  ['pion:session-order-v2', 'sort'], ...['theme', 'session-preview-density', 'history-nav-gap',
    'history-nav-max-visible', 'metrics:show-duration', 'metrics:show-cost', 'usage-cycle-start-day'].map(key => [`pion:${key}`, 'display'] as const)
])
/** Explicit local metadata export only; no credentials, browser data, writes or SDK calls. */
export function captureRendererMigrationSnapshot(storage: Pick<Storage, 'length' | 'key' | 'getItem'>, origin: string): RendererMigrationSnapshot {
  if (!origin || origin.length > 8192 || /[\u0000-\u001f\u007f]/.test(origin)) throw new Error('迁移快照来源无效')
  const entries: RendererMigrationSnapshot['entries'] = []
  let bytes = 0
  for (let index = 0; index < storage.length; index++) {
    const key = storage.key(index)
    if (!key) continue
    const kind = fixed.get(key) ?? (key.startsWith('pion:conversation-reading-v1:') ? 'reading'
      : key.startsWith('pion:sidebar-order:') ? 'sort' : undefined)
    if (!kind) continue
    const value = storage.getItem(key)
    if (value === null) throw new Error('读取期间缓存已变化，原数据保留')
    if (kind === 'layout') normalizeDockLayout(JSON.parse(value))
    else if (kind !== 'display') JSON.parse(value)
    bytes += new TextEncoder().encode(key + value).byteLength
    if (bytes > 8 * 1024 * 1024) throw new Error('迁移显示快照超出 8 MiB，原数据保留')
    const version = kind === 'layout' ? Number(key.slice(-1)) : 1
    entries.push({ key, version, kind, value })
  }
  for (const entry of entries) if (storage.getItem(entry.key) !== entry.value) throw new Error('缓存已变化，请明确重新导出')
  return { version: 1, origin, entries }
}
