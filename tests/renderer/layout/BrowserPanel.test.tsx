import { existsSync, readFileSync } from 'node:fs'
import { expect, it } from 'vitest'

it('removes browser hosts, menus, styles and JSX guest declarations from the React comparison UI', () => {
  for (const path of ['src/renderer/src/features/browser/BrowserPanel.tsx',
    'src/renderer/src/features/browser/BrowserNavigationContext.ts', 'src/renderer/src/styles/browser.css']) {
    expect(existsSync(path)).toBe(false)
  }
  const app = readFileSync('src/renderer/src/App.tsx', 'utf8')
  expect(app).not.toMatch(/BrowserPanel|BrowserNavigationContext|browserOpen|dock-browser|浏览器/)
  const env = readFileSync('src/renderer/src/env.d.ts', 'utf8')
  expect(env).not.toContain('webview')
  expect(readFileSync('src/renderer/src/styles.css', 'utf8')).not.toContain('styles/browser.css')
  expect(readFileSync('src/renderer/src/features/capabilities/PluginStoreModal.tsx', 'utf8'))
    .not.toMatch(/<webview|plugin-store-browser|webviewRef|setView\('browser'\)/)
})
