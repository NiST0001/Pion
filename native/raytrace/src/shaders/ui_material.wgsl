// Requires light_support.wgsl. Widths are in canonical world units before XY scale.
// indices.x is the attachment primitive index; indices.yz encode positive f32 XY scale;
// indices.w is the coloured light count. Rotation precedes scale around position.xy.
const UI_EMITTER_PLANE_Z: f32 = 0.495;
@group(0) @binding(15) var<uniform> ui_material: UiMaterial;
@group(0) @binding(17) var<storage, read> ui_lights: array<UiLight>;

struct UiAppearance { coating: vec4f, optical: vec4f, extra: vec4f }
struct UiStyle {
    indices: vec4u, // Z: resolve light span width, or 0 for a full table scan.
    light_span_bounds: array<vec4f,4>,
    appearances: array<UiAppearance,4>,
    emission_color: vec4f,
}
@group(0) @binding(18) var<uniform> ui_style: UiStyle;
