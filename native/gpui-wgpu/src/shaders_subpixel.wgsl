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
}

struct SubpixelSpriteFragmentOutput {
    @location(0) @blend_src(0) foreground: vec4<f32>,
    @location(0) @blend_src(1) alpha: vec4<f32>,
}

@vertex
fn vs_subpixel_sprite(@builtin(vertex_index) vertex_id: u32, @builtin(instance_index) instance_id: u32) -> SubpixelSpriteOutput {
    let vertex = vec2<f32>(f32(vertex_id & 1u), 0.5 * f32(vertex_id & 2u));
    let sprite = b_subpixel_sprites[instance_id];
    let radius = outline_radius_for_quad(sprite.bounds, sprite.transformation);
    let unit_vertex = outline_unit_vertex(vertex, sprite.bounds, sprite.transformation, radius);

    var out = SubpixelSpriteOutput();
    out.tile_bounds = outline_tile_bounds(sprite.tile);
    out.outline_radius = radius;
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
    let original_sample = textureSample(t_sprite, s_sprite, input.tile_position).rgb;
    var sample = original_sample;
    if (input.outline_radius > 0.0) { sample = outline_sample(input.tile_position, input.tile_bounds); }
    if (gamma_params.is_bgr != 0u) {
        sample = sample.bgr;
    }
    let color = input.color;
    let alpha_corrected = apply_contrast_and_gamma_correction3(sample, color.rgb, gamma_params.subpixel_enhanced_contrast, gamma_params.gamma_ratios);

    // Alpha clip after using the derivatives.
    if (any(input.clip_distances < vec4<f32>(0.0))) {
        return SubpixelSpriteFragmentOutput(vec4<f32>(0.0), vec4<f32>(0.0));
    }

    var out = SubpixelSpriteFragmentOutput();
    out.foreground = vec4<f32>(color.rgb, 1.0);
    out.alpha = vec4<f32>(color.a * alpha_corrected, 1.0);
    if (outline_active(input.position.xy, input.outline_radius)) {
        let neighbor = outline_neighborhood(input.tile_position, input.tile_bounds, dx, dy, input.outline_radius);
        let raw_stroke = max(neighbor.r, max(neighbor.g, neighbor.b));
        let stroke = apply_contrast_and_gamma_correction(raw_stroke, vec3f(0.0), gamma_params.grayscale_enhanced_contrast, gamma_params.gamma_ratios);
        let fill = (alpha_corrected.r + alpha_corrected.g + alpha_corrected.b) / 3.0;
        let shape = fill + stroke * (1.0 - fill);
        if (shape > fill) {
            out.foreground = vec4f(color.rgb * fill / max(shape, 0.000001), 1.0);
            out.alpha = vec4f(vec3f(color.a * shape), 1.0);
        }
    }
    return out;
}
