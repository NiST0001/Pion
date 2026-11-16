// @vitest-environment jsdom
import '@testing-library/jest-dom/vitest'
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import { PluginStoreModal } from '../../../src/renderer/src/features/capabilities/PluginStoreModal'

const item = { name: 'Example', description: 'Example extension', type: 'extension', source: 'npm:example@2', packageUrl: 'https://pi.dev/packages/example' }
function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>((done) => { resolve = done })
  return { promise, resolve }
}
function setup() {
  const api = {
    getPluginCatalog: vi.fn().mockResolvedValue([item]),
    getInstalledPlugins: vi.fn().mockResolvedValue([]),
    installPlugin: vi.fn().mockResolvedValue(undefined),
    uninstallPlugin: vi.fn().mockResolvedValue(undefined),
    openExternalLink: vi.fn().mockResolvedValue(undefined)
  }
  Object.defineProperty(window, 'pion', { configurable: true, value: api })
  return api
}
function card() { return screen.getByText('Example').closest('article')! }
async function ready() { await screen.findByText('已安装状态已读取') }
afterEach(() => { cleanup(); vi.restoreAllMocks() })

it('keeps literal versioned sources separate and marks preserved lists stale after read failure', async () => {
  const api = setup()
  api.getInstalledPlugins.mockResolvedValue(['npm:example@1'])
  render(<PluginStoreModal open onClose={vi.fn()} />)
  await ready()
  expect(within(card()).getByRole('button', { name: '安装 Example' })).toBeEnabled()
  expect(screen.getByText('npm:example@1')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: '已安装' }))
  expect(screen.queryByText('Example')).not.toBeInTheDocument()
  expect(screen.getByText('npm:example@1')).toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: '全部' }))
  api.getInstalledPlugins.mockRejectedValue(new Error('installed read failed'))
  fireEvent.click(screen.getByRole('button', { name: '刷新已安装状态' }))
  expect(await screen.findByRole('alert')).toHaveTextContent('installed read failed')
  expect(screen.getByText('npm:example@1')).toBeInTheDocument()
  expect(screen.getByRole('button', { name: '已安装' })).toBeDisabled()
  expect(screen.getByRole('button', { name: '未安装' })).toBeDisabled()
  expect(within(card()).getByRole('button', { name: '已安装状态待重新读取' })).toBeDisabled()
  api.getInstalledPlugins.mockResolvedValue([])
  fireEvent.click(screen.getByRole('button', { name: '刷新已安装状态' }))
  await ready()
  expect(screen.queryByText('npm:example@1')).not.toBeInTheDocument()
})

it('requires explicit exact-source risk confirmation and separates completed mutation from failed read', async () => {
  const api = setup()
  render(<PluginStoreModal open onClose={vi.fn()} />)
  await ready()
  fireEvent.click(within(card()).getByRole('button', { name: '安装 Example' }))
  const confirmation = screen.getByRole('alertdialog')
  expect(confirmation).toHaveTextContent('npm:example@2')
  expect(confirmation).toHaveTextContent('用户级包配置（项目级暂未接入）')
  expect(confirmation).toHaveTextContent('第三方代码风险')
  expect(api.installPlugin).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: '取消' }))
  expect(api.installPlugin).not.toHaveBeenCalled()
  fireEvent.click(within(card()).getByRole('button', { name: '安装 Example' }))
  api.getInstalledPlugins.mockRejectedValue(new Error('read unavailable'))
  fireEvent.click(screen.getByRole('button', { name: '确认安装' }))
  await screen.findByText('Example：操作已完成，已安装状态待重新读取')
  await screen.findByRole('alert')
  expect(api.installPlugin).toHaveBeenCalledExactlyOnceWith('npm:example@2')
  expect(within(card()).getByRole('button', { name: '已安装状态待重新读取' })).toBeDisabled()
})

it('retains uninstall source on failed read and reports mutation API failure without inventing status', async () => {
  const api = setup()
  api.getInstalledPlugins.mockResolvedValue([item.source])
  render(<PluginStoreModal open onClose={vi.fn()} />)
  await ready()
  fireEvent.click(within(card()).getByRole('button', { name: '卸载 Example' }))
  expect(screen.getByRole('alertdialog')).toHaveTextContent(item.source)
  api.getInstalledPlugins.mockRejectedValue(new Error('read failed'))
  fireEvent.click(screen.getByRole('button', { name: '确认卸载' }))
  await screen.findByRole('alert')
  expect(api.uninstallPlugin).toHaveBeenCalledExactlyOnceWith(item.source)
  expect(screen.getByText(item.source)).toBeInTheDocument()
  expect(screen.getByText('Example：操作已完成，已安装状态待重新读取')).toBeInTheDocument()
  fireEvent.change(screen.getByLabelText('插件安装源'), { target: { value: 'npm:manual@1' } })
  api.installPlugin.mockRejectedValue(new Error('manager denied'))
  fireEvent.click(screen.getByRole('button', { name: '安装', exact: true }))
  fireEvent.click(screen.getByRole('button', { name: '确认安装' }))
  await screen.findByText('npm:manual@1：manager denied')
  expect(screen.getByLabelText('插件安装源')).toHaveValue('npm:manual@1')
})

it('retires old confirmations and receipts across close/reopen while the real mutation retains its slot', async () => {
  const api = setup()
  const pending = deferred<void>()
  const view = render(<PluginStoreModal open onClose={vi.fn()} />)
  await ready()
  fireEvent.change(screen.getByLabelText('插件安装源'), { target: { value: 'npm:manual@1' } })
  fireEvent.click(screen.getByRole('button', { name: '安装', exact: true }))
  view.rerender(<PluginStoreModal open={false} onClose={vi.fn()} />)
  view.rerender(<PluginStoreModal open onClose={vi.fn()} />)
  await ready()
  expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument()
  expect(screen.getByLabelText('插件安装源')).toHaveValue('npm:manual@1')
  api.installPlugin.mockReturnValue(pending.promise)
  fireEvent.click(screen.getByRole('button', { name: '安装', exact: true }))
  fireEvent.click(screen.getByRole('button', { name: '确认安装' }))
  view.rerender(<PluginStoreModal open={false} onClose={vi.fn()} />)
  view.rerender(<PluginStoreModal open onClose={vi.fn()} />)
  expect(screen.getByRole('button', { name: '安装', exact: true })).toBeDisabled()
  const reads = api.getInstalledPlugins.mock.calls.length
  await act(async () => { pending.resolve(); await pending.promise })
  expect(api.getInstalledPlugins).toHaveBeenCalledTimes(reads)
  expect(screen.queryByText(/操作已完成/)).not.toBeInTheDocument()
  expect(api.installPlugin).toHaveBeenCalledTimes(1)
  await waitFor(() => expect(screen.getByRole('button', { name: '刷新已安装状态' })).toBeEnabled())
  fireEvent.click(screen.getByRole('button', { name: '刷新已安装状态' }))
  await ready()
})

it('releases the mutation slot after a retired post-operation read without leaving refresh stuck', async () => {
  const api = setup()
  const pendingRead = deferred<string[]>()
  const view = render(<PluginStoreModal open onClose={vi.fn()} />)
  await ready()
  api.getInstalledPlugins.mockReturnValueOnce(pendingRead.promise)
  fireEvent.click(within(card()).getByRole('button', { name: '安装 Example' }))
  fireEvent.click(screen.getByRole('button', { name: '确认安装' }))
  await screen.findByText('Example：操作已完成，已安装状态待重新读取')
  view.rerender(<PluginStoreModal open={false} onClose={vi.fn()} />)
  view.rerender(<PluginStoreModal open onClose={vi.fn()} />)
  await act(async () => { pendingRead.resolve([item.source]); await pendingRead.promise })
  await waitFor(() => expect(screen.getByRole('button', { name: '刷新已安装状态' })).toBeEnabled())
  expect(within(card()).getByRole('button', { name: '已安装状态待重新读取' })).toBeDisabled()
  fireEvent.click(screen.getByRole('button', { name: '刷新已安装状态' }))
  await ready()
})

it('preserves successful catalog after refresh failure and ignores retired reads', async () => {
  const api = setup()
  const view = render(<PluginStoreModal open onClose={vi.fn()} />)
  await ready()
  api.getPluginCatalog.mockRejectedValueOnce(new Error('catalog offline'))
  fireEvent.click(screen.getByRole('button', { name: '重新加载插件目录' }))
  await screen.findByText(/catalog offline/)
  expect(screen.getByText('Example')).toBeInTheDocument()
  const pending = deferred<string[]>()
  api.getInstalledPlugins.mockReturnValueOnce(pending.promise)
  fireEvent.click(screen.getByRole('button', { name: '刷新已安装状态' }))
  view.rerender(<PluginStoreModal open={false} onClose={vi.fn()} />)
  view.rerender(<PluginStoreModal open onClose={vi.fn()} />)
  await ready()
  await act(async () => { pending.resolve(['npm:retired@1']); await pending.promise })
  expect(screen.queryByText('npm:retired@1')).not.toBeInTheDocument()
})
