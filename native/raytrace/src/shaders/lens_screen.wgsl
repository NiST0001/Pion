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
@group(0) @binding(19) var previous_guide: texture_2d<f32>;
override LENS_GLASS_REFLECTIONS: bool = true;

fn screen_layer_rank(s: ChatPatch) -> u32 {
    if (s.half.w == 1.0) { return 4u; }
    if (s.half.w == 4.0 || s.half.w == 5.0 || s.half.w == 6.0) { return 2u; }
    if (s.half.w == CHAT_FOREGROUND) { return select(4u,5u,s.center.z+s.half.z > UI_EMITTER_PLANE_Z); }
    return 1u;
}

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
fn screen_hit(xy: vec2f, indices: vec4u, candidates: ChatMask) -> ScreenHit {
    var hit: ScreenHit;
    hit.z = -1.0e20;
    hit.slot = 4u;
    let count = min(u.counts.x, arrayLength(&primitives));
    let layered = lens_source.base.y != 0u;
    for (var slot = 0u; slot < 4u; slot++) {
        if (indices[slot] >= count) { continue; }
        let p = lens_panel(indices[slot], slot);
        if (!lens_registered(p, slot)) { continue; }
        let rank = select(3u, 4u, slot == 1u);
        if (layered && (lens_source.base.y != rank || bitcast<u32>(primitives[indices[slot]].a.z+primitives[indices[slot]].b.z) != lens_source.base.z)) { continue; }
        if (slot == 0u && (any(xy < lens_source.composer_clip.xy) || any(xy > lens_source.composer_clip.zw))) { continue; }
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
    if (layered) {
        // Scope decides the eventual front owner; its covered optical donors
        // remain alive underneath the Composer and Topbar.
        if (indices.x < count) {
            let p = lens_panel(indices.x,0u);
            hit.composer_under = lens_registered(p,0u) && lens_face(xy-p.a.xy,lens_shape(p)).covered &&
                all(xy >= lens_source.composer_clip.xy) && all(xy <= lens_source.composer_clip.zw);
        }
        var mask = candidates;
        loop {
            let id = chat_mask_next(&mask);
            if (id == CHAT_CAPACITY) { break; }
            let slab = u.chat_patches[id];
            if (screen_layer_rank(slab) != lens_source.base.y ||
                bitcast<u32>(slab.center.z+slab.half.z) != lens_source.base.z) { continue; }
            if (any(xy < slab.clip.xy) || any(xy >= slab.clip.zw)) { continue; }
            let shape = chat_shape(slab);
            let face = lens_face(xy-slab.center.xy,shape);
            let z = slab.center.z+face.height;
            if (!face.covered || z >= LENS_CAMERA_Z) { continue; }
            hit.primitive = chat_primitive(slab,shape,u.viewport.w,CHAT_GUIDE_BASE+id);
            hit.shape = shape; hit.face = face; hit.surface = slab;
            hit.owner = CHAT_GUIDE_BASE+id; hit.slot = CHAT_SLOT; hit.z = z;
            break; // equal-seat reverse paint replaces, without extra thickness
        }
        return hit;
    }
    let mounted_mask = chat_mounted_mask(candidates);
    var chat = chat_sample_hit(xy, chat_mask_and_not(candidates, mounted_mask));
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
    let foreground = lens_source.foreground_crop;
    let size = u.viewport.xy;
    return lens_source.base.w != 0u && all(textureDimensions(raster_background) == size) &&
        all(textureDimensions(composer_crop) == vec2u(max(max(lower.z, bar.z), foreground.z), lower.w + bar.w + foreground.w)) &&
        all(crop.zw > vec2u(0u)) && all(crop.xy <= size) && all(crop.zw <= size - min(crop.xy, size));
}
fn screen_inside_crop(pixel: vec2f, crop: vec4u) -> bool {
    return screen_crop_live(crop) && all(pixel >= vec2f(crop.xy)) && all(pixel < vec2f(crop.xy + crop.zw));
}

// Real foreground ownership comes from the replay ticket, never from the
// existence of a Raised card. Composer-local Raised keeps the Lower source.
fn screen_band(hit: ScreenHit, pixel: vec2f) -> LensSourceBand {
    if (hit.owner == 3003u && screen_inside_crop(pixel, lens_source.topbar_crop)) { return SOURCE_TOPBAR; }
    let foreground_id = u32(u.glass_optics.y);
    if (foreground_id != 0u && hit.owner == foreground_id && hit.surface.half.w == CHAT_FOREGROUND &&
        screen_inside_crop(pixel, lens_source.foreground_crop)) { return SOURCE_FOREGROUND; }
    if (lens_source.base.y == 4u) { return SOURCE_WALL; }
    if (!screen_inside_crop(pixel, lens_source.crop)) { return SOURCE_WALL; }
    if (ui_style.appearances[0].extra.z == 1.0 && hit.composer_under &&
        (hit.slot == 0u || (chat_raised_kind(hit.surface) && !chat_scope_applies(hit.surface, 0u)
            && hit.surface.center.z + hit.surface.half.z <= UI_EMITTER_PLANE_Z))) {
        return SOURCE_LOWER;
    }
    return SOURCE_WALL;
}

// Positive-weight reconstruction on the same fractional mip and source layer.
// Quality changes the footprint sampling density, independently of blur strength.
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
fn screen_frost(backdrop: texture_2d_array<f32>, layer: i32, pixel: vec2f, size: vec2f, sigma: f32) -> vec3f {
    let quality = u32(clamp(round(u.reserved2.x), 1.0, 3.0));
    if (quality == 1u) { return screen_frost_four(backdrop, layer, pixel, size, sigma); }
    let directions = array<vec2f, 8>(vec2f(1.0, 0.0), vec2f(0.70710678, 0.70710678),
        vec2f(0.0, 1.0), vec2f(-0.70710678, 0.70710678), vec2f(-1.0, 0.0),
        vec2f(-0.70710678, -0.70710678), vec2f(0.0, -1.0), vec2f(0.70710678, -0.70710678));
    let lod = clamp(log2(max(sigma, 1.0)) - 1.0, 0.0, f32(textureNumLevels(backdrop) - 1u));
    let uv = (pixel + 0.5) / size;
    let radius = vec2f(max(sigma, 1.0)) / size;
    var sum = vec3f(0.0);
    for (var i = 0u; i < 8u; i++) {
        if (quality == 2u) {
            sum += screen_frost_tap(backdrop, layer, uv + directions[i] * radius * 0.70710678, lod) * 0.125;
        } else {
            // Two symmetric rings retain the low-quality kernel's covariance.
            // Denser positive samples remove its four-corner block pattern.
            sum += screen_frost_tap(backdrop, layer, uv + directions[i] * radius * 0.38268343, lod) * 0.0625;
            let rotated = vec2f(directions[i].x - directions[i].y, directions[i].x + directions[i].y) * 0.70710678;
            sum += screen_frost_tap(backdrop, layer, uv + rotated * radius * 0.92387953, lod) * 0.0625;
        }
    }
    return sum;
}
fn screen_background(pixel: vec2f, size: vec2f, sigma: f32, band: LensSourceBand) -> vec3f {
    let bounded = clamp(pixel, vec2f(0.0), size - 1.0);
    // Preserve the exact clear helper, including its integer-texel bypass.
    if (!(sigma > 0.0)) { return lens_transmission_background(bounded, size, band); }
    let mask = u32(u.glass_optics.w);
    var blurred: vec3f;
    if (band != SOURCE_WALL && (mask & band) != 0u) {
        let layer = lens_band_layer(mask, band);
        blurred = screen_frost(composer_frost, layer, bounded, size, sigma);
    } else if (band != SOURCE_WALL) {
        // A missing band mip is a clear same-band sample, never another band.
        return lens_transmission_background(bounded, size, band);
    } else {
        blurred = screen_frost(frost_scene, 0, bounded, size, sigma);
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
    var sigma = select(bitcast<f32>(u.reserved0[1].z), u.glass_optics.z, band == SOURCE_FOREGROUND);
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
    if (lens_source.base.y == 0u) {
        color += max(hit.base_coating.rgb, vec3f(0.0)) * (0.08 * base_alpha * base_alpha);
    }
    return color;
}

// Source area and boundary length budget each finite footprint; broadening
// lowers its peak. These source-plane measures are independent of the screen AABB:
// a diagonal capsule retains its slant, radius and two authored endpoints.
fn screen_light_measure(light: UiLight) -> vec2f {
    let pi = 3.14159265;
    if (ui_light_kind(light) == 2.0) {
        let span = length(light.position.zw - light.position.xy);
        let radius = 0.5 * light.shape.z;
        return vec2f(2.0 * radius * span + pi * radius * radius, 2.0 * span + 2.0 * pi * radius);
    }
    if (ui_is_trapezoid(light)) {
        let bottom = light.position.z;
        let top = light.shape.y;
        let height = 2.0 * light.shape.z;
        return vec2f((bottom + top) * height,
            2.0 * (bottom + top + length(vec2f(bottom - top, height))));
    }
    if (ui_light_kind(light) == UI_LIGHT_FILM_BAND) {
        // Two vertical ends, with straight top and bottom between them.
        let span = light.position.z - light.position.x;
        let ends = light.shape.yz - light.position.yw;
        let slopes = vec2f(light.shape.z - light.shape.y, light.position.w - light.position.y);
        return vec2f(0.5 * span * (ends.x + ends.y),
            ends.x + ends.y + length(vec2f(span, slopes.x)) + length(vec2f(span, slopes.y)));
    }
    let radius = light.shape.y;
    if (ui_light_kind(light) == 1.0) {
        let inner = max(0.0, radius - 0.5 * light.shape.z);
        let outer = radius + 0.5 * light.shape.z;
        return vec2f(pi * (outer - inner) * (outer + inner), 2.0 * pi * (outer + inner));
    }
    return vec2f(pi * radius * radius, 2.0 * pi * radius);
}
fn screen_cross_measure(material: UiMaterial) -> vec2f {
    let scale = bitcast<vec2f>(material.indices.yz);
    let rot = normalize(material.shape.xy);
    let axes = vec2f(length(rot * scale), length(vec2f(-rot.y, rot.x) * scale));
    let short_arm = min(material.position.w, material.shape.z);
    let long_arm = max(material.position.w, material.shape.z);
    return vec2f(4.0 * short_arm * (2.0 * long_arm - short_arm) * scale.x * scale.y,
        4.0 * long_arm * (axes.x + axes.y));
}

// Same bounded SDF Gaussian for regular lights and the transformed attachment.
// Roughness is an angular spread: only the real lamp/receiver Z separation
// turns it into a screen-space footprint. The physical-pixel floor avoids
// subpixel flicker; no viewport-independent orange disk is added to thin lamps.
fn screen_emitter_lobe(distance: f32, measure: vec2f, gap: f32, roughness: f32, pixel: f32) -> f32 {
    if (!(measure.x > 0.0 && measure.y > 0.0 && gap > 0.0)) { return 0.0; }
    let slope = clamp(roughness, 0.0, 0.35);
    let spread = 2.0 * slope * slope * gap;
    let variance = 0.25 * pixel * pixel + spread * spread;
    let sigma = sqrt(variance);
    let outside = max(distance, 0.0);
    // Integral of exp2(-d²/variance) outside a convex finite source:
    // perimeter * sqrt(pi/ln(2))/2 * sigma + pi/ln(2) * variance.
    // Rings and the cross use the same conservative boundary-area budget.
    let energy = measure.x / (measure.x + 1.06446702 * measure.y * sigma + 4.53236014 * variance);
    let core = energy * exp2(-outside * outside / variance);
    // A rough finite emitter has a bright core and a longer, softer shoulder.
    // Keep the core intact; a separately normalized shoulder uses at most half
    // a source budget, giving soft inward falloff without a uniform glass fill.
    let shoulder = max(0.5 * pixel, 2.8 * slope * gap);
    let shoulder_area = shoulder * shoulder;
    let shoulder_energy = measure.x / (measure.x + 0.78539816 * measure.y * shoulder + 3.14159265 * shoulder_area);
    let tail = 1.0 + outside * outside / shoulder_area;
    let shoulder_weight = min(0.5, 0.75 * slope / (slope + 0.08));
    return core + shoulder_weight * shoulder_energy / (tail * tail);
}

// Intersect the reflected view direction with the actual emitting plane.
// Fade continuously as it grazes that plane; the bounded denominator prevents
// an unbounded screen search. No march or angular/area integration is needed.
fn screen_emitter_site(xy: vec2f, normal: vec3f, gap: f32) -> vec3f {
    let ray = reflect(-LENS_VIEW, normal);
    let travel = gap / max(ray.z, 0.12);
    return vec3f(xy + ray.xy * travel, smoothstep(0.0, 0.12, ray.z));
}

// Finite lamps have a concentrated radiance scale separate from the low-frequency
// environment. Real receiving angle shapes the highlight; sliders retain their
// original linear range. This never changes directly visible lamp emission.
fn screen_emitter_response(normal: vec3f, direction: vec3f) -> f32 {
    let facing = clamp(dot(normal, direction) * inverseSqrt(max(dot(direction, direction), 1.0e-12)), 0.0, 1.0);
    let grazing = 1.0 - facing;
    return 0.24 + 0.76 * grazing * grazing;
}

fn screen_environment(hit: ScreenHit, pixel: vec2f, size: vec2f, roughness: f32) -> vec3f {
    let normal = hit.face.normal;
    let band = screen_band(hit, pixel);
    // Reuse this frame's RGB backdrop, including the admitted local replay.
    // A broad mip is an environment footprint, independent of transmission Frost.
    let offset = normal.xy * vec2f(-1.0, 1.0) * min(0.12 * size.y, 96.0);
    let site = clamp(pixel + offset, vec2f(0.0), size - 1.0);
    if (!(roughness > 0.0)) { return lens_transmission_background(site, size, band); }
    let spread = max(1.0, roughness * min(0.12 * size.y, 96.0));
    let uv = (site + 0.5) / size;
    let mask = u32(u.glass_optics.w);
    if (band != SOURCE_WALL && (mask & band) != 0u) {
        let layer = lens_band_layer(mask, band);
        let lod = clamp(log2(spread), 0.0, f32(textureNumLevels(composer_frost) - 1u));
        return screen_frost_tap(composer_frost, layer, uv, lod);
    }
    // No replay mip means clear same-band color, rather than another band's ink.
    if (band != SOURCE_WALL) { return lens_transmission_background(site, size, band); }
    let lod = clamp(log2(spread), 0.0, f32(textureNumLevels(frost_scene) - 1u));
    return screen_frost_tap(frost_scene, 0, uv, lod);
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
    if (!lower_bar) {
        let contour = 0.25 + 0.75 * smoothstep(0.0, 0.25, bevel);
        reflected += screen_environment(hit, pixel, size, roughness) * (fresnel * contour);
    }
    let count = min(ui_material.indices.w, arrayLength(&ui_lights));
    for (var id = 0u; id < count; id++) {
        let light = ui_lights[id];
        if (!(light.color.w > 0.0) || !ui_light_emits_toward(light, xy)) { continue; }
        let plane = direct_light_plane(light);
        if (!(plane > hit.z)) { continue; }
        let site = screen_emitter_site(xy, normal, plane - hit.z);
        if (!(site.z > 0.0)) { continue; }
        let receiver = site.xy;
        let nearest = clamp(receiver, light.params.xy, light.params.zw);
        // Outside the existing support window even the closest point of the
        // clipped box contributes zero. Skip mount, SDF and area math there.
        if (any(abs(receiver - nearest) >= vec2f(256.0 * light.shape.w))) { continue; }
        let incident = vec3f(nearest - xy, plane - hit.z);
        if (dot(normal, incident) <= 0.0) { continue; }
        let support = ui_regular_support(light, receiver);
        if (!(support > 0.0)) { continue; }
        // A clipped-away part cannot remain the closest bright source.
        // This is a bounded screen lobe, with the actual source plane above.
        let distance = max(max(ui_light_distance(light, receiver), 0.0), length(receiver - nearest));
        let lobe = screen_emitter_lobe(distance, screen_light_measure(light), plane - hit.z, roughness, 1.0 / size.y);
        let response = screen_emitter_response(normal, incident);
        reflected += max(light.color.rgb, vec3f(0.0)) * (light.color.w * support * lobe * response * site.z);
    }
    // Attachment cross shares its actual transformed finite shape. Resolve
    // continues to draw its directly visible body after the glass pass.
    if (hit.owner != 3001u && hit.z < UI_EMITTER_PLANE_Z && ui_cross_geometry_valid(ui_material)) {
        let site = screen_emitter_site(xy, normal, UI_EMITTER_PLANE_Z - hit.z);
        let receiver = site.xy;
        let support = site.z * ui_cross_support(ui_material, 1.0 / size.y, receiver);
        if (support > 0.0) {
            let distance = ui_cross_distance(ui_material, receiver);
            let lobe = screen_emitter_lobe(distance, screen_cross_measure(ui_material),
                UI_EMITTER_PLANE_Z - hit.z, roughness, 1.0 / size.y);
            let response = screen_emitter_response(normal, vec3f(receiver - xy, UI_EMITTER_PLANE_Z - hit.z));
            reflected += max(ui_style.emission_color.rgb, vec3f(0.0)) *
                (max(ui_material.shape.w, 0.0) * support * lobe * response);
        }
    }
    return reflected * clamp(strength, 0.0, 4.0);
}

fn screen_hdr(color: vec3f) -> vec3f { return clamp(color, vec3f(0.0), vec3f(65504.0)); }

fn screen_layer_tone(c: vec3f) -> vec3f {
    let x = max(c,vec3f(0.0));
    if ((u.counts.w & 2u) != 0u) { return min(x,vec3f(1.0)); }
    return clamp((x*(2.51*x+0.03))/(x*(2.43*x+0.59)+0.14),vec3f(0.0),vec3f(1.0));
}
fn screen_layer_coat(hit: ScreenHit, t: vec3f, r: vec3f) -> vec3f {
    if (hit.owner == 0u) { return t+r; }
    var coating = bitcast<vec4f>(u.reserved0[0]);
    if (hit.slot < 4u) { coating = ui_style.appearances[hit.slot].coating; }
    let opacity = clamp(coating.a,0.0,1.0);
    if (opacity == 0.0) { return t+r; }
    let exposure = max(u.look.x,1.0e-7);
    let original = screen_layer_tone((t+r)*exposure);
    let mapped = clamp(mix(original,screen_layer_tone(r*exposure)+clamp(coating.rgb,vec3f(0.0),vec3f(1.0))*0.08,
        opacity*opacity),vec3f(0.0),vec3f(1.0));
    var recovered = mapped;
    if ((u.counts.w & 2u) == 0u) {
        let a = 2.51-2.43*mapped; let b = 0.03-0.59*mapped; let k = 0.14*mapped;
        let root = sqrt(b*b+4.0*a*k);
        recovered = select((root-b)/(2.0*a),2.0*k/max(root+b,vec3f(1.0e-7)),b >= vec3f(0.0));
    }
    return select(recovered/exposure,t+r,original == mapped);
}

@compute @workgroup_size(8,8,1)
fn lens_main(@builtin(global_invocation_id) gid: vec3u, @builtin(workgroup_id) tile: vec3u,
        @builtin(local_invocation_index) lane: u32) {
    let size = vec2f(u.viewport.xy);
    let tile_a = screen_xy(vec2f(tile.xy * 8u), size);
    let tile_b = screen_xy(vec2f(tile.xy * 8u + 8u), size);
    // Padded lanes join both barriers before the viewport return.
    if (lane < CHAT_MASK_WORDS) { atomicStore(&chat_tile_bits[lane], 0u); }
    workgroupBarrier();
    chat_tile_test(lane, min(tile_a, tile_b) - 2.0e-6, max(tile_a, tile_b) + 2.0e-6);
    workgroupBarrier();
    if (any(gid.xy >= u.viewport.xy)) { return; }
    let candidates = chat_tile_mask();
    let indices = vec4u(lens_source.base.x, ui_material.indices.x, ui_style.indices.xy);
    var composer_seat = lens_source.base.y == 0u;
    if (lens_source.base.y == 3u && indices.x < min(u.counts.x,arrayLength(&primitives))) {
        let p = primitives[indices.x];
        composer_seat = bitcast<u32>(p.a.z+p.b.z) == lens_source.base.z;
    }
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
        var kind = lens_coverage_kind(p.a.xy, shape, xy - half_px, xy + half_px);
        if (slot == 0u) {
            kind = chat_composer_coverage(chat_composer_clip(), xy - half_px, xy + half_px);
        }
        split = split || kind == 1u;
        if (kind != 0u && lens_side((abs(xy - p.a.xy) + half_px) / shape.scale, shape) > -shape.edge) { split = true; }
    }
    let footprint = chat_lens_hit(xy, half_px, candidates);
    split = split || chat_mask_any(footprint.partial);
    if (footprint.id != 0u && lens_side(abs(xy - footprint.surface.center.xy) + half_px, footprint.shape) > -footprint.shape.edge) { split = true; }
    // Each bounded layer uses the same four geometric area samples. This
    // also catches scoped donors whose ordinary ownership footprint is hidden.
    let area_split = split || lens_source.base.y != 0u;
    let taps = select(1u, 4u, area_split);
    let weight = 1.0 / f32(taps);
    var transmitted = vec3f(0.0);
    var reflected = vec3f(0.0);
    var composer_weight = 0.0;
    var transient_weight = 0.0;
    var lower_replay_weight = 0.0;
    var lower_clip_weight = 0.0;
    var bar_replay_weight = 0.0;
    var foreground_replay_weight = 0.0;
    var stacked_replay_weight = 0.0;
    var any_glass = false;
    for (var tap = 0u; tap < taps; tap++) {
        var offset = vec2f(0.0);
        if (area_split) { offset = (vec2f(f32(tap & 1u), f32(tap >> 1u)) - 0.5) * 0.5; }
        let sample_pixel = pixel + offset;
        let sample_xy = screen_xy(sample_pixel + 0.5, size);
        var hit = center;
        if (area_split) { hit = screen_hit(sample_xy, indices, candidates); }
        var band = screen_band(hit, sample_pixel);
        if (screen_inside_crop(sample_pixel, lens_source.crop) &&
            all(sample_xy >= lens_source.composer_clip.xy) && all(sample_xy <= lens_source.composer_clip.zw)) {
            lower_clip_weight += weight;
        }
        any_glass = any_glass || hit.owner != 0u;
        if (hit.owner == 3000u) { composer_weight += weight; }
        if (hit.owner >= CHAT_GUIDE_BASE) { transient_weight += weight; }
        if (band == SOURCE_LOWER && hit.slot == CHAT_SLOT) { stacked_replay_weight += weight; }
        // Mixed Composer air belongs to Lower too: the later sharp-ink mask
        // removes only the measured glass/stack area, with no doubled text.
        if (composer_seat && hit.owner == 0u && screen_inside_crop(sample_pixel, lens_source.crop) &&
            all(sample_xy >= lens_source.composer_clip.xy) && all(sample_xy <= lens_source.composer_clip.zw) &&
            ui_style.appearances[0].extra.z == 1.0 && split) {
            let clip = chat_composer_clip();
            if (chat_composer_coverage(clip, xy - half_px, xy + half_px) != 0u) { band = SOURCE_LOWER; }
        }
        if (band == SOURCE_LOWER) { lower_replay_weight += weight; }
        if (band == SOURCE_TOPBAR) { bar_replay_weight += weight; }
        if (band == SOURCE_FOREGROUND) { foreground_replay_weight += weight; }
        let t = screen_transmit(hit, sample_pixel, size, band);
        var r = vec3f(0.0);
        if (LENS_GLASS_REFLECTIONS) { r = screen_reflect(hit, sample_xy, sample_pixel, size); }
        if (lens_source.base.y != 0u) { transmitted += weight * screen_layer_coat(hit,t,r); }
        else { transmitted += weight*t; reflected += weight*r; }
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
        key = select(-0.5, 512.0 + key, key > 0.0);
        if (bar_replay_weight < 1.0) { key = -0.75; }
    }
    if (stacked_replay_weight > 0.0) {
        lower_replay_weight = min(lower_clip_weight, max(lower_replay_weight,
            1.0 - max(0.0, transient_weight - stacked_replay_weight) - bar_replay_weight));
    }
    // Three independent base-five coverage digits; integer bits keep the owner.
    let lower_count = round(4.0 * clamp(lower_replay_weight, 0.0, 1.0));
    let topbar_count = round(4.0 * clamp(bar_replay_weight, 0.0, 1.0));
    let foreground_count = round(4.0 * clamp(foreground_replay_weight, 0.0, 1.0));
    guide.w += (lower_count + 5.0 * topbar_count + 25.0 * foreground_count) / 256.0;
    if (!any_glass) {
        key = 1.0;
        guide = vec4f(0.0);
        transmitted = lens_background(pixel);
    }
    let q = vec2i(gid.xy);
    if (lens_source.base.y != 0u) {
        let previous = textureLoad(previous_guide,q,0);
        let digits = u32(round(fract(previous.w)*256.0));
        let current = u32(round(fract(guide.w)*256.0));
        let lower = min(4u,digits%5u+current%5u);
        let bar = min(4u,(digits/5u)%5u+(current/5u)%5u);
        let popup = min(4u,(digits/25u)%5u+(current/25u)%5u);
        if (center.owner == 0u) { guide = vec4f(previous.xyz,floor(previous.w)); }
        else { guide.w = floor(guide.w); }
        guide.w += f32(lower+5u*bar+25u*popup)/256.0;
        // Retain the last contributing seat's display-filter metadata in air.
        if (!any_glass && lens_source.base.y != 7u) { key = textureLoad(raster_background,q,0).a; }
    }
    textureStore(out_color, q, vec4f(screen_hdr(transmitted + reflected), key));
    textureStore(out_reflection, q, vec4f(screen_hdr(reflected), reflection_alpha));
    textureStore(out_guide, q, guide);
}
