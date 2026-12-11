struct Params {
    origin: vec2u,
    size: vec2u,
    retired: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var before: texture_2d<f32>;
@group(0) @binding(2) var after: texture_2d<f32>;
@group(0) @binding(3) var guide: texture_2d<f32>;
@group(0) @binding(4) var output_hdr: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn retire(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= params.size) { return; }
    let pixel = id.xy + params.origin;
    let packed = u32(round(fract(textureLoad(guide, vec2i(pixel), 0).w) * 256.0));
    var count = 0u;
    if (params.retired & 1u) != 0u { count += packed % 5u; }
    if (params.retired & 2u) != 0u { count += (packed / 5u) % 5u; }
    let a = textureLoad(after, vec2i(id.xy), 0);
    // An exact no-coverage branch preserves HDR and alpha bit-for-bit.
    if count == 0u { textureStore(output_hdr, vec2i(pixel), a); return; }
    let b = textureLoad(before, vec2i(id.xy), 0);
    let value = b + (a - b) * (1.0 - f32(min(count, 4u)) * 0.25);
    textureStore(output_hdr, vec2i(pixel), value);
}
