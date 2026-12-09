// SPDX-License-Identifier: MIT
// Concatenate into a shader that declares u.viewport and raster_background.
// raster_background is the original RGBA8 sRGB media view or a linear SDR backdrop.
// position uses view raster texel coordinates: integer values are pixel centers.
fn media_sample_position(position: vec2f) -> vec3f {
    let view = vec2f(u.viewport.xy);
    let dimensions = textureDimensions(raster_background);
    let source = vec2f(dimensions);
    let cover_scale = max(view.x / source.x, view.y / source.y);
    let source_position = ((position + vec2f(0.5)) - view * 0.5) / cover_scale
        + source * 0.5 - vec2f(0.5);
    let hi = vec2i(dimensions) - vec2i(1);
    let bounded = clamp(source_position, vec2f(0.0), vec2f(hi));
    let base = vec2i(floor(bounded));
    let fraction = fract(bounded);
    // Media RGB is decoded on load; the SDR backdrop is already linear.
    // Interpolate straight RGBA before premultiplying. At an exact texel
    // center the other finite texels have zero weight.
    let a = textureLoad(raster_background, base, 0);
    if (all(fraction == vec2f(0.0))) {
        return a.rgb * a.a;
    }
    let b = textureLoad(raster_background, min(base + vec2i(1, 0), hi), 0);
    let c = textureLoad(raster_background, min(base + vec2i(0, 1), hi), 0);
    let d = textureLoad(raster_background, min(base + vec2i(1, 1), hi), 0);
    let color = mix(mix(a, b, fraction.x), mix(c, d, fraction.x), fraction.y);
    return color.rgb * color.a;
}
