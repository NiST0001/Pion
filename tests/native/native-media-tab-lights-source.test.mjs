import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'

const source = path => readFileSync(new URL(`../../native/gpui/src/${path}`, import.meta.url), 'utf8')

test('explicit media keeps a visible selected title when the host disables lamp 9000', () => {
  const root = source('glass_window/root_render.rs')
  const topbar = source('topbar.rs')
  assert.match(root, /self\.topbar\.update\(cx, \|view, cx\| \{\s*view\.set_window_chrome\(window_chrome, cx\);\s*view\.set_ui_lights_enabled\(ui_lights, cx\);/)
  assert.match(topbar, /let media_lamp = self\.ui_lights && !forced && !oneiron;/)
  assert.match(topbar, /if !settings && media_lamp \{\s*state\.lights\.extend\(project\(&slots\.map\(slot\)\[\.\.count\], position\)\.lamp\(glass, clip_x\)\);/)
  assert.match(topbar, /let media_text_selection = !self\.ui_lights && !forced && !oneiron;/)
  assert.match(topbar, /let selected = !settings && current && \(!oneiron/)
  assert.match(topbar, /if media_text_selection && selected \{\s*oneiron::selected_title_ink\(base_ink, 0\.8\)/)
})
