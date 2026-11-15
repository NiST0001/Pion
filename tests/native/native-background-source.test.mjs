import { readFileSync, existsSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'

const source = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const exists = path => existsSync(new URL(`../../${path}`, import.meta.url))

test('launcher delegates its sole window and holds both shutdown barriers', () => {
  const main = source('native/gpui/src/main.rs')
  assert.equal((main.match(/window::run_with_preferences\(/g) ?? []).length, 1)
  assert.match(main, /RenderOptions::default\(\), preferences, move \|\|\s*\{\s*close_owner\.borrow_mut\(\)\.request_shutdown\(\)/)
  assert.match(main, /let diagnostic_close = sidecar\.shutdown\(\);\s*let business_close = business_owner\.borrow_mut\(\)\.finish_blocking\(\);\s*diagnostic_close\?;/)
  assert.match(main, /business_close\.map_err[\s\S]*window_result/)
  assert.doesNotMatch(main, /gpui_platform|Background::new|\.open_window\(|\.connect\(/)
  assert.ok(main.indexOf('--jpeg-preview-worker') < main.indexOf('if let Err(error) = run()'))
  assert.match(main, /if probe \{ Preferences::default\(\) \} else \{ Preferences::from_env\(\)\? \}/)
  assert.match(main, /if !probe \{[\s\S]*wayland_preflight\(\)\?/)
  assert.match(main, /paths\.validate\(\)/)
})

test('old graphics modules retire while scene data and owner remain', () => {
  for (const path of ['native/gpui/src/background.rs', 'native/gpui/src/background_controls.rs', 'native/gpui/src/background_parameters.rs', 'native/gpui/src/background_curve_editor.rs', 'native/gpui/src/background_curve_gizmo.rs', 'native/gpui/src/gpu_diagnostics.rs', 'native/ui/src/background.rs', 'native/ui/src/scene_renderer.rs', 'native/ui/src/mesh.rs', 'native/ui/src/glow_renderer.rs', 'native/ui/src/glow_accumulator.rs', 'native/ui/src/shadow_pass_tests.rs', 'native/ui/src/controls/slider.rs']) assert.equal(exists(path), false, path)
  for (const path of ['native/ui/src/effects/tidal.rs', 'native/ui/src/value_range.rs', 'native/gpui/src/read_only_owner.rs', 'native/gpui/src/native_clipboard.rs']) assert.equal(exists(path), true, path)
  assert.doesNotMatch(source('native/ui/src/lib.rs'), /feature\s*=\s*"gpui"|scene_renderer|pub mod background/)
  assert.match(source('native/gpui/Cargo.toml'), /pion-raytrace-lab\s*=\s*\{\s*path\s*=\s*"\.\.\/raytrace"/)
})
