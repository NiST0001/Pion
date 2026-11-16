struct TextOutlineParams {
    origin: vec2u,
    size: vec2u,
    enabled: u32,
    radius: f32,
    pad: vec2u,
}
@group(0) @binding(2) var<uniform> text_outline: TextOutlineParams;

fn outline_radius() -> f32 {
    return select(0.0, clamp(text_outline.radius, 0.0, 4.0), text_outline.enabled != 0u);
}

fn outline_radius_for_quad(bounds: Bounds, transform: TransformationMatrix) -> f32 {
    let radius = outline_radius();
    if (!(radius > 0.0) || any(text_outline.size == vec2u(0u))) { return 0.0; }
    let matrix = transpose(transform.rotation_scale);
    let p0 = matrix * bounds.origin + transform.translation;
    let x = matrix * vec2f(bounds.size.x, 0.0);
    let y = matrix * vec2f(0.0, bounds.size.y);
    let lo = min(min(p0, p0 + x), min(p0 + y, p0 + x + y));
    let hi = max(max(p0, p0 + x), max(p0 + y, p0 + x + y));
    let region_lo = vec2f(text_outline.origin);
    let region_hi = region_lo + vec2f(text_outline.size);
    return select(0.0, radius, all(lo < region_hi) && all(hi > region_lo));
}

fn outline_unit_vertex(vertex: vec2f, bounds: Bounds, transform: TransformationMatrix, radius: f32) -> vec2f {
    if (!(radius > 0.0)) { return vertex; }
    let matrix = transpose(transform.rotation_scale);
    let lengths = vec2f(length(matrix * vec2f(bounds.size.x, 0.0)), length(matrix * vec2f(0.0, bounds.size.y)));
    let extension = vec2f(radius) / max(lengths, vec2f(0.0001));
    return vertex + (vertex * 2.0 - vec2f(1.0)) * extension;
}

fn outline_tile_bounds(tile: AtlasTile) -> vec4f {
    let dimensions = vec2f(textureDimensions(t_sprite, 0));
    let lo = vec2f(tile.bounds.origin) / dimensions;
    let hi = (vec2f(tile.bounds.origin) + vec2f(tile.bounds.size)) / dimensions;
    return vec4f(lo, hi);
}

// Clamp the bilinear footprint to this tile, then fade to zero outside its edge.
fn outline_sample(uv: vec2f, bounds: vec4f) -> vec3f {
    let texel = 1.0 / vec2f(textureDimensions(t_sprite, 0));
    let lo = bounds.xy + texel * 0.5;
    let hi = bounds.zw - texel * 0.5;
    let weight = clamp((uv - (bounds.xy - texel * 0.5)) / texel, vec2f(0.0), vec2f(1.0)) *
        clamp(((bounds.zw + texel * 0.5) - uv) / texel, vec2f(0.0), vec2f(1.0));
    return textureSampleLevel(t_sprite, s_sprite, clamp(uv, lo, hi), 0.0).rgb * weight.x * weight.y;
}

fn outline_neighborhood(uv: vec2f, bounds: vec4f, dx: vec2f, dy: vec2f, radius: f32) -> vec3f {
    let x = dx * radius;
    let y = dy * radius;
    let d = 0.70710678;
    var value = outline_sample(uv + x, bounds);
    value = max(value, outline_sample(uv - x, bounds));
    value = max(value, outline_sample(uv + y, bounds));
    value = max(value, outline_sample(uv - y, bounds));
    value = max(value, outline_sample(uv + (x + y) * d, bounds));
    value = max(value, outline_sample(uv + (x - y) * d, bounds));
    value = max(value, outline_sample(uv + (-x + y) * d, bounds));
    return max(value, outline_sample(uv - (x + y) * d, bounds));
}

fn outline_active(position: vec2f, radius: f32) -> bool {
    let lo = vec2f(text_outline.origin);
    let hi = lo + vec2f(text_outline.size);
    return radius > 0.0 && all(position >= lo) && all(position < hi);
}
