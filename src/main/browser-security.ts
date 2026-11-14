import type { BrowserWindow } from 'electron'

const bound = new WeakSet<BrowserWindow>()

/** Electron comparison host: reject every guest without opening any session. */
export function bindBrowserSecurity(win: BrowserWindow): void {
  if (bound.has(win)) return
  bound.add(win)
  win.webContents.on('will-attach-webview', (event) => event.preventDefault())
  // Defensive cleanup if an unexpected guest reaches the post-attach event.
  win.webContents.on('did-attach-webview', (_event, guest) => {
    if (!guest.isDestroyed()) guest.close({ waitForBeforeUnload: false })
  })
}
