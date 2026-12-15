import { readFileSync, existsSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'

const source = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const exists = path => existsSync(new URL(`../../${path}`, import.meta.url))

test('launcher delegates its sole window and holds both shutdown barriers', () => {
  const main = source('native/gpui/src/main.rs')
  assert.equal((main.match(/\bglass_window::run_with_preferences\(/g) ?? []).length, 1)
  assert.match(main, /let render_options = launch_render_options\(probe,/)
  assert.match(main, /options\.glass_reflections = flag\(GLASS_REFLECTIONS_ENV, options\.glass_reflections\);[\s\S]*?options\.ui_lights = flag\(UI_LIGHTS_ENV, options\.ui_lights\);/)
  assert.doesNotMatch(main, /ReflectionQuality|reflection_quality|frost_sampling|screen_glass/)
  assert.match(main, /glass_window::run_with_preferences\(render_options, preferences,[\s\S]*?move \|\|\s*\{\s*close_owner\.borrow_mut\(\)\.request_shutdown\(\)/)
  assert.match(main, /business_owner\.borrow_mut\(\)\.request_shutdown\(\);\s*(?:\/\/[^\n]*\n\s*)*let diagnostic_close/)
  assert.match(main, /let diagnostic_close = sidecar\.shutdown\(\);\s*let business_close = business_owner\.borrow_mut\(\)\.finish_blocking\(\);\s*diagnostic_close\?;/)
  assert.match(main, /business_close\.map_err[\s\S]*window_result/)
  assert.doesNotMatch(main, /gpui_platform|Background::new|\.open_window\(|\.connect\(/)
  assert.ok(main.indexOf('--jpeg-preview-worker') < main.indexOf('if let Err(error) = run()'))
  assert.match(main, /if probe \{ Preferences::default\(\) \} else \{ Preferences::from_env\(\)\? \}/)
  assert.match(main, /if !probe \{[\s\S]*wayland_preflight\(\)\?/)
  assert.match(main, /paths\.validate\(\)/)
})

test('window controls keep gesture rollback without retired optical selectors or Post reservations', () => {
  for (const path of [
    'native/raytrace/src/panel.rs', 'native/raytrace/src/panel_layout.rs',
    'native/raytrace/src/control_spec.rs', 'native/raytrace/src/appearance.rs',
    'native/raytrace/src/renderer/settings.rs', 'native/gpui/src/glass_window/graphics_settings.rs',
    'native/gpui/src/glass_window.rs', 'native/gpui/src/glass_window/startup.rs'
  ]) assert.doesNotMatch(source(path), /FrostSampling|frost_sampling|screen_glass|reflection_quality|PostFrostAdmission|preflight_panel_edit|begin_panel_drag|end_panel_drag|后模糊/, path)
  for (const path of ['main.rs', 'window.rs', 'panel_gpu.rs', 'shaders/panel.wgsl']) {
    assert.equal(exists('native/raytrace/src/' + path), false, path)
  }
  const window = source('native/gpui/src/glass_window.rs')
  assert.match(window, /drag_snapshot\.take\(\)/)
  assert.match(window, /restore_settings\(&before\)/)
  assert.match(window, /finish_panel_drag\(false\)/)
  assert.match(source('native/gpui/src/glass_window/keyboard.rs'), /destination_section\(Destination::Appearance\)/)
  assert.doesNotMatch(source('native/raytrace/src/renderer.rs'), /PanelDraw|PanelGpu|render_overlay|wgpu::Surface</)
})

test('window startup preserves the explicit forced-colors choice for both the editor and material', () => {
  const view = source('native/gpui/src/glass_window.rs')
  const frame = source('native/gpui/src/glass_window/graphics_frame.rs')
  const startup = source('native/gpui/src/glass_window/startup.rs')
  for (const part of [view, frame, startup, ...['frame_clock', 'replay_layout', 'root_render', 'navigation', 'subscriptions', 'owner_pump'].map(name =>
    source(`native/gpui/src/glass_window/${name}.rs`))]) {
    assert.doesNotMatch(part, /\bpreferences\.forced_colors\s*=(?![=>])/)
  }
  assert.match(view, /MainView::new\([^)]*preferences\.forced_colors,/)
  assert.match(frame, /if frame\.phase == FramePhase::Underlay && self\.renderer\.is_none\(\) && self\.error\.is_none\(\) \{\s*self\.build_first_underlay\(frame\)\?;/)
  assert.match(startup, /if self\.preferences\.forced_colors \{\s*pollster::block_on\(Renderer::new_shared_forced_colors\([\s\S]*?\} else \{\s*pollster::block_on\(Renderer::new_shared_with_loss\(/)
  assert.match(frame, /if material && !state\.reported_frame \{[\s\S]*?frame\.after_present\(move \|\| startup::after_material_present\(/)
})

test('old GPUI graphics modules retire while pure effects and window owners remain', () => {
  for (const path of ['native/gpui/src/background.rs', 'native/gpui/src/background_controls.rs', 'native/gpui/src/background_parameters.rs', 'native/gpui/src/background_curve_editor.rs', 'native/gpui/src/background_curve_gizmo.rs', 'native/gpui/src/gpu_diagnostics.rs', 'native/ui/src/background.rs', 'native/ui/src/scene_renderer.rs', 'native/ui/src/mesh.rs', 'native/ui/src/glow_renderer.rs', 'native/ui/src/glow_accumulator.rs', 'native/ui/src/shadow_pass_tests.rs', 'native/ui/src/controls/slider.rs']) assert.equal(exists(path), false, path)
  for (const path of ['native/ui/src/effects/tidal.rs', 'native/ui/src/value_range.rs', 'native/gpui/src/read_only_owner.rs', 'native/gpui/src/native_clipboard.rs']) assert.equal(exists(path), true, path)
  assert.doesNotMatch(source('native/ui/src/lib.rs'), /feature\s*=\s*"gpui"|scene_renderer|pub mod background/)
  assert.match(source('native/gpui/Cargo.toml'), /pion-raytrace-lab\s*=\s*\{\s*path\s*=\s*"\.\.\/raytrace"/)
})

test('retired background raster, volume fog and point Bloom have no raytrace sources or timing stages', () => {
  const root = 'native/raytrace/src'
  for (const file of [
    'background.rs', 'dot_bloom.rs', 'volume.rs', 'fog_flow.rs', 'fog_flow_clock.rs', 'fog_flow_gpu_tests.rs',
    'shaders/background.wgsl', 'shaders/dot_bloom.wgsl', 'shaders/fog_flow.wgsl', 'shaders/fog_prefix.wgsl'
  ]) assert.equal(exists(`${root}/${file}`), false, file)
  assert.doesNotMatch(source(`${root}/gpu_timings.rs`), /"(?:background_raster|fog_advect|fog_compose|fog_prefix|dot_bloom)"/)
})
