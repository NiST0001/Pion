// @vitest-environment jsdom
import '@testing-library/jest-dom/vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { PluginStoreModal } from '../../../src/renderer/src/features/capabilities/PluginStoreModal'

const item = { name: 'Example', description: 'Example extension', type: 'extension', source: 'npm:example',
  packageUrl: 'https://pi.dev/packages/example', npmUrl: 'https://www.npmjs.com/package/example' }
afterEach(() => { cleanup(); vi.restoreAllMocks() })

it('keeps catalog/manual/installed React views and dispatches detail/npm links only on explicit clicks', async () => {
  const api = { getPluginCatalog: vi.fn().mockResolvedValue([item]), getInstalledPlugins: vi.fn().mockResolvedValue([]),
    openExternalLink: vi.fn().mockResolvedValue(undefined) }
  Object.defineProperty(window, 'pion', { configurable: true, value: api })
  const view = render(<PluginStoreModal open onClose={vi.fn()} />)
  await screen.findByText('Example')
  expect(view.container.querySelector('webview')).toBeNull()
  expect(screen.getByLabelText('插件安装源')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: '已安装' })).toBeInTheDocument()
  expect(api.openExternalLink).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: '查看详情' }))
  expect(api.openExternalLink).toHaveBeenCalledWith(item.packageUrl)
  fireEvent.click(screen.getByRole('button', { name: 'npm' }))
  expect(api.openExternalLink).toHaveBeenLastCalledWith(item.npmUrl)
})

it('reports system-link failure and rejects unsafe catalog links without guest fallback', async () => {
  const api = { getPluginCatalog: vi.fn().mockResolvedValue([{ ...item, npmUrl: 'javascript:alert(1)' }]),
    getInstalledPlugins: vi.fn().mockResolvedValue([]), openExternalLink: vi.fn().mockRejectedValue(new Error('OpenURI failed')) }
  Object.defineProperty(window, 'pion', { configurable: true, value: api })
  const view = render(<PluginStoreModal open onClose={vi.fn()} />)
  await screen.findByText('Example')
  fireEvent.click(screen.getByRole('button', { name: '查看详情' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('OpenURI failed')
  fireEvent.click(screen.getByRole('button', { name: 'npm' }))
  expect(screen.getByRole('alert')).toHaveTextContent('链接无效')
  expect(api.openExternalLink).toHaveBeenCalledTimes(1)
  expect(view.container.querySelector('webview')).toBeNull()
})
