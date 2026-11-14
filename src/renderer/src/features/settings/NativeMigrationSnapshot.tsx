import { useState } from 'react'
import { captureRendererMigrationSnapshot } from '../../utils/nativeMigrationSnapshot'
export function NativeMigrationSnapshot() {
  const [snapshot, setSnapshot] = useState('')
  const [error, setError] = useState('')
  return <div className="settings-section">
    <div className="settings-section-title">原生迁移显示快照</div>
    <p className="setting-desc">显式导出布局、阅读和显示偏好；旧缓存保持原样。JSON 可手动保存并交离线迁移工具。会话、账本、凭据及浏览器数据独立处理。</p>
    <button type="button" className="ghost-button" onClick={() => {
      try { setSnapshot(JSON.stringify(captureRendererMigrationSnapshot(localStorage, location.href.split(/[?#]/)[0]), null, 2)); setError('') }
      catch { setError('显示快照读取失败，原缓存和上次成功快照保留。') }
    }}>生成只读显示快照</button>
    {error && <p className="settings-inline-error" role="alert">{error}</p>}
    {snapshot && <textarea className="setting-input" rows={8} readOnly aria-label="原生迁移显示快照 JSON" value={snapshot} />}
  </div>
}
