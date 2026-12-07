// --- subpixel sprites --- //

struct SubpixelSprite {
    order: u32,
    pad: u32,
    tile: AtlasTile,
    bounds: Bounds,
    content_mask: Bounds,
    color: Hsla,
    transformation: TransformationMatrix,
}
@group(1) @binding(0) var<storage, read> b_subpixel_sprites: array<SubpixelSprite>;

struct SubpixelSpriteOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) tile_position: vec2<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(3) clip_distances: vec4<f32>,
    @location(4) @interpolate(flat) tile_bounds: vec4<f32>,
    @location(5) @interpolate(flat) outline_radius: f32,
    @location(6) @interpolate(flat) glow_scope: vec3f, // base unit extension.xy, scope bits.z
}

struct SubpixelSpriteFragmentOutput {
    @location(0) @blend_src(0) foreground: vec4<f32>,
    @location(0) @blend_src(1) alpha: vec4<f32>,
}

@vertex
fn vs_subpixel_sprite(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> SubpixelSpriteOutput {
    let vertex = vec2<f32>(f32(vertex_id & 1u), 0.5 * f32(vertex_id & 2u));
    let sprite = b_subpixel_sprites[instance_id];
    // This dedicated LCD sprite stream is glyph-only; SVGs use the mono stream.
    let radius = text_outline.radius;
    let scopes = glyph_glow_scopes(radius, sprite.bounds, sprite.transformation, sprite.tile, sprite.content_mask);
    let extent = select(radius, glow_outer_radius(radius), scopes != 0u);
    let unit_vertex = outline_unit_vertex(vertex, sprite.bounds, sprite.transformation, sprite.tile, extent);

    var out = SubpixelSpriteOutput();
    out.tile_bounds = outline_tile_bounds(sprite.tile);
    out.outline_radius = radius;
    out.glow_scope = vec3f(0.0);
    if (scopes != 0u) {
        out.glow_scope = vec3f(outline_unit_extension(sprite.bounds, sprite.transformation, sprite.tile, radius), f32(scopes));
    }
    out.position = to_device_position_transformed(unit_vertex, sprite.bounds, sprite.transformation);
    out.tile_position = to_tile_position(unit_vertex, sprite.tile);
    out.color = hsla_to_rgba(sprite.color);
    out.clip_distances = distance_from_clip_rect_transformed(unit_vertex, sprite.bounds, sprite.content_mask, sprite.transformation);
    return out;
}

@fragment
fn fs_subpixel_sprite(input: SubpixelSpriteOutput) -> SubpixelSpriteFragmentOutput {
    let dx = dpdx(input.tile_position);
    let dy = dpdy(input.tile_position);
    // Clip after taking derivatives, before any atlas fetch.
    if (any(input.clip_distances < vec4f(0.0))) {
        return SubpixelSpriteFragmentOutput(vec4f(0.0), vec4f(0.0));
    }
    let scopes = u32(input.glow_scope.z);
    let glow = fragment_glow(scopes, input.position.xy);
    if (scopes != 0u && glow == 0u && !within_base_outline(input.tile_position, input.tile_bounds, input.glow_scope.xy)) {
        return SubpixelSpriteFragmentOutput(vec4f(0.0), vec4f(0.0));
    }
    var sample: vec3f;
    if (input.outline_radius > 0.0) {
        let texel = 1.0 / vec2f(textureDimensions(t_sprite, 0));
        sample = outline_sample(input.tile_position, input.tile_bounds, texel);
    } else {
        sample = textureSampleLevel(t_sprite, s_sprite, input.tile_position, 0.0).rgb;
    }
    if (gamma_params.is_bgr != 0u) {
        sample = sample.bgr;
    }
    let color = input.color;
    let alpha_corrected = apply_contrast_and_gamma_correction3(sample, color.rgb, gamma_params.subpixel_enhanced_contrast, gamma_params.gamma_ratios);

    var out = SubpixelSpriteFragmentOutput();
    out.foreground = vec4<f32>(color.rgb, 1.0);
    var coverage = alpha_corrected;
    let fill = (alpha_corrected.r + alpha_corrected.g + alpha_corrected.b) / 3.0;
    var raw_stroke = 0.0;
    var stroke = 0.0;
    if (input.outline_radius > 0.0 && fill < 1.0) {
        raw_stroke = max_mask_channel(outline_neighborhood(input.tile_position, input.tile_bounds, dx, dy, input.outline_radius));
        stroke = apply_contrast_and_gamma_correction(raw_stroke, vec3f(0.0), gamma_params.grayscale_enhanced_contrast, gamma_params.gamma_ratios);
        let shape = fill + stroke * (1.0 - fill);
        if (shape > fill) {
            out.foreground = vec4f(color.rgb * fill / max(shape, 0.000001), 1.0);
            coverage = vec3f(shape);
        }
    }
    if (glow != 0u) {
        let layers = glow_layers(glow, saturate(fill), input.tile_position, input.tile_bounds, dx, dy, input.outline_radius, raw_stroke, stroke);
        // Mix per-channel coverage and weighted color before returning to the
        // original dual-source blend. The pipeline still writes RGB only.
        let strength = vec3f(glow_strength(glow));
        let weighted = mix(out.foreground.rgb * coverage, layers.rgb, strength);
        coverage = mix(coverage, vec3f(layers.a), strength);
        out.foreground = vec4f(weighted / max(coverage, vec3f(0.000001)), 1.0);
    }
    out.foreground = vec4f(attachment_rgb(out.foreground.rgb), out.foreground.a);
    out.alpha = vec4f(color.a * coverage, 1.0);
    return out;
}
