// Shared plane emitter; widths are in canonical world units before XY scale.
// indices.x is the primitive index; indices.yz encode positive f32 XY scale;
// indices.w is reserved. Rotation precedes scale around position.xy.
struct UiMaterial { position: vec4f, shape: vec4f, glow: vec4f, indices: vec4u }
@group(0) @binding(15) var<uniform> ui_material: UiMaterial;

const UI_GLOW_CORE_GAIN: f32 = 2.2;
const UI_GLOW_HALO_GAIN: f32 = 0.65;

fn ui_rect_distance(q: vec2f, extent: vec2f) -> f32 {
    let d = abs(q)-extent;
    return length(max(d,vec2f(0.0)))+min(max(d.x,d.y),0.0);
}
fn ui_emission_point(xyworld: vec2f) -> vec3f {
    let p = ui_material.position;
    let s = ui_material.shape;
    let g = ui_material.glow;
    let scale = bitcast<vec2f>(ui_material.indices.yz);
    // Reject invalid scale before division, including NaN and infinity.
    if (!all(scale > vec2f(0.0)) || !all(abs(scale) < vec2f(1.0e20)) ||
        !all(abs(p) < vec4f(1.0e20)) || !all(abs(s) < vec4f(1.0e20)) ||
        !all(abs(g) < vec4f(1.0e20)) || !all(abs(xyworld) < vec2f(1.0e20)) ||
        g.w != 1.0 || p.w <= 0.0 || s.z <= 0.0 || g.x <= 0.0 || g.y <= 0.0 ||
        g.z <= 0.0 || s.w <= 0.0) { return vec3f(0.0); }
    let rotation_length = length(s.xy);
    if (rotation_length < 1.0e-6) { return vec3f(0.0); }
    let rot = s.xy/rotation_length;
    let d = (xyworld-p.xy)/scale;
    let q = vec2f(dot(d,rot),dot(d,vec2f(-rot.y,rot.x)));
    let distance = min(ui_rect_distance(q,vec2f(p.w,s.z)),ui_rect_distance(q,vec2f(s.z,p.w)));
    let outside = max(distance,0.0);
    if (outside >= g.z) { return vec3f(0.0); }
    let hot = outside/g.x;
    let wide = outside/g.y;
    let fade = 1.0-smoothstep(g.z*0.75,g.z,outside);
    // The source is the union of the two cross rectangles. Its constant HDR
    // core joins the outward falloff continuously at the actual contour.
    let profile = UI_GLOW_CORE_GAIN*exp(-0.5*hot*hot)
        + UI_GLOW_HALO_GAIN*exp(-0.5*wide*wide);
    let intensity = min(s.w,1.0e4)*profile*fade;
    return vec3f(min(intensity,1.0e4));
}
fn ui_emission_segment(origin: vec3f, direction: vec3f, limit: f32) -> vec3f {
    if (!all(abs(origin) < vec3f(1.0e20)) || !all(abs(direction) < vec3f(1.0e20)) ||
        !(abs(limit) < 1.0e30) || abs(direction.z) <= 1.0e-12) { return vec3f(0.0); }
    let t = (ui_material.position.z-origin.z)/direction.z;
    if (!(t > 0.0001 && t < limit)) { return vec3f(0.0); }
    return ui_emission_point(origin.xy+t*direction.xy);
}
