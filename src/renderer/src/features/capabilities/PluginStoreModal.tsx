import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { ReactElement } from 'react'
import {
  Check,
  Download,
  ExternalLink,
  Globe2,
  Loader2,
  PackageOpen,
  RefreshCw,
  Search,
  Store,
  Trash2,
  X
} from 'lucide-react'
import type { PluginCatalogItem } from '../../../../shared/types'
import { ConfirmDialog } from '../common/ConfirmDialog'
import { isAllowedExternalLink } from '../../../../shared/external-link'

export const PI_PLUGIN_STORE_URL = 'https://pi.dev/packages'

type PackageTypeFilter = 'extension' | 'skill' | 'theme' | 'prompt' | 'package'
type PackageFilter = 'all' | PackageTypeFilter | 'installed' | 'not-installed'

const TYPE_LABELS: Record<PackageTypeFilter, string> = {
  extension: '扩展',
  skill: '技能',
  theme: '主题',
  prompt: '提示词',
  package: '包'
}

const STATUS_LABELS = {
  installed: '已安装',
  'not-installed': '未安装'
} as const

function isPackageTypeFilter(filter: PackageFilter): filter is PackageTypeFilter {
  return filter in TYPE_LABELS
}

function formatDownloads(downloads?: number): string {
  if (!downloads) return ''
  if (downloads >= 1_000_000) return `${(downloads / 1_000_000).toFixed(1)}M 下载`
  if (downloads >= 1_000) return `${(downloads / 1_000).toFixed(1)}K 下载`
  return `${downloads} 次下载`
}

function packageNameFromSource(source: string): string {
  const normalized = source.replace(/^(?:npm:|git:)/, '').replace(/\/$/, '')
  return normalized.split('/').filter(Boolean).at(-1)?.replace(/\.git$/, '') || source
}

type MutationTarget = { source: string; label: string; action: 'install' | 'uninstall'; owner: number }
type InstalledState = 'unknown' | 'ready' | 'error'

/** Direct installer for the official pi package catalog. */
export function PluginStoreModal({
  open,
  onClose
}: {
  open: boolean
  onClose: () => void
}): ReactElement | null {
  const [packages, setPackages] = useState<PluginCatalogItem[]>([])
  const [catalogLoading, setCatalogLoading] = useState(false)
  const [catalogError, setCatalogError] = useState('')
  const [linkError, setLinkError] = useState('')
  const linkIntentRef = useRef(0)
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState<PackageFilter>('all')
  const [manualSource, setManualSource] = useState('')
  const [installing, setInstalling] = useState('')
  const [uninstalling, setUninstalling] = useState('')
  const [mutationTarget, setMutationTarget] = useState<MutationTarget | null>(null)
  const ownerRef = useRef(0)
  const apiRef = useRef(window.pion)
  const activeRef = useRef(false)
  const mutationRef = useRef<MutationTarget | null>(null)
  const resultNoticeRef = useRef('')
  const installedReadRef = useRef(0)
  const catalogReadRef = useRef(0)
  const [installedState, setInstalledState] = useState<InstalledState>('unknown')
  const [installedError, setInstalledError] = useState('')
  const [installedLoading, setInstalledLoading] = useState(false)
  const [installedSources, setInstalledSources] = useState<Set<string>>(new Set())
  const [installErrors, setInstallErrors] = useState<Record<string, string>>({})
  const [notice, setNotice] = useState('')

  const isCurrent = useCallback((owner: number): boolean => activeRef.current && ownerRef.current === owner && apiRef.current === window.pion, [])

  const loadInstalled = useCallback(async (afterMutation = false): Promise<boolean> => {
    if (mutationRef.current && !afterMutation) {
      setInstalledState('unknown')
      setInstalledLoading(false)
      setInstalledError('')
      return false
    }
    const owner = ownerRef.current
    const read = ++installedReadRef.current
    setInstalledLoading(true)
    setInstalledState('unknown')
    setInstalledError('')
    try {
      const sources = await window.pion.getInstalledPlugins()
      if (!isCurrent(owner) || read !== installedReadRef.current) return false
      setInstalledSources(new Set(sources))
      setInstalledState('ready')
      return true
    } catch (error) {
      if (isCurrent(owner) && read === installedReadRef.current) {
        setInstalledState('error')
        setInstalledError(error instanceof Error ? error.message : String(error))
      }
      return false
    } finally {
      if (isCurrent(owner) && read === installedReadRef.current) setInstalledLoading(false)
    }
  }, [isCurrent])

  const loadCatalog = useCallback(async (): Promise<void> => {
    const owner = ownerRef.current
    const read = ++catalogReadRef.current
    setCatalogLoading(true)
    setCatalogError('')
    try {
      const catalog = await window.pion.getPluginCatalog()
      if (isCurrent(owner) && read === catalogReadRef.current) setPackages(catalog)
    } catch (error) {
      if (isCurrent(owner) && read === catalogReadRef.current) {
        setCatalogError(error instanceof Error ? error.message : String(error))
      }
    } finally {
      if (isCurrent(owner) && read === catalogReadRef.current) setCatalogLoading(false)
    }
  }, [isCurrent])

  const retire = useCallback((): void => {
    activeRef.current = false
    ownerRef.current += 1
    linkIntentRef.current += 1
    setMutationTarget(null)
  }, [])
  const close = useCallback((): void => { retire(); onClose() }, [onClose, retire])

  useEffect(() => {
    if (!open) return
    activeRef.current = true
    apiRef.current = window.pion
    ownerRef.current += 1
    setLinkError('')
    setQuery('')
    setFilter('all')
    setNotice(resultNoticeRef.current)
    setMutationTarget(null)
    void loadCatalog()
    void loadInstalled()
    return retire
  }, [open, loadCatalog, loadInstalled, retire])

  useEffect(() => {
    if (!open) return
    const handleKeyDown = (event: KeyboardEvent): void => {
      if (event.key === 'Escape' && !mutationTarget) close()
    }
    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [open, close, mutationTarget])

  const displayPackages = useMemo(() => {
    const catalogIdentities = new Set(packages.map((item) => item.source))
    const installedOnly = [...installedSources]
      .filter((source) => !catalogIdentities.has(source))
      .map((source): PluginCatalogItem => ({
        name: packageNameFromSource(source),
        description: '上次成功读取的安装来源，当前不在官方插件目录中。',
        type: 'package',
        source,
        packageUrl: PI_PLUGIN_STORE_URL
      }))
    return [...packages, ...installedOnly]
  }, [installedSources, packages])

  const filteredPackages = useMemo(() => {
    const normalizedQuery = query.trim().toLowerCase()
    return displayPackages.filter((item) => {
      const installed = installedSources.has(item.source)
      if ((filter === 'installed' || filter === 'not-installed') && installedState !== 'ready') return false
      if (filter === 'installed' && !installed) return false
      if (filter === 'not-installed' && installed) return false
      if (isPackageTypeFilter(filter) && item.type !== filter) return false
      if (!normalizedQuery) return true
      return `${item.name} ${item.description} ${item.source}`.toLowerCase().includes(normalizedQuery)
    })
  }, [displayPackages, filter, installedSources, installedState, query])

  const requestMutation = (source: string, label: string, action: MutationTarget['action']): void => {
    if (!source || mutationRef.current || !activeRef.current) return
    setMutationTarget({ source, label, action, owner: ownerRef.current })
  }

  const confirmMutation = async (): Promise<void> => {
    const target = mutationTarget
    if (!target || !isCurrent(target.owner) || mutationRef.current) return
    mutationRef.current = target
    setMutationTarget(null)
    const { source, label, action, owner } = target
    if (action === 'install') setInstalling(source)
    else setUninstalling(source)
    // Retire reads captured before the mutation; only a subsequent successful read is authoritative.
    installedReadRef.current += 1
    setInstalledState('unknown')
    setInstalledLoading(false)
    setInstallErrors((current) => ({ ...current, [source]: '' }))
    setNotice('')
    resultNoticeRef.current = ''
    try {
      if (action === 'install') await window.pion.installPlugin(source)
      else await window.pion.uninstallPlugin(source)
      resultNoticeRef.current = `${label}：操作已完成，已安装状态待重新读取`
      if (isCurrent(owner)) {
        setNotice(resultNoticeRef.current)
        const ready = await loadInstalled(true)
        if (isCurrent(owner) && ready) {
          resultNoticeRef.current = `${label}：操作已完成，已安装状态已重新读取`
          setNotice(resultNoticeRef.current)
        }
      }
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error)
      resultNoticeRef.current = `${label}：${message}`
      if (isCurrent(owner)) {
        setInstallErrors((current) => ({ ...current, [source]: message }))
        setNotice(resultNoticeRef.current)
      }
    } finally {
      // The slot follows the original Promise even after the UI owner retires.
      if (mutationRef.current === target) {
        mutationRef.current = null
        setInstalling('')
        setUninstalling('')
      }
    }
  }

  const handleManualInstall = (): void => {
    const source = manualSource.trim()
    if (source) requestMutation(source, source, 'install')
  }

  const openLink = async (url: string): Promise<void> => {
    const intent = ++linkIntentRef.current
    setLinkError('')
    if (!isAllowedExternalLink(url)) { setLinkError('链接无效'); return }
    try {
      await window.pion.openExternalLink(url)
    } catch (error) {
      if (intent === linkIntentRef.current) setLinkError(error instanceof Error ? error.message : String(error))
    }
  }

  if (!open) return null

  return (
    <>
      <div className="modal-backdrop plugin-store-backdrop" onClick={close}>
      <div
        className="modal plugin-store-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="plugin-store-title"
        onClick={(event) => event.stopPropagation()}
      >
        <header className="modal-head plugin-store-head">
          <div className="plugin-store-heading">
            <div className="modal-kicker">PI OFFICIAL CATALOG</div>
            <h2 id="plugin-store-title"><Store size={18} />插件商店</h2>
            <span>直接安装官方扩展、技能与工具包。</span>
          </div>
          <div className="plugin-store-actions">
            <button
              type="button"
              className="icon-button"
              title="重新加载目录"
              aria-label="重新加载插件目录"
              onClick={() => void loadCatalog()}
            >
              <RefreshCw size={15} className={catalogLoading ? 'spin' : ''} />
            </button>
            <button
              type="button"
              className="icon-button"
              title="关闭"
              aria-label="关闭插件商店"
              onClick={close}
            >
              <X size={16} />
            </button>
          </div>
        </header>

        <div className="plugin-store-body">
          <div className="plugin-store-catalog">
            <div className="plugin-store-catalog-toolbar">
              <label className="plugin-store-search">
                <Search size={14} />
                <input
                  value={query}
                  onChange={(event) => setQuery(event.target.value)}
                  placeholder="搜索插件名称、描述或来源"
                  aria-label="搜索插件"
                />
              </label>
              <div className="plugin-store-filters" role="group" aria-label="插件筛选">
                <button
                  type="button"
                  className={filter === 'all' ? 'active' : ''}
                  onClick={() => setFilter('all')}
                >
                  全部
                </button>
                <button
                  type="button"
                  data-filter="installed"
                  disabled={installedState !== 'ready'}
                  className={filter === 'installed' ? 'active' : ''}
                  onClick={() => setFilter('installed')}
                >
                  {STATUS_LABELS.installed}
                </button>
                <button
                  type="button"
                  data-filter="not-installed"
                  disabled={installedState !== 'ready'}
                  className={filter === 'not-installed' ? 'active' : ''}
                  onClick={() => setFilter('not-installed')}
                >
                  {STATUS_LABELS['not-installed']}
                </button>
                {(Object.keys(TYPE_LABELS) as PackageTypeFilter[]).map((type) => (
                  <button
                    key={type}
                    type="button"
                    data-filter={type}
                    className={filter === type ? 'active' : ''}
                    onClick={() => setFilter(type)}
                  >
                    {TYPE_LABELS[type]}
                  </button>
                ))}
              </div>
            </div>

            <div className="plugin-store-manual">
              <PackageOpen size={14} />
              <input
                value={manualSource}
                onChange={(event) => setManualSource(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === 'Enter') handleManualInstall()
                }}
                placeholder="直接安装：npm:包名、git:地址或本地路径"
                aria-label="插件安装源"
              />
              <button
                type="button"
                className="ghost-button"
                disabled={!manualSource.trim() || Boolean(installing || uninstalling)}
                onClick={handleManualInstall}
              >
                {installing === manualSource.trim() ? <Loader2 size={13} className="spin" /> : <Download size={13} />}
                安装
              </button>
            </div>
            {installErrors[manualSource.trim()] && (
              <div className="plugin-store-manual-error">{installErrors[manualSource.trim()]}</div>
            )}

            <div className="plugin-store-notice" role={installedError ? 'alert' : 'status'}>
              <span>{installedState === 'ready' ? '已安装状态已读取' : '已安装状态未知；上次列表仅供参考（已过期）。'}{installedError && ` ${installedError}`}</span>
              <button type="button" className="ghost-button" disabled={installedLoading || Boolean(installing || uninstalling)} onClick={() => void loadInstalled()}>
                <RefreshCw size={13} />刷新已安装状态
              </button>
            </div>
            {linkError && <div role="alert" className="plugin-store-manual-error">{linkError}</div>}
            {notice && <div className="plugin-store-notice"><Check size={14} />{notice}</div>}
            {catalogLoading && packages.length === 0 && (
              <div className="plugin-store-state">
                <Loader2 size={18} className="spin" />
                <span>正在读取官方插件目录…</span>
              </div>
            )}
            {catalogError && displayPackages.length === 0 && (
              <div className="plugin-store-state plugin-store-error">
                <strong>插件目录暂时无法加载</strong>
                <span>{catalogError}</span>
                <button type="button" className="ghost-button" onClick={() => void loadCatalog()}>
                  <RefreshCw size={13} />重试
                </button>
              </div>
            )}
            {catalogError && displayPackages.length > 0 && (
              <div className="plugin-store-notice plugin-store-warning">
                {catalogError}；{packages.length > 0 ? '保留上次加载的目录。' : '仍可管理本机已安装插件。'}
              </div>
            )}
            {!catalogLoading && filteredPackages.length === 0 && (
              <div className="plugin-store-empty">
                <PackageOpen size={22} />
                <span>{packages.length === 0 ? '暂无可用插件' : '没有匹配的插件'}</span>
              </div>
            )}
            {filteredPackages.length > 0 && (
              <div className="plugin-store-grid">
                {filteredPackages.map((item) => (
                  <PluginCard
                    key={item.source}
                    item={item}
                    installed={installedState === 'ready' ? installedSources.has(item.source) : undefined}
                    mutationPending={Boolean(installing || uninstalling)}
                    installing={installing === item.source}
                    uninstalling={uninstalling === item.source}
                    error={installErrors[item.source]}
                    onInstall={() => requestMutation(item.source, item.name, 'install')}
                    onUninstall={() => requestMutation(item.source, item.name, 'uninstall')}
                    onOpen={() => void openLink(item.packageUrl)}
                    onOpenNpm={item.npmUrl ? () => void openLink(item.npmUrl!) : undefined}
                  />
                ))}
              </div>
            )}
          </div>
        </div>
      </div>
      </div>
      <ConfirmDialog
        open={Boolean(mutationTarget)}
        title={mutationTarget?.action === 'uninstall' ? '卸载插件' : '安装插件'}
        message={mutationTarget ? <>确认{mutationTarget.action === 'uninstall' ? '卸载' : '安装'}来源：<code>{mutationTarget.source}</code></> : ''}
        detail="当前 Agent 用户级包配置（项目级暂未接入）。第三方代码风险：插件可执行代码并访问当前用户资源；请确认来源可信。正在运行的旧会话需要重新加载。"
        confirmLabel={mutationTarget?.action === 'uninstall' ? '确认卸载' : '确认安装'}
        busy={Boolean(installing || uninstalling)}
        tone="danger"
        onConfirm={() => void confirmMutation()}
        onCancel={() => setMutationTarget(null)}
      />
    </>
  )
}

function PluginCard({
  item,
  installed,
  mutationPending,
  installing,
  uninstalling,
  error,
  onInstall,
  onUninstall,
  onOpen,
  onOpenNpm
}: {
  item: PluginCatalogItem
  installed: boolean | undefined
  mutationPending: boolean
  installing: boolean
  uninstalling: boolean
  error?: string
  onInstall: () => void
  onUninstall: () => void
  onOpen: () => void
  onOpenNpm?: () => void
}): ReactElement {
  const type = (item.type in TYPE_LABELS ? TYPE_LABELS[item.type as PackageTypeFilter] : item.type) || '包'
  return (
    <article className="plugin-card">
      <div className="plugin-card-head">
        <div className="plugin-card-title">
          <span className="plugin-type-badge">{type}</span>
          <h3 title={item.name}>{item.name}</h3>
        </div>
        <button
          type="button"
          className={`plugin-install-button${installed ? ' installed' : ''}`}
          disabled={mutationPending || installed === undefined}
          title={installed === undefined ? '已安装状态待重新读取' : installed ? `卸载 ${item.name}` : `安装 ${item.name}`}
          onClick={installed ? onUninstall : onInstall}
        >
          {installing || uninstalling
            ? <Loader2 size={13} className="spin" />
            : installed
              ? <Trash2 size={13} />
              : <Download size={13} />}
          {installing ? '安装中' : uninstalling ? '卸载中' : installed === undefined ? '状态未知' : installed ? '卸载' : '安装'}
        </button>
      </div>
      <p className="plugin-card-description">{item.description || 'Pi 扩展包'}</p>
      <div className="plugin-card-meta">
        <code>{item.source}</code>
        {formatDownloads(item.downloads) && <span>{formatDownloads(item.downloads)}</span>}
      </div>
      <div className="plugin-card-footer">
        <button type="button" className="plugin-detail-button" onClick={onOpen}>
          <Globe2 size={12} />查看详情
        </button>
        {item.npmUrl && (
          <button type="button" onClick={onOpenNpm} className="plugin-external-link">
            npm <ExternalLink size={11} />
          </button>
        )}
      </div>
      {error && <div className="plugin-card-error">{error}</div>}
    </article>
  )
}
