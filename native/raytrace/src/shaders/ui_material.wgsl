// Requires light_support.wgsl. Widths are in canonical world units before XY scale.
// indices.x is the attachment primitive index; indices.yz encode positive f32 XY scale;
// indices.w is the coloured light count. Rotation precedes scale around position.xy.
const UI_EMITTER_PLANE_Z: f32 = 0.495;
// Mixed Oneiron footprint: HDR alpha = tag minus visible composer area;
// reflection alpha carries visible transient area. Both are protected from AA.
const COMPOSER_MIX: f32 = -4.0;
@group(0) @binding(15) var<uniform> ui_material: UiMaterial;
@group(0) @binding(17) var<storage, read> ui_lights: array<UiLight>;

// Real sources occupy [0, N); trailing blocks store sixteen attenuation lanes.
fn ui_light_attenuation(id: u32) -> f32 {
    let block = ui_lights[ui_material.indices.w + id / 16u];
    let lane = id % 16u;
    if (lane < 4u) { return block.position[lane]; }
    if (lane < 8u) { return block.shape[lane - 4u]; }
    if (lane < 12u) { return block.color[lane - 8u]; }
    return block.params[lane - 12u];
}

fn ui_light_distance_gain(attenuation: f32, offset: vec2f, gap: f32, logical_pixel: f32) -> f32 {
    if (attenuation == 0.0) { return 1.0; }
    let distance = vec3f(offset, gap) / (100.0 * logical_pixel);
    let curve = 1.0 + abs(attenuation) * dot(distance, distance);
    return select(curve, 1.0 / curve, attenuation > 0.0);
}

struct UiAppearance { coating: vec4f, optical: vec4f, extra: vec4f }
struct UiStyle {
    // Z: resolve span width (0 = full table). W: certified small-table count + 1 (0 = off).
    indices: vec4u,
    // Resolve span boxes, or one small-table lamp receiver box at [0].
    light_span_bounds: array<vec4f,4>,
    appearances: array<UiAppearance,4>,
    emission_color: vec4f,
}
@group(0) @binding(18) var<uniform> ui_style: UiStyle;
