import { readFileSync, existsSync, readdirSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'

const source = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

test('window mounts only the background and preserves both shutdown barriers', () => {
  const main = source('native/gpui/src/main.rs')
  assert.equal((main.match(/cx\.open_window\(/g) ?? []).length, 1)
  assert.match(main, /\|window, cx\| cx\.new\(\|cx\| Background::new\(window, cx, preferences\)\)/)
  assert.doesNotMatch(main, /\b(?:ReadOnlyView|Composer|Shell|InputState)\b|\b(?:owner|business_owner|gui_owner)\.borrow_mut\(\)\.connect\(/)
  assert.match(main, /quit_owner\.borrow_mut\(\)\.request_shutdown\(\)/)
  assert.match(main, /owner\.is_pending\(\)/)
  assert.match(main, /let diagnostic_close = sidecar\.shutdown\(\);\s*let business_close = business_owner\.borrow_mut\(\)\.finish_blocking\(\);\s*diagnostic_close\?;/)
  assert.match(main, /business_close\.map_err/)
})

test('composable scenes keep rendering separate from presets, host motion and business', () => {
  const app = source('native/gpui/src/background.rs')
  const ui = source('native/ui/src/background.rs')
  const renderer = source('native/ui/src/scene_renderer.rs')
  const appearance = source('native/ui/src/effects/appearance.rs')
  assert.match(app, /scene: Arc<BackgroundScene>/)
  assert.match(app, /scene: Arc::new\(TidalPreset \{/)
  assert.equal((app.match(/\.build\(\)/g) ?? []).length, 1)
  assert.match(app, /self\.clock\.advance\(self\.origin\.elapsed\(\), running\)/)
  assert.match(app, /cx\.observe_window_visibility/)
  assert.match(app, /window\.is_visible\(\) && !cx\.reduce_motion\(\) && !self\.preferences\.forced_colors/)
  assert.match(app, /if running \{ window\.request_animation_frame\(\); \}/)
  assert.match(app, /if self\.preferences\.forced_colors \{\s*return pion_ui::background::background\(0x000000\);/)
  assert.match(app, /pion_ui::background::scene_background\(self\.scene\.clone\(\), elapsed\)/)
  assert.match(ui, /SceneRenderer::paint\(scene\.frame\(elapsed_seconds\), bounds, window\)/)
  assert.match(ui, /div\(\)\.size_full\(\)\.bg\(rgb\(base_rgb\)\)/)
  assert.match(renderer, /window\.with_content_mask\(Some\(ContentMask \{ bounds \}\)/)
  assert.match(appearance, /derive_glow\(self\.color, self\.emission\)/)
  assert.match(renderer, /Viewport::new\(scene\.design/)
  assert.match(renderer, /window\.paint_drop_shadows/)
  assert.doesNotMatch(ui + renderer, /\b(?:TidalPreset|TidalField|Palette|Channel|SPINES|LIGHTS)\b/)
  assert.ok(renderer.indexOf('bloom.paint(window)') > renderer.lastIndexOf('LayerContent::Particles'))
  for (const name of ['appearance', 'curve', 'fog', 'geometry', 'glow', 'light', 'motion', 'particle', 'scene']) {
    const model = source(`native/ui/src/effects/${name}.rs`)
    assert.doesNotMatch(model, /gpui::|Instant::now|std::(?:env|fs|process)|\bTidalPreset\b/)
  }
  const mesh = source('native/ui/src/mesh.rs')
  assert.match(mesh, /path\.push_triangle/)
  assert.match(mesh, /path\.curve_to/)
  assert.doesNotMatch(ui + renderer + mesh, /PathBuilder|FillTessellator|StrokeTessellator/)
  assert.doesNotMatch(ui + renderer, /window\.paint_quad/)
  assert.doesNotMatch(ui + renderer, /request_animation_frame|Instant::now|std::env/)
  for (const text of [app, ui, renderer]) {
    assert.doesNotMatch(text, /\.on_(?:click|mouse|key)|\b(?:Button|InputState|TextareaState)\b|\.(?:timer|opacity)\s*\(|\b(?:asset|connect|spawn|read|write)\s*\(/i)
    assert.doesNotMatch(text, /\.child(?:ren)?\s*\(\s*["'`]|\.text_(?:size|color)\s*\(/)
  }
  const launcher = source('scripts/dev-native.mjs')
  for (const name of ['PION_NATIVE_REDUCED_MOTION', 'PION_NATIVE_FORCED_COLORS', 'PION_NATIVE_BACKGROUND_DIAGNOSTICS']) {
    assert.ok(app.includes(`flag("${name}")`))
    assert.ok(launcher.includes(`'${name}'`))
  }
})

test('retired view files are absent while core and probes remain', () => {
  const directory = new URL('../../native/gpui/src/', import.meta.url)
  const renderers = readdirSync(directory).filter(name => name.endsWith('.rs')
    && /impl\s+(?:gpui::)?Render\s+for\s+/.test(readFileSync(new URL(name, directory), 'utf8')))
  assert.deepEqual(renderers, ['background.rs'])
  for (const path of ['read_only_view.rs', 'shell.rs', 'composer.rs', 'history_pane.rs', 'business_workbench.rs', 'workspace_conversation.rs']) {
    assert.equal(existsSync(new URL(`../../native/gpui/src/${path}`, import.meta.url)), false, path)
  }
  for (const path of ['read_only_owner.rs', 'agent_client.rs', 'pending_navigation.rs', 'bin/p3-history-probe.rs']) {
    assert.equal(existsSync(new URL(`../../native/gpui/src/${path}`, import.meta.url)), true, path)
  }
})
