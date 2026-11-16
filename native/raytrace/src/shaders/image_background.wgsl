// SPDX-License-Identifier: MIT
// Texture sampling performs the sRGB-to-linear conversion for the HDR path.
struct Uniforms { viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, temporal: vec4u, reuse: vec4f, quality: vec4f, glass: vec4f, post: vec4f, fog_min: vec4f, fog_size: vec4f }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var image_sampler: sampler;

@vertex fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return vec4f(p[i], 0.0, 1.0);
}

@fragment fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let viewport = max(vec2f(u.viewport.xy), vec2f(1.0));
    let image_size = vec2f(textureDimensions(image));
    let scale = max(viewport.x / image_size.x, viewport.y / image_size.y);
    let uv = (p.xy - viewport * 0.5) / (image_size * scale) + vec2f(0.5);
    let color = textureSample(image, image_sampler, uv);
    return vec4f(color.rgb * color.a, 1.0);
}
