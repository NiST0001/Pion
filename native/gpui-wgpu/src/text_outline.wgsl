struct TextOutlineParams {
    radius: f32,
    title_strength: f32,
    sender_strength: f32,
    _pad0: f32,
    title_bounds: vec4f,
    title_color: vec3f,
    _pad1: f32,
    sender_bounds: vec4f,
}
@group(0) @binding(2) var<uniform> text_outline: TextOutlineParams;

// See MONO_GLYPH_TAG in text_outline.rs. SVG tiles are untagged.
const MONO_GLYPH_TAG: u32 = 0x80000000u;

const TITLE_GLOW: u32 = 1u;
const SENDER_GLOW: u32 = 2u;

fn glow_contains(bounds: vec4f, position: vec2f) -> bool {
    return all(position >= bounds.xy) && all(position < bounds.zw);
}

fn glyph_glow_scopes(radius: f32, bounds: Bounds, transform: TransformationMatrix, tile: AtlasTile, clip: Bounds) -> u32 {
    if (radius <= 0.0 || (text_outline.title_strength <= 0.0 && text_outline.sender_strength <= 0.0)) { return 0u; }
    let center = transpose(transform.rotation_scale) * (bounds.origin + bounds.size * 0.5) + transform.translation;
    let title = text_outline.title_strength > 0.0 && glow_contains(text_outline.title_bounds, center);
    // Match the label's snapped truncation mask exactly, even for a glyph
    // clipped past its center. A different mask never opts into sender glow.
    let sender = text_outline.sender_strength > 0.0
        && all(text_outline.sender_bounds == vec4f(clip.origin, clip.origin + clip.size))
        && expanded_glyph_intersects_clip(center, bounds, transform, tile, glow_outer_radius(radius), clip);
    return select(0u, TITLE_GLOW, title) | select(0u, SENDER_GLOW, sender);
}

fn fragment_glow(scopes: u32, position: vec2f) -> u32 {
    if ((scopes & SENDER_GLOW) != 0u && glow_contains(text_outline.sender_bounds, position)) { return SENDER_GLOW; }
    if ((scopes & TITLE_GLOW) != 0u && glow_contains(text_outline.title_bounds, position)) { return TITLE_GLOW; }
    return 0u;
}

fn glow_strength(kind: u32) -> f32 {
    return select(text_outline.title_strength, text_outline.sender_strength, kind == SENDER_GLOW);
}

// Leave space for the dark edge even when the outer radius reaches its cap.
fn glow_rim_radius(radius: f32) -> f32 { return min(1.2 * radius, 3.25); }
fn glow_outer_radius(radius: f32) -> f32 { return min(1.8 * radius, 4.0); }

fn outline_unit_extension(bounds: Bounds, transform: TransformationMatrix, tile: AtlasTile, radius: f32) -> vec2f {
    if (!(radius > 0.0)) { return vec2f(0.0); }
    let matrix = transpose(transform.rotation_scale);
    let lengths = vec2f(length(matrix * vec2f(bounds.size.x, 0.0)), length(matrix * vec2f(0.0, bounds.size.y)));
    // A tap can still see bilinear coverage half a texel beyond the tile.
    let fringe = 0.5 / max(vec2f(tile.bounds.size), vec2f(1.0));
    return vec2f(radius) / max(lengths, vec2f(0.0001)) + fringe;
}

fn expanded_glyph_intersects_clip(center: vec2f, bounds: Bounds, transform: TransformationMatrix, tile: AtlasTile, radius: f32, clip: Bounds) -> bool {
    let matrix = transpose(transform.rotation_scale);
    let glyph_half = bounds.size * (vec2f(0.5) + outline_unit_extension(bounds, transform, tile, radius));
    let x = matrix * vec2f(glyph_half.x, 0.0);
    let y = matrix * vec2f(0.0, glyph_half.y);
    let clip_half = clip.size * 0.5;
    let delta = center - (clip.origin + clip_half);
    // Separating axes: the clip axes, then the two transformed glyph normals.
    // Strict overlap excludes edge-only contact; the fragment gate stays half-open.
    if (any(abs(delta) >= clip_half + abs(x) + abs(y))) { return false; }
    let nx = vec2f(-x.y, x.x);
    let ny = vec2f(-y.y, y.x);
    let area = abs(dot(nx, y));
    return area > 0.0
        && abs(dot(delta, nx)) < dot(clip_half, abs(nx)) + area
        && abs(dot(delta, ny)) < dot(clip_half, abs(ny)) + area;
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
fn glow_layers(kind: u32, fill: f32, uv: vec2f, bounds: vec4f, dx: vec2f, dy: vec2f, radius: f32, base_mask: f32, base_stroke: f32) -> vec4f {
    let sender = kind == SENDER_GLOW;
    let core = select(vec3f(0.98, 0.99, 1.0), vec3f(1.0, 0.96, 0.90), sender);
    if (fill >= 1.0) { return vec4f(core, 1.0); }
    let rim_color = select(text_outline.title_color, vec3f(1.0, 0.40, 0.12), sender);
    let rim_radius = glow_rim_radius(radius);
    let rim_sample = max_mask_channel(outline_neighborhood(uv, bounds, dx, dy, rim_radius));
    let rim_mask = max(rim_sample, select(0.0, base_mask, radius <= rim_radius));
    var outer_mask = base_mask;
    if (radius < glow_outer_radius(radius)) {
        outer_mask = max_mask_channel(outline_neighborhood(uv, bounds, dx, dy, glow_outer_radius(radius)));
    }
    let contrast = gamma_params.grayscale_enhanced_contrast;
    let ratios = gamma_params.gamma_ratios;
    let rim = saturate(apply_contrast_and_gamma_correction(rim_mask, rim_color, contrast, ratios));
    let outer = saturate(apply_contrast_and_gamma_correction(outer_mask, vec3f(0.0), contrast, ratios));
    if (sender) {
        // Reserve the original corrected black coverage. Orange can only use
        // the extra rim coverage; wider taps may miss the original stroke.
        let rim_weight = (1.0 - fill) * max(rim - base_stroke, 0.0) * 0.78;
        let shape = fill + (1.0 - fill) * max(base_stroke, max(outer, rim));
        return vec4f(core * fill + rim_color * rim_weight, shape);
    }
    let rim_weight = (1.0 - fill) * rim;
    let dark_weight = (1.0 - fill) * max(max(outer, rim) - rim, 0.0);
    return vec4f(core * fill + rim_color * rim_weight, fill + rim_weight + dark_weight);
}
