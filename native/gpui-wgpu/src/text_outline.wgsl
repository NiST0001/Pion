struct TextOutlineParams {
    radius: f32,
    title_strength: f32,
    _pad0: vec2f,
    title_bounds: vec4f,
    title_color: vec3f,
    _pad1: f32,
}
@group(0) @binding(2) var<uniform> text_outline: TextOutlineParams;

// See MONO_GLYPH_TAG in text_outline.rs. SVG tiles are untagged.
const MONO_GLYPH_TAG: u32 = 0x80000000u;

fn title_contains(position: vec2f) -> bool {
    return all(position >= text_outline.title_bounds.xy) && all(position < text_outline.title_bounds.zw);
}

fn title_glyph(radius: f32, bounds: Bounds, transform: TransformationMatrix) -> bool {
    if (radius <= 0.0 || text_outline.title_strength <= 0.0) { return false; }
    let center = bounds.origin + bounds.size * 0.5;
    return title_contains(transpose(transform.rotation_scale) * center + transform.translation);
}

// Leave space for the dark edge even when the outer radius reaches its cap.
fn title_rim_radius(radius: f32) -> f32 { return min(1.2 * radius, 3.25); }
fn title_outer_radius(radius: f32) -> f32 { return min(1.8 * radius, 4.0); }

fn outline_unit_extension(bounds: Bounds, transform: TransformationMatrix, tile: AtlasTile, radius: f32) -> vec2f {
    if (!(radius > 0.0)) { return vec2f(0.0); }
    let matrix = transpose(transform.rotation_scale);
    let lengths = vec2f(length(matrix * vec2f(bounds.size.x, 0.0)), length(matrix * vec2f(0.0, bounds.size.y)));
    // A tap can still see bilinear coverage half a texel beyond the tile.
    let fringe = 0.5 / max(vec2f(tile.bounds.size), vec2f(1.0));
    return vec2f(radius) / max(lengths, vec2f(0.0001)) + fringe;
}

fn outline_unit_vertex(vertex: vec2f, bounds: Bounds, transform: TransformationMatrix, tile: AtlasTile, radius: f32) -> vec2f {
    return vertex + (vertex * 2.0 - vec2f(1.0)) * outline_unit_extension(bounds, transform, tile, radius);
}

fn within_base_outline(uv: vec2f, tile_bounds: vec4f, extension: vec2f) -> bool {
    let uv_extension = extension * (tile_bounds.zw - tile_bounds.xy);
    return all(uv >= tile_bounds.xy - uv_extension) && all(uv <= tile_bounds.zw + uv_extension);
}

fn outline_tile_bounds(tile: AtlasTile) -> vec4f {
    let dimensions = vec2f(textureDimensions(t_sprite, 0));
    let lo = vec2f(tile.bounds.origin) / dimensions;
    let hi = (vec2f(tile.bounds.origin) + vec2f(tile.bounds.size)) / dimensions;
    return vec4f(lo, hi);
}

// Clamp the bilinear footprint to this tile, then fade to zero outside its edge.
fn outline_sample(uv: vec2f, bounds: vec4f, texel: vec2f) -> vec3f {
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
    let texel = 1.0 / vec2f(textureDimensions(t_sprite, 0));
    var value = outline_sample(uv + x, bounds, texel);
    value = max(value, outline_sample(uv - x, bounds, texel));
    value = max(value, outline_sample(uv + y, bounds, texel));
    value = max(value, outline_sample(uv - y, bounds, texel));
    value = max(value, outline_sample(uv + (x + y) * d, bounds, texel));
    value = max(value, outline_sample(uv + (x - y) * d, bounds, texel));
    value = max(value, outline_sample(uv + (-x + y) * d, bounds, texel));
    return max(value, outline_sample(uv - (x + y) * d, bounds, texel));
}

fn max_mask_channel(mask: vec3f) -> f32 {
    return max(mask.r, max(mask.g, mask.b));
}

// RGB weighted by coverage, then coverage in A; glyph opacity is applied by
// the caller, once. The two contours partition the uncovered portion of the
// fill and are zero wherever the tile-local mask contributes nothing.
fn title_layers(fill: f32, uv: vec2f, bounds: vec4f, dx: vec2f, dy: vec2f, radius: f32, base_mask: f32) -> vec4f {
    let core = vec3f(0.98, 0.99, 1.0);
    if (fill >= 1.0) { return vec4f(core, 1.0); }
    let rim_radius = title_rim_radius(radius);
    let rim_sample = max_mask_channel(outline_neighborhood(uv, bounds, dx, dy, rim_radius));
    let rim_mask = max(rim_sample, select(0.0, base_mask, radius <= rim_radius));
    var outer_mask = base_mask;
    if (radius < title_outer_radius(radius)) {
        outer_mask = max_mask_channel(outline_neighborhood(uv, bounds, dx, dy, title_outer_radius(radius)));
    }
    let contrast = gamma_params.grayscale_enhanced_contrast;
    let ratios = gamma_params.gamma_ratios;
    let rim = saturate(apply_contrast_and_gamma_correction(rim_mask, text_outline.title_color, contrast, ratios));
    let outer = saturate(apply_contrast_and_gamma_correction(outer_mask, vec3f(0.0), contrast, ratios));
    let rim_weight = (1.0 - fill) * rim;
    let dark_weight = (1.0 - fill) * max(outer - rim, 0.0);
    return vec4f(core * fill + text_outline.title_color * rim_weight, fill + rim_weight + dark_weight);
}
