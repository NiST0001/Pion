struct In {
    @location(0) pos: vec2f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    @location(3) tile: vec4f,
    @location(4) radius: f32,
};
struct Out {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) color: vec4f,
    @location(2) @interpolate(flat) tile: vec4f,
    @location(3) @interpolate(flat) radius: f32,
};
@group(0) @binding(0) var atlas: texture_2d<f32>;
@group(0) @binding(1) var atlas_sampler: sampler;

@vertex fn vs_main(v: In) -> Out {
    return Out(vec4f(v.pos, 0.0, 1.0), v.uv, v.color, v.tile, v.radius);
}
fn encode(c: vec3f) -> vec3f {
    return select(c * 12.92, 1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - vec3f(0.055), c > vec3f(0.0031308));
}
override manual_encode: bool = false;

// Same zero-extended, tile-bounded bilinear coverage as the GPUI outline.
// Everything is in physical pixels/texels; the glyph is placed 1:1.
fn coverage(uv: vec2f, tile: vec4f, inv_size: vec2f) -> f32 {
    let lo = tile.xy + vec2f(0.5);
    let hi = tile.zw - vec2f(0.5);
    let weight = clamp(uv - lo + 1.0, vec2f(0.0), vec2f(1.0)) *
        clamp(hi + 1.0 - uv, vec2f(0.0), vec2f(1.0));
    return textureSampleLevel(atlas, atlas_sampler, clamp(uv, lo, hi) * inv_size, 0.0).a * weight.x * weight.y;
}

@fragment fn fs_main(v: Out) -> @location(0) vec4f {
    var rgb = v.color.rgb;
    if manual_encode { rgb = encode(rgb); }
    if v.radius <= 0.0 { return vec4f(rgb, v.color.a); } // rects never sample the atlas

    let inv_size = 1.0 / vec2f(textureDimensions(atlas, 0));
    let p = v.uv;
    let fill = coverage(p, v.tile, inv_size);
    if fill >= 1.0 { return vec4f(rgb, v.color.a); }
    let r = v.radius;
    let d = r * 0.70710678;
    var stroke = coverage(p + vec2f(r, 0.0), v.tile, inv_size);
    stroke = max(stroke, coverage(p + vec2f(-r, 0.0), v.tile, inv_size));
    stroke = max(stroke, coverage(p + vec2f(0.0, r), v.tile, inv_size));
    stroke = max(stroke, coverage(p + vec2f(0.0, -r), v.tile, inv_size));
    stroke = max(stroke, coverage(p + vec2f(d, d), v.tile, inv_size));
    stroke = max(stroke, coverage(p + vec2f(d, -d), v.tile, inv_size));
    stroke = max(stroke, coverage(p + vec2f(-d, d), v.tile, inv_size));
    stroke = max(stroke, coverage(p + vec2f(-d, -d), v.tile, inv_size));
    let shape = fill + stroke * (1.0 - fill);
    // Straight-alpha output: the original fill contribution is rgb * fill * a.
    return vec4f(rgb * (fill / max(shape, 0.000001)), shape * v.color.a);
}
