struct Params {
    crop_origin: vec2u,
    encode_srgb: u32,
    foreground_id: u32,
    atlas_y: u32,
    source_band: u32,
    pad1: u32,
    pad2: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var before_transcript: texture_2d<f32>;
@group(0) @binding(2) var after_transcript: texture_2d<f32>;
@group(0) @binding(3) var hdr: texture_2d<f32>;
@group(0) @binding(4) var guide: texture_2d<f32>;
@group(0) @binding(5) var reflected: texture_2d<f32>;

@vertex
fn vs_glass(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4f {
    let positions = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return vec4f(positions[vertex], 0.0, 1.0);
}

@fragment
fn fs_glass(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let pixel = vec2i(position.xy);
    let owner = textureLoad(guide, pixel, 0).w;
    // The three base-five digits carry independent 2x2 coverage counts.
    // Composer (1) and Sidebar (8) use the Lower digit in disjoint crops.
    let packed = u32(round(256.0 * fract(owner)));
    var divisor = 1u;
    if params.source_band == 2u { divisor = 5u; }
    if params.source_band == 4u { divisor = 25u; }
    let count = (packed / divisor) % 5u;
    if count == 0u { discard; }
    let remaining = 1.0 - f32(count) * 0.25;

    let p = pixel - vec2i(params.crop_origin) + vec2i(0, i32(params.atlas_y));
    let before = textureLoad(before_transcript, p, 0);
    let after = textureLoad(after_transcript, p, 0);
    if before.a != 1.0 || after.a != 1.0 || all(before.rgb == after.rgb) { discard; }

    // The underlay already contains the resolved optics. Remove just the
    // covered part of the ordinary, sharp span, and leave alpha untouched.
    let rgb = before.rgb + remaining * (after.rgb - before.rgb);
    // Snapshot views decode to display-linear; raw attachments need one encode.
    if params.encode_srgb != 0u {
        return vec4f(select(1.055 * pow(max(rgb, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055,
            12.92 * rgb, rgb <= vec3f(0.0031308)), 1.0);
    }
    return vec4f(rgb, 1.0);
}
