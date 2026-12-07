struct Params {
    crop_origin: vec2u,
    encode_srgb: u32,
    foreground_id: u32,
    atlas_y: u32,
    pad0: u32,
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
    let key = textureLoad(hdr, pixel, 0).w;
    var remaining = 0.0;
    let owner = textureLoad(guide, pixel, 0).w;
    // The integer part still reports the center receiver. A foreground source,
    // or Composer replay through Raised, marks the area already in the underlay.
    let coverage = 2.0 * fract(owner);
    if coverage > 0.0 && coverage <= 1.0 {
        remaining = 1.0 - coverage;
    } else if params.foreground_id != 0u { discard; }
    else if key >= -5.0 && key <= -4.0 {
        let composer = -4.0 - key;
        if composer == 0.0 { discard; }
        // T already integrates both the refracted composer taps and the sharp
        // wallpaper taps. Only the share owned by a different glass still needs
        // ordinary GPUI paint. R.rgb and the direct-light result are untouched.
        remaining = min(1.0 - composer, textureLoad(reflected, pixel, 0).a);
    } else if owner != 3000.0 { discard; }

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
