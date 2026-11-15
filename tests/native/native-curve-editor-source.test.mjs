import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'

const source = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8')

test('pure Bezier and curve data retain geometry, metadata and shared track identity', () => {
  const bezier = source('native/ui/src/effects/bezier.rs')
  const curve = source('native/ui/src/effects/curve.rs')
  const tidal = source('native/ui/src/effects/tidal.rs')
  const particle = source('native/ui/src/effects/particle.rs')
  for (const text of [bezier, curve, particle]) assert.doesNotMatch(text, /gpui::|Instant::now|std::(?:env|fs|process|time)|request_animation_frame/)
  assert.match(bezier, /pub enum HandleMode \{ Free, Aligned, Vector, Automatic \}/)
  assert.match(curve, /pub fn with_positions\(&self, positions: &\[Point\]\)/)
  assert.match(curve, /CurveNode \{ position, \.\.node \}/)
  assert.match(curve, /fn positions_preserve_metadata_and_original_arc\(/)
  assert.match(tidal, /BezierSpline::from_cubics\(&controls\)[\s\S]*?CurveTrack::new\(nodes, Cycle \{ period, phase \}\)[\s\S]*?with_bezier_guide\(guide\)/)
  assert.match(particle, /AlongCurve \{ track: Arc<CurveTrack>/)
  assert.match(tidal, /Arc::ptr_eq\(track, &ribbons\[index\]\.track\)/)
})
