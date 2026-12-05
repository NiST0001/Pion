// Requires light_support.wgsl. Widths are in canonical world units before XY scale.
// indices.x is the attachment primitive index; indices.yz encode positive f32 XY scale;
// indices.w is the coloured light count. Rotation precedes scale around position.xy.
const UI_EMITTER_PLANE_Z: f32 = 0.495;
// Mixed Oneiron footprint: HDR alpha = tag minus visible composer area;
// reflection alpha carries visible transient area. Both are protected from AA.
const COMPOSER_MIX: f32 = -4.0;
@group(0) @binding(15) var<uniform> ui_material: UiMaterial;
@group(0) @binding(17) var<storage, read> ui_lights: array<UiLight>;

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
