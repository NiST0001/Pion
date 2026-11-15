import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'
const source = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const runtime = text => text.split(/\n\s*#\[cfg\(test\)\]/, 1)[0]

test('light accumulation is bounded linear math, separate from scheduling and presets', () => {
  const field = runtime(source('native/ui/src/effects/light_accumulation.rs'))
  assert.match(field, /MAX_LIGHT_CELLS: usize = 16_384/)
  assert.match(field, /columns\*rows <= MAX_LIGHT_CELLS/)
  assert.match(field, /cell\[channel\] \+=/)
  assert.match(field, /luminance-self\.settings\.threshold/)
  assert.match(field, /linear_to_srgb/)
  assert.match(field, /pitch\*0\.7/)
  assert.doesNotMatch(field, /gpui::|TidalPreset|Instant::now|request_animation_frame|std::(?:fs|env|io|net|process|thread)|shader|paint_/)
  const scene = runtime(source('native/ui/src/effects/scene.rs'))
  assert.match(scene, /light_accumulation:LightAccumulation::default\(\)/)
  assert.match(field, /intensity:0\.0/)
})

test('pure accumulation retains numeric and bounds regression coverage', () => {
  const field = source('native/ui/src/effects/light_accumulation.rs')
  assert.match(field, /fn recurrence_matches_direct_projection_on_long_clipped_axes\(/)
  assert.match(field, /fn grid_and_output_are_bounded_and_invalid_sources_are_ignored\(/)
})
