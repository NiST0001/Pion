// SPDX-License-Identifier: MIT
// Screen-space SDF glass. Shared authored geometry and current-frame sources;
// bounded lookups only: no volume exit, ray march, or internal reflection.
struct Uniforms {
    viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, reserved0: array<vec4u,2>,
    quality: vec4f, reserved1: vec4u, post: vec4f, glass_optics: vec4f, reserved2: vec4f,
    chat_patches: array<ChatPatch, CHAT_CAPACITY>,
}
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var<storage, read> primitives: array<Primitive>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var raster_background: texture_2d<f32>;
@group(0) @binding(4) var out_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var out_reflection: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var out_guide: texture_storage_2d<rgba32float, write>;
@group(0) @binding(7) var frost_scene: texture_2d_array<f32>;
@group(0) @binding(8) var composer_crop: texture_2d<f32>;
@group(0) @binding(9) var frost_linear: sampler;
@group(0) @binding(10) var composer_frost: texture_2d_array<f32>;
@group(0) @binding(14) var<uniform> lens_source: LensInput;
override LENS_GLASS_REFLECTIONS: bool = true;

struct ScreenHit {
    primitive: Primitive, shape: LensShape, face: LensFace,
    surface: ChatPatch, owner: u32, slot: u32, z: f32,
    composer_under: bool, base_coating: vec4f,
}

fn screen_xy(pixel: vec2f, size: vec2f) -> vec2f {
    return (pixel - vec2f(size.x, 0.0)) / size.y * vec2f(1.0, -1.0) + vec2f(0.8, 0.5);
}

// Depth selects structural seats; the shared reverse-paint test selects the
// temporary owner. Re-evaluate each AA tap so mixed sources retain their area.
fn screen_hit(xy: vec2f, indices: vec4u, candidates: vec2u) -> ScreenHit {
    var hit: ScreenHit;
    hit.z = -1.0e20;
    hit.slot = 4u;
    let count = min(u.counts.x, arrayLength(&primitives));
    for (var slot = 0u; slot < 4u; slot++) {
        if (indices[slot] >= count) { continue; }
        let p = lens_panel(indices[slot], slot);
        if (!lens_registered(p, slot)) { continue; }
        let shape = lens_shape(p);
        let face = lens_face(xy - p.a.xy, shape);
        let z = p.a.z + face.height;
        if (face.covered && z < LENS_CAMERA_Z && z > hit.z) {
            hit.primitive = p;
            hit.shape = shape;
            hit.face = face;
            hit.owner = 3000u + slot;
            hit.slot = slot;
            hit.z = z;
        }
    }
    hit.composer_under = hit.slot == 0u;
    let mounted_mask = chat_mounted_mask(candidates);
    var chat = chat_sample_hit(xy, candidates & ~mounted_mask);
    let mounted = chat_sample_hit(xy, mounted_mask);
    if (chat_in_front(mounted, hit.z)) {
        if (chat.face.covered && chat.surface.half.w == 0.0 && chat_raised_kind(mounted.surface) &&
            chat.surface.center.z + chat.surface.half.z < mounted.surface.center.z - mounted.surface.half.z) {
            hit.base_coating = bitcast<vec4f>(u.reserved0[0]);
        }
        chat = mounted;
    }
    if (chat_in_front(chat, hit.z) && chat.surface.center.z + chat.face.height < LENS_CAMERA_Z) {
        hit.primitive = chat_primitive(chat.surface, chat.shape, u.viewport.w, chat.id);
        hit.shape = chat.shape;
        hit.face = chat.face;
        hit.surface = chat.surface;
        hit.owner = chat.id;
        hit.slot = CHAT_SLOT;
        hit.z = chat.surface.center.z + chat.face.height;
        if (hit.composer_under && chat_raised_kind(chat.surface)) {
            hit.base_coating = ui_style.appearances[0].coating;
        }
    }
    return hit;
}

fn screen_crop_live(crop: vec4u) -> bool {
    let lower = lens_source.crop;
    let bar = lens_source.topbar_crop;
    let size = u.viewport.xy;
    return lens_source.base.w != 0u && all(textureDimensions(raster_background) == size) &&
        all(textureDimensions(composer_crop) == vec2u(max(lower.z, bar.z), lower.w + bar.w)) &&
        all(crop.zw > vec2u(0u)) && all(crop.xy <= size) && all(crop.zw <= size - min(crop.xy, size));
}
fn screen_inside_crop(pixel: vec2f, crop: vec4u) -> bool {
    return screen_crop_live(crop) && all(pixel >= vec2f(crop.xy)) && all(pixel < vec2f(crop.xy + crop.zw));
}

// Real foreground ownership comes from the replay ticket, never from the
// existence of a Raised card. Composer-local Raised keeps the Lower source.
fn screen_band(hit: ScreenHit, pixel: vec2f) -> LensSourceBand {
    if (hit.owner == 3003u && screen_inside_crop(pixel, lens_source.topbar_crop)) { return SOURCE_TOPBAR; }
    if (!screen_inside_crop(pixel, lens_source.crop)) { return SOURCE_WALL; }
    let foreground_id = u32(u.glass_optics.y);
    if (foreground_id != 0u) {
        if (hit.owner == foreground_id && hit.surface.half.w == CHAT_FOREGROUND) { return SOURCE_LOWER; }
        return SOURCE_WALL;
    }
    if (ui_style.appearances[0].extra.z == 1.0 && hit.composer_under &&
        (hit.slot == 0u || (chat_raised_kind(hit.surface) && !chat_scope_applies(hit.surface, 0u)))) {
        return SOURCE_LOWER;
    }
    return SOURCE_WALL;
}

// Exactly four positive-weight samples at a single fractional mip level.
// The mip chain covers the entire wall; its selected array layer owns a band.
fn screen_frost_tap(backdrop: texture_2d_array<f32>, layer: i32, uv: vec2f, lod: f32) -> vec3f {
    return textureSampleLevel(backdrop, frost_linear, clamp(uv, vec2f(0.0), vec2f(1.0)), layer, lod).rgb;
}
fn screen_frost_four(backdrop: texture_2d_array<f32>, layer: i32, pixel: vec2f, size: vec2f, sigma: f32) -> vec3f {
    let lod = clamp(log2(max(sigma, 1.0)) - 1.0, 0.0, f32(textureNumLevels(backdrop) - 1u));
    let uv = (pixel + 0.5) / size;
    let radius = vec2f(0.5 * max(sigma, 1.0)) / size;
    return 0.25 * (screen_frost_tap(backdrop, layer, uv + radius, lod)
        + screen_frost_tap(backdrop, layer, uv - radius, lod)
        + screen_frost_tap(backdrop, layer, uv + vec2f(radius.x, -radius.y), lod)
        + screen_frost_tap(backdrop, layer, uv + vec2f(-radius.x, radius.y), lod));
}
fn screen_background(pixel: vec2f, size: vec2f, sigma: f32, band: LensSourceBand) -> vec3f {
    let bounded = clamp(pixel, vec2f(0.0), size - 1.0);
    // Preserve the exact clear helper, including its integer-texel bypass.
    if (!(sigma > 0.0)) { return lens_transmission_background(bounded, size, band); }
    let mask = u32(u.glass_optics.w);
    var blurred: vec3f;
    if (band != SOURCE_WALL && (mask & band) != 0u) {
        let layer = select(0, 1, band == SOURCE_TOPBAR && (mask & SOURCE_LOWER) != 0u);
        blurred = screen_frost_four(composer_frost, layer, bounded, size, sigma);
    } else if (band != SOURCE_WALL) {
        // A missing band mip is a clear same-band sample, never another band.
        return lens_transmission_background(bounded, size, band);
    } else {
        blurred = screen_frost_four(frost_scene, 0, bounded, size, sigma);
    }
    if (sigma < 1.0) { return mix(lens_transmission_background(bounded, size, band), blurred, sigma * sigma); }
    return blurred;
}

fn screen_displacement(hit: ScreenHit, ior: f32, height: f32) -> vec2f {
    // The original SDF face supplies a smooth roll-normal. A bounded virtual
    // thickness displaces UV once; flat faces retain their original pixel.
    let bend = (1.0 - 1.0 / ior) * min(2.0 * hit.primitive.b.z, 0.18);
    return hit.face.normal.xy * vec2f(-1.0, 1.0) * (bend * height);
}
fn screen_transmit(hit: ScreenHit, pixel: vec2f, size: vec2f, band: LensSourceBand) -> vec3f {
    if (hit.owner == 0u) { return lens_transmission_background(pixel, size, band); }
    if (hit.primitive.data.y >= arrayLength(&materials)) { return lens_transmission_background(pixel, size, band); }
    let material = materials[hit.primitive.data.y];
    var sigma = select(bitcast<f32>(u.reserved0[1].z), u.glass_optics.z, band == SOURCE_LOWER && u.glass_optics.y != 0.0);
    var gain = bitcast<f32>(u.reserved1.x);
    var delta = u.glass_optics.x;
    if (hit.slot < 4u) {
        let style = ui_style.appearances[hit.slot];
        sigma = style.optical.z;
        gain = style.extra.x;
        delta = style.extra.w;
    }
    sigma = clamp(sigma, 0.0, 32.0);
    let ior = clamp(material.optical.z, 1.001, 3.0);
    let green_uv = pixel + screen_displacement(hit, ior, size.y);
    var color = screen_background(green_uv, size, sigma, band);
    if (delta > 0.0 && any(hit.face.normal.xy != vec2f(0.0))) {
        let red_uv = pixel + screen_displacement(hit, clamp(ior - delta, 1.001, 3.0), size.y);
        let blue_uv = pixel + screen_displacement(hit, clamp(ior + delta, 1.001, 3.0), size.y);
        color.r = screen_background(red_uv, size, sigma, band).r;
        color.b = screen_background(blue_uv, size, sigma, band).b;
    }
    // Screen glass keeps clear neutral pixels exact. Authored brightness and
    // the existing resolve coating supply attenuation/tint, without the old
    // volume's absorption or interface-transmission loss.
    color *= max(gain, 0.0);
    // A Base below Raised contributes its actual coating only. It never
    // adds another UV path, sampler band, or geometric ray traversal.
    let base_alpha = clamp(hit.base_coating.a, 0.0, 1.0);
    color += max(hit.base_coating.rgb, vec3f(0.0)) * (0.08 * base_alpha * base_alpha);
    return color;
}

fn screen_reflect(hit: ScreenHit, xy: vec2f, pixel: vec2f, size: vec2f) -> vec3f {
    if (!LENS_GLASS_REFLECTIONS || hit.owner == 0u) { return vec3f(0.0); }
    var strength = bitcast<vec4f>(u.reserved0[1]).x;
    var roughness = bitcast<vec4f>(u.reserved0[1]).y;
    if (hit.slot < 4u) {
        strength = ui_style.appearances[hit.slot].optical.x;
        roughness = ui_style.appearances[hit.slot].optical.y;
    }
    if (!(strength > 0.0)) { return vec3f(0.0); }
    let normal = hit.face.normal;
    let bevel = clamp(1.0 - normal.z, 0.0, 1.0);
    let fresnel = 0.04 + 0.36 * bevel * bevel;
    var reflected = vec3f(0.0);
    // Keep the accepted 3003 lower straight edge free of a wallpaper stripe.
    let lower_bar = hit.owner == 3003u && xy.y < hit.primitive.a.y &&
        normal.y < 0.0 && abs(normal.x) < 1.0e-5;
    if (bevel > 0.0 && !lower_bar) {
        let offset = normal.xy * vec2f(-1.0, 1.0) * min(0.10 * size.y, 80.0);
        reflected += lens_background(clamp(pixel + offset, vec2f(0.0), size - 1.0)) * (bevel * fresnel * 0.3);
    }
    let width = max(0.004, 0.012 + clamp(roughness, 0.0, 0.35) * 0.20);
    let receiver = xy + normal.xy * (0.03 * bevel);
    let count = min(ui_material.indices.w, arrayLength(&ui_lights));
    for (var id = 0u; id < count; id++) {
        let light = ui_lights[id];
        let plane = direct_light_plane(light);
        if (!(plane > hit.z)) { continue; }
        let nearest = clamp(receiver, light.params.xy, light.params.zw);
        if (dot(normal, vec3f(nearest - xy, plane - hit.z)) <= 0.0) { continue; }
        let support = ui_regular_support(light, receiver);
        if (!(support > 0.0)) { continue; }
        // A clipped-away part cannot remain the closest bright source.
        // This is a bounded screen lobe, with the actual source plane above.
        let distance = max(max(ui_light_distance(light, receiver), 0.0), length(receiver - nearest));
        let lobe = exp2(-distance * distance / (width * width));
        reflected += max(light.color.rgb, vec3f(0.0)) * (max(light.color.w, 0.0) * support * lobe * fresnel);
    }
    // Attachment cross shares its actual transformed finite shape. Resolve
    // continues to draw its directly visible body after the glass pass.
    if (hit.owner != 3001u && hit.z < UI_EMITTER_PLANE_Z && ui_cross_geometry_valid(ui_material)) {
        let support = ui_cross_support(ui_material, 1.0 / size.y, receiver);
        if (support > 0.0) {
            let distance = ui_cross_distance(ui_material, receiver);
            reflected += max(ui_style.emission_color.rgb, vec3f(0.0)) *
                (max(ui_material.shape.w, 0.0) * support * exp2(-distance * distance / (width * width)) * fresnel);
        }
    }
    return reflected * clamp(strength, 0.0, 4.0);
}

fn screen_hdr(color: vec3f) -> vec3f { return clamp(color, vec3f(0.0), vec3f(65504.0)); }

@compute @workgroup_size(8,8,1)
fn lens_main(@builtin(global_invocation_id) gid: vec3u, @builtin(workgroup_id) tile: vec3u,
        @builtin(local_invocation_index) lane: u32) {
    let size = vec2f(u.viewport.xy);
    let tile_a = screen_xy(vec2f(tile.xy * 8u), size);
    let tile_b = screen_xy(vec2f(tile.xy * 8u + 8u), size);
    // Padded lanes join both barriers before the viewport return.
    if (lane < 2u) { atomicStore(&chat_tile_bits[lane], 0u); }
    workgroupBarrier();
    chat_tile_test(lane, min(tile_a, tile_b) - 2.0e-6, max(tile_a, tile_b) + 2.0e-6);
    workgroupBarrier();
    if (any(gid.xy >= u.viewport.xy)) { return; }
    let candidates = vec2u(atomicLoad(&chat_tile_bits[0]), atomicLoad(&chat_tile_bits[1]));
    let indices = vec4u(lens_source.base.x, ui_material.indices.x, ui_style.indices.xy);
    joined = lens_join(indices, min(u.counts.x, arrayLength(&primitives)));
    let pixel = vec2f(gid.xy);
    let xy = screen_xy(pixel + 0.5, size);
    let half_px = 0.5 / size.y;
    let center = screen_hit(xy, indices, candidates);
    var split = false;
    // Test all candidate footprints, including edges whose center misses.
    for (var slot = 0u; slot < 4u; slot++) {
        if (indices[slot] >= min(u.counts.x, arrayLength(&primitives))) { continue; }
        let p = lens_panel(indices[slot], slot);
        if (!lens_registered(p, slot)) { continue; }
        let shape = lens_shape(p);
        let kind = lens_coverage_kind(p.a.xy, shape, xy - half_px, xy + half_px);
        split = split || kind == 1u;
        if (kind != 0u && lens_side((abs(xy - p.a.xy) + half_px) / shape.scale, shape) > -shape.edge) { split = true; }
    }
    let footprint = chat_lens_hit(xy, half_px, candidates);
    split = split || any(footprint.partial != vec2u(0u));
    if (footprint.id != 0u && lens_side(abs(xy - footprint.surface.center.xy) + half_px, footprint.shape) > -footprint.shape.edge) { split = true; }
    let taps = select(1u, 4u, split);
    let weight = 1.0 / f32(taps);
    var transmitted = vec3f(0.0);
    var reflected = vec3f(0.0);
    var composer_weight = 0.0;
    var transient_weight = 0.0;
    var bar_replay_weight = 0.0;
    var foreground_replay_weight = 0.0;
    var stacked_replay_weight = 0.0;
    var any_glass = false;
    for (var tap = 0u; tap < taps; tap++) {
        var offset = vec2f(0.0);
        if (split) { offset = (vec2f(f32(tap & 1u), f32(tap >> 1u)) - 0.5) * 0.5; }
        let sample_pixel = pixel + offset;
        let sample_xy = screen_xy(sample_pixel + 0.5, size);
        var hit = center;
        if (split) { hit = screen_hit(sample_xy, indices, candidates); }
        var band = screen_band(hit, sample_pixel);
        any_glass = any_glass || hit.owner != 0u;
        if (hit.owner == 3000u) { composer_weight += weight; }
        if (hit.owner >= CHAT_GUIDE_BASE) { transient_weight += weight; }
        if (band == SOURCE_TOPBAR) { bar_replay_weight += weight; }
        if (band == SOURCE_TOPBAR || (band == SOURCE_LOWER && u.glass_optics.y != 0.0)) { foreground_replay_weight += weight; }
        if (band == SOURCE_LOWER && hit.slot == CHAT_SLOT && u.glass_optics.y == 0.0) { stacked_replay_weight += weight; }
        // Mixed Composer air belongs to Lower too: the later sharp-ink mask
        // removes only the measured glass/stack area, with no doubled text.
        if (hit.owner == 0u && u.glass_optics.y == 0.0 && screen_crop_live(lens_source.crop) &&
            ui_style.appearances[0].extra.z == 1.0 && split) {
            let clip = chat_composer_clip();
            if (chat_composer_coverage(clip, xy - half_px, xy + half_px) != 0u) { band = SOURCE_LOWER; }
        }
        transmitted += weight * screen_transmit(hit, sample_pixel, size, band);
        if (LENS_GLASS_REFLECTIONS) { reflected += weight * screen_reflect(hit, sample_xy, sample_pixel, size); }
    }
    var guide = vec4f(0.0);
    var key = 1.0;
    if (center.owner != 0u) {
        guide = vec4f(center.face.normal.xy, LENS_CAMERA_Z - center.z, f32(center.owner));
        if (center.slot < 4u) { key = f32(2u + center.slot); }
        else { key = f32(6u + center.owner - CHAT_GUIDE_BASE); }
    }
    if (split) { key = 0.0; }
    var reflection_alpha = 1.0;
    if (split && composer_weight > 0.0 && ui_style.appearances[0].extra.z == 1.0) {
        key = round((COMPOSER_MIX - clamp(composer_weight, 0.0, 1.0)) * 256.0) / 256.0;
        reflection_alpha = clamp(transient_weight, 0.0, 1.0);
    } else if (bar_replay_weight > 0.0) {
        key = select(-0.5, 128.0 + key, key > 0.0);
        if (bar_replay_weight < 1.0) { key = -0.75; }
    }
    if (stacked_replay_weight > 0.0) {
        foreground_replay_weight = 1.0 - max(0.0, transient_weight - stacked_replay_weight);
    }
    // Fractional subunits are coverage, independent of the center owner.
    guide.w += 0.5 * clamp(foreground_replay_weight, 0.0, 1.0);
    if (!any_glass) {
        key = 1.0;
        guide = vec4f(0.0);
        transmitted = lens_background(pixel);
    }
    let q = vec2i(gid.xy);
    textureStore(out_color, q, vec4f(screen_hdr(transmitted + reflected), key));
    textureStore(out_reflection, q, vec4f(screen_hdr(reflected), reflection_alpha));
    textureStore(out_guide, q, guide);
}
