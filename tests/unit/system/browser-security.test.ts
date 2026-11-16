import { EventEmitter } from 'node:events'
import { expect, it, vi } from 'vitest'
import { bindBrowserSecurity } from '../../../src/main/browser-security'
import type { BrowserWindow } from 'electron'

vi.mock('electron', () => { throw new Error('guest rejection must not load Electron session APIs') })

it('rejects every webview attach without allocating partitions or mutating caller preferences', () => {
  const host = new EventEmitter()
  const win = { webContents: host } as unknown as BrowserWindow
  bindBrowserSecurity(win)
  bindBrowserSecurity(win)
  expect(host.listenerCount('will-attach-webview')).toBe(1)
  for (const partition of ['pion-browser', 'persist:pion-plugin-store', 'persist:anything', undefined]) {
    const event = { preventDefault: vi.fn() }
    const preferences = { preload: '/untrusted.js', nodeIntegration: true }
    host.emit('will-attach-webview', event, preferences, { partition, src: 'https://pi.dev/packages' })
    expect(event.preventDefault).toHaveBeenCalledOnce()
    expect(preferences).toEqual({ preload: '/untrusted.js', nodeIntegration: true })
  }
})

it('closes any unexpectedly attached guest instead of installing a guest success path', () => {
  const host = new EventEmitter()
  bindBrowserSecurity({ webContents: host } as unknown as BrowserWindow)
  const guest = { isDestroyed: () => false, close: vi.fn() }
  host.emit('did-attach-webview', {}, guest)
  expect(guest.close).toHaveBeenCalledWith({ waitForBeforeUnload: false })
  const destroyed = { isDestroyed: () => true, close: vi.fn() }
  host.emit('did-attach-webview', {}, destroyed)
  expect(destroyed.close).not.toHaveBeenCalled()
})
