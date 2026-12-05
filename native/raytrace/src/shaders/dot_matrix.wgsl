// Host-rasterized straight-alpha sRGB SVG on the finite backdrop.
struct Params {
    size: vec2<u32>,
}
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var canvas: texture_2d<f32>;

@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}

// Bilinear reconstruction uses textureLoad to preserve the unfilterable
// binding. The sRGB texture decodes RGB before coverage and interpolation.
fn covered_color(texel: vec2<i32>) -> vec3<f32> {
    let entry = textureLoad(canvas, texel, 0);
    return entry.rgb * entry.a;
}
fn color_at(uv: vec2<f32>) -> vec3<f32> {
    if any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) { return vec3<f32>(0.0); }
    let dimensions = vec2<i32>(textureDimensions(canvas));
    let texel = uv * vec2<f32>(dimensions) - vec2<f32>(0.5);
    let base = vec2<i32>(floor(texel));
    let blend = fract(texel);
    let lo = vec2<i32>(0);
    let hi = dimensions - vec2<i32>(1);
    // Interpolate after applying alpha so hidden RGB never bleeds into the result.
    let a = covered_color(clamp(base, lo, hi));
    let b = covered_color(clamp(base + vec2<i32>(1, 0), lo, hi));
    let c = covered_color(clamp(base + vec2<i32>(0, 1), lo, hi));
    let d = covered_color(clamp(base + vec2<i32>(1, 1), lo, hi));
    return mix(mix(a, b, blend.x), mix(c, d, blend.x), blend.y);
}
fn color_canvas_uv(pixel: vec2<f32>, size: vec2<f32>) -> vec2<f32> {
    let source_size = vec2<f32>(textureDimensions(canvas));
    // Contain the full composition; color_at returns black outside the canvas.
    let extent = source_size * min(size.x / source_size.x, size.y / source_size.y);
    return (pixel - (size - extent) * 0.5) / extent;
}
@fragment fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = color_canvas_uv(position.xy, vec2<f32>(p.size));
    return vec4<f32>(color_at(uv), 1.0);
}
