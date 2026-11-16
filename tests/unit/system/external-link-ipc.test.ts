import { expect, it, vi } from 'vitest'
import type { BrowserWindow, IpcMain, IpcMainInvokeEvent } from 'electron'
import { registerWindowIpc } from '../../../src/main/ipc/window'
import { IPC } from '../../../src/shared/ipc'

function harness(available = true) {
  const handlers = new Map<string, Parameters<IpcMain['handle']>[1]>()
  const frame = { detached: false, url: 'file:///app/index.html' }
  const sender = { id: 41, mainFrame: frame, isDestroyed: () => false }
  const event = { sender, senderFrame: frame }
  const win = { webContents: sender, isDestroyed: vi.fn(() => false) }
  const openExternal = vi.fn<(url: string) => Promise<void>>().mockResolvedValue(undefined)
  const owner = { id: 41 as number | undefined }
  registerWindowIpc({
    ipcMain: { handle: (channel, handler) => { handlers.set(channel, handler) }, on: vi.fn() },
    windowFromWebContents: () => win as unknown as BrowserWindow,
    windowEffects: {} as Parameters<typeof registerWindowIpc>[0]['windowEffects'],
    terminals: {} as Parameters<typeof registerWindowIpc>[0]['terminals'],
    getMainWindowId: () => owner.id,
    openExternal: available ? openExternal : undefined
  })
  return { event, owner, win, openExternal,
    invoke: (url: unknown) => handlers.get(IPC.OpenExternalLink)!(event as unknown as IpcMainInvokeEvent, url) }
}

it('awaits the injected system request, without interpreting success as browser lifetime', async () => {
  const h = harness()
  let finish!: () => void
  h.openExternal.mockReturnValue(new Promise<void>(resolve => { finish = resolve }))
  let settled = false
  const request = Promise.resolve(h.invoke('https://example.test')).then(() => { settled = true })
  await Promise.resolve()
  expect(settled).toBe(false)
  expect(h.openExternal).toHaveBeenCalledExactlyOnceWith('https://example.test')
  finish()
  await request
  expect(settled).toBe(true)
})

it.each(['file:///tmp/a', 'javascript:alert(1)', 'https://u:p@example.test',
  'https://example.test/' + '界'.repeat(3000), { url: 'https://example.test', owner: 41 }])('rejects invalid payloads before dispatch: %s', async value => {
  const h = harness()
  await expect(h.invoke(value)).rejects.toThrow('外链地址无效')
  expect(h.openExternal).not.toHaveBeenCalled()
})

it('requires the captured live main frame and real window before dispatch', async () => {
  const h = harness()
  h.event.senderFrame = { detached: false, url: 'file:///app/index.html' }
  await expect(h.invoke('https://example.test')).rejects.toThrow('所属主窗口的活主帧')
  h.event.senderFrame = h.event.sender.mainFrame
  h.win.isDestroyed.mockReturnValue(true)
  await expect(h.invoke('https://example.test')).rejects.toThrow('所属窗口已失效')
  expect(h.openExternal).not.toHaveBeenCalled()
})

it.each(['frame', 'url', 'window', 'owner'])('rejects late completion after %s retirement', async change => {
  const h = harness()
  let finish!: () => void
  h.openExternal.mockReturnValue(new Promise<void>(resolve => { finish = resolve }))
  const request = h.invoke('https://example.test')
  if (change === 'frame') h.event.sender.mainFrame = { detached: false, url: h.event.senderFrame.url }
  if (change === 'url') h.event.senderFrame.url = 'file:///app/other.html'
  if (change === 'window') h.win.isDestroyed.mockReturnValue(true)
  if (change === 'owner') h.owner.id = 42
  finish()
  await expect(request).rejects.toThrow()
  expect(h.openExternal).toHaveBeenCalledTimes(1)
})

it('fails visibly without an injected port and sanitizes helper errors', async () => {
  const unavailable = harness(false)
  await expect(unavailable.invoke('https://example.test')).rejects.toThrow('外链服务不可用')
  expect(unavailable.openExternal).not.toHaveBeenCalled()
  const h = harness()
  h.openExternal.mockRejectedValue(new Error('sensitive URL or stderr'))
  await expect(h.invoke('https://example.test')).rejects.toThrow('系统浏览器打开失败，可复制链接后手动打开')
})
