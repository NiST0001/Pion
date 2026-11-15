import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'

const source = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')
const runtime = text => text.split(/\n\s*#\[cfg\(test\)\]/, 1)[0]

test('curve luminance is pure and modulates samples by normalized arc length', () => {
  const curve = runtime(source('native/ui/src/effects/curve.rs'))
  assert.doesNotMatch(curve, /gpui::|\bTidalPreset\b|std::(?:env|fs|io|net|process|thread|time)|Instant::now|\b(?:spawn|sleep|request_animation_frame)\s*\(/)
  assert.match(curve, /pub struct CurveLuminance\s*\{/)
  for (const field of ['contrast', 'cycles', 'end_fade', 'motion']) assert.match(curve, new RegExp(`pub ${field}:`))
  assert.match(curve, /pub luminance:\s*Option<CurveLuminance>/)
  assert.match(curve, /luminance:\s*None/)
  assert.match(curve, /\*distance\s*\/=\s*length/)
  const samples = curve.slice(curve.lastIndexOf('pub fn samples('))
  assert.match(samples, /self\.track\.samples\(seconds\)/)
  assert.match(samples, /self\.track\.distances\(\)/)
  assert.match(samples, /sample\.energy\s*\*[\s\S]*highlight[\s\S]*\*[\s\S]*luminance/)
})

test('tidal bundles share luminance phase, period and cycles with a small lane offset', () => {
  const tidal = runtime(source('native/ui/src/effects/tidal.rs'))
  const start = tidal.indexOf('for (bundle, count)')
  const lanes = tidal.indexOf('for lane_index', start)
  const end = tidal.indexOf('let particles =', lanes)
  assert.ok(start >= 0 && lanes > start && end > lanes)
  const bundle = tidal.slice(start, lanes)
  const strands = tidal.slice(lanes, end)
  for (const term of ['light_phase', 'light_period', 'light_cycles']) assert.match(bundle, new RegExp(`let ${term}\\s*=`))
  assert.match(strands, /luminance:\s*Some\(CurveLuminance\s*\{/)
  assert.match(strands, /cycles:\s*light_cycles/)
  assert.match(strands, /period:\s*light_period/)
  assert.match(strands, /phase:\s*light_phase\s*\+\s*\(seed\(index,\s*\d+\)\s*-\s*0\.5\)\s*\*\s*0\.4/)
})

test('curve luminance retains geometry and energy regression coverage', () => {
  const curve = source('native/ui/src/effects/curve.rs')
  assert.match(curve, /fn arc_length_modulates_energy_without_changing_geometry\(/)
  assert.match(curve, /fn luminance_is_continuous_at_cycle_wrap_and_finite_for_invalid_inputs\(/)
})
