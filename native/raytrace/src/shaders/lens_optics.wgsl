// SPDX-License-Identifier: MIT
// Assemble with media sampling, finite area geometry and reflected lamp radiance.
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

// @lens:reflect
// Pipeline recipe only. Internal reflections used to trace T remain active.
override LENS_GLASS_REFLECTIONS: bool = true;
override LENS_REFLECTION_QUALITY: u32 = 0u;
// @lens:end
// @lens:cache
@group(0) @binding(19) var<storage, read_write> lamp_cache: array<u32>;
// @lens:end

const LENS_F0: f32 = 0.04;
// Each node is a certified finite-wall exit of one internal Fresnel branch.
const LENS_T_EXITS: u32 = 6u;
struct LensExit { local: vec3f, distance: f32, normal: vec3f }
struct LensThrough { pixel: vec2f, distance: f32, power: f32, base_distance: f32 }
struct LensBend { nodes: array<LensThrough, LENS_T_EXITS>, count: u32 }

// Convex membership of the same swept L4 profile as lens_face.
fn lens_swept_field(a: vec3f, shape: LensShape) -> f32 {
    let d = lens_side(abs(a.xy), shape);
    if (shape.edge <= 0.0) { return d; } // Z already clipped.
    let roll = max(vec2f(0.0), 1.0 + vec2f(d, abs(a.z) - shape.half_size.z) / shape.edge);
    let squared = roll * roll;
    return dot(squared, squared) - 1.0;
}

fn lens_segment_field_bound(a: vec3f, b: vec3f, shape: LensShape) -> f32 {
    return lens_swept_field(max(max(min(a, b), -max(a, b)), vec3f(0.0)), shape);
}

fn lens_segment_bounds(o: vec3f, delta: vec3f, p: Primitive, shape: LensShape, start: f32) -> vec2f {
    let lower = vec3f(shape.left * shape.scale.x, -p.b.y, -p.b.z);
    var lo = start;
    var hi = 1.0;
    for (var axis = 0u; axis < 3u; axis++) {
        if (delta[axis] == 0.0) {
            if (o[axis] < lower[axis] || o[axis] > p.b[axis]) { return vec2f(0.0); }
        } else {
            let a = (lower[axis] - o[axis]) / delta[axis];
            let b = ( p.b[axis] - o[axis]) / delta[axis];
            lo = max(lo, min(a, b));
            hi = min(hi, max(a, b));
        }
    }
    return vec2f(lo, hi);
}

fn lens_segment_hits(origin: vec3f, delta: vec3f, p: Primitive, start: f32) -> bool {
    return lens_shaped_segment_hits(origin, delta, p, lens_shape(p), start);
}

fn lens_shaped_segment_hits(origin: vec3f, delta: vec3f, p: Primitive, shape: LensShape, start: f32) -> bool {
    let o = origin - p.a.xyz;
    let range = lens_segment_bounds(o, delta, p, shape, start);
    if (range.x >= range.y) { return false; }
    let inv_scale = vec3f(1.0 / shape.scale, 1.0);
    var a = (o + range.x * delta) * inv_scale;
    var b = (o + range.y * delta) * inv_scale;
    // Minimize the convex field on the clipped segment. The component-wise
    // closest point of its bounding box gives a conservative lower bound,
    // including for the final unresolved interval near a grazing contact.
    for (var step = 0u; step < 12u; step++) {
        if (lens_segment_field_bound(a, b, shape) > 0.0) { return false; }
        let left = mix(a, b, 1.0 / 3.0);
        let right = mix(a, b, 2.0 / 3.0);
        let fl = lens_swept_field(left, shape);
        let fr = lens_swept_field(right, shape);
        if (min(fl, fr) <= 0.0) { return true; }
        if (fl <= fr) { b = right; }
        if (fr <= fl) { a = left; }
    }
    return lens_segment_field_bound(a, b, shape) <= 0.0;
}

// @lens:reflect
fn lens_blocked(origin: vec3f, end: vec3f, skip: u32) -> bool {
    // Preserve the origin gap used by ascending emitter segments, measured
    // along Z in either direction. The caller supplies the finite endpoint.
    let delta = end - origin;
    let dz = abs(delta.z);
    if (dz <= LENS_Z_EPS) { return false; }
    let start = LENS_Z_EPS / dz;
    let indices = vec4u(lens_source.base.x, ui_material.indices.x, ui_style.indices.xy);
    let count = min(u.counts.x, arrayLength(&primitives));
    for (var slot = 0u; slot < 4u; slot++) {
        if (slot == skip || indices[slot] >= count) { continue; }
        let p = lens_panel(indices[slot], slot);
        if (lens_registered(p, slot) && lens_segment_hits(origin, delta, p, start)) { return true; }
    }
    // Foreground rectangles and the legacy disc use their actual clipped
    // swept volume, including paths starting outside the projected face.
    for (var id = chat_foreground_start(); id < min(u.viewport.z, CHAT_CAPACITY); id++) {
        let pane = u.chat_patches[id];
        if (skip == MOUNTED_SLOT && pane.half.w == 1.0) { continue; }
        if (skip == CHAT_SLOT && chat_raised_kind(pane)) {
            let face = chat_face(pane, chat_shape(pane), origin.xy);
            if (face.covered && abs(origin.z - pane.center.z - face.height) <= LENS_Z_EPS) { continue; }
        }
        if (chat_segment_hits(pane, origin, end, start)) { return true; }
    }
    return false;
}

fn lens_fresnel(cosine: f32) -> f32 {
    let x = 1.0 - clamp(cosine, 0.0, 1.0);
    let x2 = x * x;
    return LENS_F0 + (1.0 - LENS_F0) * (x2 * x2 * x);
}

// @lens:end
fn lens_t_fresnel(ci: f32, ct: f32, eta: f32) -> f32 {
    // Unpolarized power. The refracting branch loses its weight continuously
    // at the critical angle and the reflected branch retains that power.
    let s = (eta * ci - ct) / (eta * ci + ct);
    let p = (ci - eta * ct) / (ci + eta * ct);
    return 0.5 * (s * s + p * p);
}

fn lens_t_flat(face: LensFace) -> bool {
    return face.normal.z == 1.0 && all(face.normal.xy == vec2f(0.0));
}

fn lens_exit_normal(pos: vec3f, shape: LensShape) -> vec3f {
    let gradient = lens_signed_gradient(pos.xy, shape);
    if (shape.clipped && shape.edge <= 0.0) { return normalize(vec3f(gradient / shape.scale, 0.0)); }
    let roll = max(vec2f(0.0), 1.0 + vec2f(lens_side(abs(pos.xy), shape), abs(pos.z) - shape.half_size.z) / shape.edge);
    return normalize(vec3f(gradient * (roll.x * roll.x * roll.x) / shape.scale,
        select(-1.0, 1.0, pos.z >= 0.0) * (roll.y * roll.y * roll.y)));
}

fn lens_volume_exit(o: vec3f, dir: vec3f, shape: LensShape) -> LensExit {
    // Parameterize in shape space while retaining world distance. The affine
    // ellipse and the intersecting left cut share the very same volume as
    // lens_face. The clip rectangle of a chat patch affects coverage only.
    let inv_scale = vec3f(1.0 / shape.scale, 1.0);
    let a = o * inv_scale;
    let v = dir * inv_scale;
    let lower = vec3f(shape.left, -shape.half_size.yz);
    let upper = shape.half_size;
    var hi = 1.0e20;
    var plane = 0u;
    for (var axis = 0u; axis < 3u; axis++) {
        if (abs(v[axis]) <= 1.0e-15) { continue; }
        let t = (select(lower[axis], upper[axis], v[axis] > 0.0) - a[axis]) / v[axis];
        if (t < hi) { hi = t; plane = axis; }
    }
    if (hi <= 0.0) { return LensExit(); }
    var n = vec3f(0.0);
    n[plane] = select(-1.0, 1.0, v[plane] > 0.0);
    let bound = fma(v, vec3f(hi), a);
    if (lens_swept_field(bound, shape) <= 0.0) {
        // Flat faces and the explicit left cut hit exact box planes.
        return LensExit(fma(dir, vec3f(hi), o), hi, n);
    }
    // A rounded side/shoulder wins. An interior witness must precede the
    // outer bound; convexity then certifies a unique outward crossing.
    // Starting on an interface can leave a few ULPs of error, so don't use
    // t=0 itself as the witness for an internal reflection.
    var lo = hi * 0.5;
    for (var step = 0u; step < 14u; step++) {
        if (lens_swept_field(fma(v, vec3f(lo), a), shape) < 0.0) { break; }
        lo *= 0.5;
    }
    if (lens_swept_field(fma(v, vec3f(lo), a), shape) >= 0.0) { return LensExit(); }
    for (var step = 0u; step < 20u; step++) {
        let t = 0.5 * (lo + hi);
        if (lens_swept_field(fma(v, vec3f(t), a), shape) > 0.0) { hi = t; }
        else { lo = t; }
    }
    // Start the next leg at the inner bracket, with the interface normal at
    // the bracket midpoint; no geometric travel is added by a normal bias.
    n = lens_exit_normal(fma(v, vec3f(0.5 * (lo + hi)), a), shape);
    return LensExit(fma(dir, vec3f(lo), o), lo, n);
}

// Only opaque registered panels can block a bent wall ray. Cache their
// slot mask for this pixel, including all footprint nodes and internal exits.
var<private> lens_t_blockers: u32;
var<private> lens_t_blockers_loaded: bool;

fn lens_t_occluded(a: vec3f, b: vec3f, indices: vec4u, skip: u32) -> bool {
    if (!lens_t_blockers_loaded) {
        let count = min(u.counts.x, arrayLength(&primitives));
        for (var slot = 0u; slot < 4u; slot++) {
            if (indices[slot] >= count) { continue; }
            let p = lens_panel(indices[slot], slot);
            if (lens_registered(p, slot) && materials[p.data.y].optical.y <= 0.0) {
                lens_t_blockers |= 1u << slot;
            }
        }
        lens_t_blockers_loaded = true;
    }
    var blockers = lens_t_blockers & ~(1u << skip);
    while (blockers != 0u) {
        let slot = firstTrailingBit(blockers);
        blockers &= blockers - 1u;
        if (lens_segment_hits(a, b - a, lens_panel(indices[slot], slot), LENS_Z_EPS / a.z)) { return true; }
    }
    return false;
}

// All Raised scopes retain the same two-slab path at this nominal depth.
fn lens_raised(hit: ChatHit) -> bool {
    return hit.face.covered && chat_raised_kind(hit.surface) &&
        abs(hit.surface.center.z + hit.surface.half.z - 0.36) <= LENS_Z_EPS;
}

struct LensBaseExit { entry: vec3f, point: vec3f, ray: vec3f, distance: f32, power: f32 }

// On a continued leg, more than two distinct dielectric slabs exceed the
// chord budget. Coincident chat slabs remain paint alternatives, not extra media.
fn lens_t_pair_clear(a: vec3f, lower: LensBaseExit, b: vec3f, indices: vec4u, raised: Primitive) -> bool {
    let count = min(u.counts.x, arrayLength(&primitives));
    let high = max(a.z, lower.point.z);
    for (var slot = 0u; slot < 4u; slot++) {
        if (indices[slot] >= count) { continue; }
        let p = lens_panel(indices[slot], slot);
        if (!lens_registered(p, slot) || p.a.z - p.b.z > high) { continue; }
        if (lens_segment_hits(a, lower.entry - a, p, 0.0) ||
            lens_segment_hits(lower.entry, lower.point - lower.entry, p, 0.0) ||
            lens_segment_hits(lower.point, b - lower.point, p, 0.0)) { return false; }
    }
    for (var id = chat_foreground_start(); id < min(u.viewport.z, CHAT_CAPACITY); id++) {
        let pane = u.chat_patches[id];
        if (pane.center.z - pane.half.z > high ||
            all(abs(vec2f(pane.center.z - raised.a.z, pane.half.z - raised.b.z)) <= vec2f(LENS_Z_EPS))) { continue; }
        if (chat_segment_hits(pane, a, lower.entry, 0.0) ||
            chat_segment_hits(pane, lower.entry, lower.point, 0.0) ||
            chat_segment_hits(pane, lower.point, b, 0.0)) { return false; }
    }
    return true;
}

fn lens_t_base_exit(a: vec3f, ray: vec3f, wall: vec3f, base: ChatHit, ior: f32) -> LensBaseExit {
    let delta = wall - a;
    let p = chat_primitive(base.surface, base.shape, u.viewport.w, base.id);
    if (a.z <= p.a.z + p.b.z + LENS_Z_EPS) { return LensBaseExit(); }
    // Clip bounds only certify membership, never create a glass interface.
    let bracket = lens_contact_entry(a - p.a.xyz, delta, p, base.shape, 0.0);
    let entry = a + bracket.y * delta;
    if (bracket.y <= 0.0 || any(entry.xy < base.surface.clip.xy) || any(entry.xy >= base.surface.clip.zw)) {
        if (chat_segment_hits(base.surface, a, wall, 0.0)) { return LensBaseExit(); }
        return LensBaseExit(a, a, ray, 0.0, 1.0);
    }
    let local = entry - p.a.xyz;
    let normal = lens_contact_normal(local, base.shape);
    let ci = -dot(ray, normal);
    if (!(ci > 0.0)) { return LensBaseExit(); }
    let inside = normalize(refract(ray, normal, 1.0 / ior));
    let exit = lens_volume_exit(local, inside, base.shape);
    let end = p.a.xyz + exit.local;
    let ce = dot(inside, exit.normal);
    let k = 1.0 - ior * ior * (1.0 - ce * ce);
    if (!(exit.distance > 0.0 && ce > 0.0 && k > 0.0 && end.z > 0.0) ||
        any(end.xy < base.surface.clip.xy) || any(end.xy >= base.surface.clip.zw)) { return LensBaseExit(); }
    let ct = sqrt(k);
    let out = ior * (inside - ce * exit.normal) + ct * exit.normal;
    if (!(out.z < 0.0)) { return LensBaseExit(); }
    let power = (1.0 - lens_t_fresnel(ci, -dot(inside, normal), 1.0 / ior)) * (1.0 - lens_t_fresnel(ce, ct, ior));
    return LensBaseExit(entry, end, out, exit.distance, power);
}

fn lens_bend(p: Primitive, shape: LensShape, xy: vec2f, front: LensFace, ior: f32,
        px: vec2f, size: vec2f, indices: vec4u, slot: u32, base: ChatHit) -> LensBend {
    var bend: LensBend;
    if (lens_t_flat(front)) {
        let r = lens_t_fresnel(1.0, 1.0, ior);
        var node = LensThrough(px, 2.0 * front.height, (1.0 - r) * (1.0 - r), 0.0);
        if (base.id != 0u) {
            let start = p.a.xyz + vec3f(xy, -front.height);
            let wall = vec3f(start.xy, 0.0);
            let lower = lens_t_base_exit(start, -LENS_VIEW, wall, base, ior);
            if (lower.power <= 0.0) { return bend; }
            if (lower.distance > 0.0) {
                let d = -lower.ray.z;
                let a = px + (lower.point.xy - start.xy) * size.y * LENS_RASTER_Y;
                let numer = a * d + lower.ray.xy * lower.point.z * size.y * LENS_RASTER_Y;
                if (any(numer < vec2f(-0.5 * d)) || any(numer > (size - 0.5) * d)) { return bend; }
                let lookup = numer / d;
                let end = vec3f(lower.point.xy + (lookup - a) * LENS_RASTER_Y / size.y, 0.0);
                if (!lens_t_pair_clear(start, lower, end, indices, p)) { return bend; }
                node = LensThrough(lookup, node.distance, node.power * lower.power, lower.distance);
            }
        }
        bend.nodes[0] = node;
        bend.count = 1u;
        return bend;
    }
    var ray = normalize(refract(-LENS_VIEW, front.normal, 1.0 / ior));
    var o = vec3f(xy, front.height);
    var power = 1.0 - lens_t_fresnel(front.normal.z, -dot(ray, front.normal), 1.0 / ior);
    var distance = 0.0;
    for (var step = 0u; step < LENS_T_EXITS; step++) {
        let hit = lens_volume_exit(o, ray, shape);
        let ci = clamp(dot(ray, hit.normal), 0.0, 1.0);
        if (hit.distance <= 0.0 || ci <= 0.0) { break; }
        o = hit.local;
        distance += hit.distance;
        let k = 1.0 - ior * ior * (1.0 - ci * ci);
        if (k > 0.0) {
            let ct = sqrt(k);
            let f = lens_t_fresnel(ci, ct, ior);
            let out = ior * (ray - ci * hit.normal) + ct * hit.normal;
            let z = p.a.z + o.z;
            if (out.z < 0.0 && z > 0.0) {
                // Signed finite Z=0 hit in homogeneous raster coordinates.
                // Never compress a miss onto an in-frame lookup or divide a
                // grazing ray before establishing that the result is bounded.
                let start = p.a.xyz + o;
                var lower = LensBaseExit(start, start, out, 0.0, 1.0);
                var a = px + (o.xy - xy) * size.y * LENS_RASTER_Y;
                if (base.id != 0u) {
                    // Bound the incident segment at the lower slab's back
                    // plane. Don't divide a near-grazing ray.
                    if (out.z < -LENS_Z_EPS) {
                        let back = base.surface.center.z - base.surface.half.z;
                        let end = vec3f(start.xy - out.xy * ((z - back) / out.z), back);
                        let chord = lens_t_base_exit(start, normalize(out), end, base, ior);
                        if (chord.distance > 0.0) {
                            a += (chord.point.xy - start.xy) * size.y * LENS_RASTER_Y;
                            lower = chord;
                        } else { lower.power = chord.power; }
                    } else { lower.power = 0.0; }
                }
                let d = -lower.ray.z;
                let numer = a * d + lower.ray.xy * lower.point.z * size.y * LENS_RASTER_Y;
                if (lower.power > 0.0 && all(numer >= vec2f(-0.5 * d)) && all(numer <= (size - 0.5) * d)) {
                    let lookup = numer / d;
                    let end = vec3f(lower.point.xy + (lookup - a) * LENS_RASTER_Y / size.y, 0.0);
                    var clear = false;
                    var branch_power = power * (1.0 - f);
                    if (lower.distance > 0.0) {
                        clear = lens_t_pair_clear(start, lower, end, indices, p);
                        branch_power *= lower.power;
                    } else {
                        clear = !lens_t_occluded(start, end, indices, slot);
                    }
                    if (clear) {
                        bend.nodes[bend.count] = LensThrough(lookup, distance, branch_power, lower.distance);
                        bend.count++;
                    }
                }
            }
            power *= f;
            if (power < 0.002) { break; }
        }
        ray = normalize(reflect(ray, hit.normal));
    }
    return bend;
}

fn lens_replay_atlas() -> bool {
    let crop = lens_source.crop;
    let bar = lens_source.topbar_crop;
    return lens_source.base.w != 0u && all(textureDimensions(raster_background) == u.viewport.xy) &&
        all(textureDimensions(composer_crop) == vec2u(max(crop.z, bar.z), crop.w + bar.w));
}

fn lens_replay_crop(crop: vec4u) -> bool {
    let size = u.viewport.xy;
    return all(crop.zw > vec2u(0u)) && all(crop.xy <= size) && all(crop.zw <= size - crop.xy);
}

alias LensSourceBand = u32;
const SOURCE_WALL: LensSourceBand = 0u;
const SOURCE_LOWER: LensSourceBand = 1u;
const SOURCE_TOPBAR: LensSourceBand = 2u;

fn lens_background_texel(p: vec2i, band: LensSourceBand) -> vec3f {
    if (band != SOURCE_WALL) {
        let topbar = band == SOURCE_TOPBAR;
        let crop = select(lens_source.crop, lens_source.topbar_crop, topbar);
        let q = p - vec2i(crop.xy);
        if (all(q >= vec2i(0)) && all(q < vec2i(crop.zw))) {
            let offset = select(0, i32(lens_source.crop.w), topbar);
            return textureLoad(composer_crop, q + vec2i(0, offset), 0).rgb;
        }
    }
    return textureLoad(raster_background, p, 0).rgb;
}

// Raster positions use integer pixel centers. Clamp at the viewport, never at
// the crop boundary: each texel chooses independently before interpolation.
fn lens_raster_background(p: vec2f, band: LensSourceBand) -> vec3f {
    let hi = vec2i(textureDimensions(raster_background)) - vec2i(1);
    let base = vec2i(floor(p));
    let f = fract(p);
    let a = lens_background_texel(base, band);
    if (all(f == vec2f(0.0))) { return a; }
    let b = lens_background_texel(min(base + vec2i(1, 0), hi), band);
    let c = lens_background_texel(min(base + vec2i(0, 1), hi), band);
    let d = lens_background_texel(min(base + vec2i(1, 1), hi), band);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Wallpaper-only lookup for direct/rear paths and T taps without replay.
fn lens_background(p: vec2f) -> vec3f {
    let lens_input = lens_source.base;
    if (lens_input.w != 0u) { return media_sample_position(p); }
    return lens_raster_background(p, SOURCE_WALL);
}

fn lens_transmission_background(p: vec2f, size: vec2f, band: LensSourceBand) -> vec3f {
    if (band != SOURCE_WALL) { return lens_raster_background(clamp(p, vec2f(0.0), size - 1.0), band); }
    return lens_background(p);
}

// @lens:reflect
// Upper bound on the final accumulated variance, including odd grids and
// axes that stop shrinking. The seed contributes <= .75. Each subsequent
// active input has >= 2 texels; looking backwards their extents at least
// double. The remaining sum is <= .75 * spacing² * (1 + 1/4 + ...) .
fn lens_rear_terminal_bound(size: vec2f) -> f32 {
    let last = textureNumLevels(frost_scene) - 1u;
    if (last == 0u) { return 1.0; }
    let src = textureDimensions(frost_scene, last - 1u);
    let spacing = size / vec2f(max(src, vec2u(2u)));
    let widest = max(spacing.x, spacing.y);
    return 1.0 + widest * widest;
}

// lod = (coarse level, coarse weight); -1 denotes the sharp source. An
// empty variance span marks a sharp or terminal result with no interpolation.
struct LensRearBracket { lod: vec2f, span: vec2f }

fn lens_rear_bracket(size: vec2f, variance: f32) -> LensRearBracket {
    if (variance <= 0.0) { return LensRearBracket(vec2f(-1.0, 1.0), vec2f(0.0)); }

    // Bracket the residual source footprint with the existing linear-light
    // pyramid. Reuse the bracket across the directional quadrature taps.
    var src = vec2u(size);
    var dst = textureDimensions(frost_scene);
    var accumulated = vec2f(0.0);
    let last = textureNumLevels(frost_scene) - 1u;
    var first = 0u;
    if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_BALANCED) {
        // Jump over exact 2:1 reductions. After k such steps the variance
        // on BOTH axes is (4^k-1)/4. Walk the real odd/collapsed suffix.
        let even = countTrailingZeros(src.x | src.y);
        // floor(log4(4*variance)) underestimates the last completed
        // bracket by at most one; no rounding up at a variance boundary.
        let exponent = extractBits(bitcast<u32>(max(1.0, 4.0 * variance)), 23u, 8u) - 127u;
        first = min(min(even, exponent / 2u), last + 1u);
        if (first > 0u) {
            accumulated = vec2f(0.25 * (f32(1u << (2u * first)) - 1.0));
            src = src >> vec2u(first);
            dst = max(vec2u(1u), src / 2u);
        }
    }
    for (var level = first; level <= last; level++) {
        let previous = max(accumulated.x, accumulated.y);
        accumulated += lens_frost_step(size, src, dst);
        let current = max(accumulated.x, accumulated.y);
        if (variance < current) {
            return LensRearBracket(vec2f(f32(level), (variance - previous) / (current - previous)), vec2f(previous, current));
        }
        src = dst;
        dst = max(vec2u(1u), dst / 2u);
    }
    return LensRearBracket(vec2f(f32(last), 1.0), vec2f(0.0));
}

fn lens_rear_lod(size: vec2f, variance: f32) -> vec2f {
    return lens_rear_bracket(size, variance).lod;
}

fn lens_rear_prefilter(p: vec2f, size: vec2f, lod: vec2f) -> vec3f {
    // Retain the original half-pixel-border and media cover mapping.
    let sharp_position = select(clamp(p, vec2f(0.0), size - 1.0), p, lens_source.base.w != 0u);
    if (lod.x < 0.0) { return lens_background(sharp_position); }
    let uv = (p + 0.5) / size;
    var w = lod.y;
    if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_BALANCED) {
        // Blend the middle half (Balanced) or quarter (Performance). Both
        // endpoints meet the next bracket at the same level and hit point.
        let compact = LENS_REFLECTION_QUALITY >= LENS_QUALITY_PERFORMANCE;
        w = clamp((w - select(0.25, 0.375, compact)) * select(2.0, 4.0, compact), 0.0, 1.0);
        // Minimal blends the middle eighth, including for each independent chat hit.
        if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_MINIMAL) { w = clamp(2.0 * w - 0.5, 0.0, 1.0); }
        if (w == 0.0) {
            if (lod.x == 0.0) { return lens_background(sharp_position); }
            return textureSampleLevel(frost_scene, frost_linear, uv, 0, lod.x - 1.0).rgb;
        }
    }
    let coarse = textureSampleLevel(frost_scene, frost_linear, uv, 0, lod.x).rgb;
    if (w >= 1.0) { return coarse; }
    if (lod.x == 0.0) { return mix(lens_background(sharp_position), coarse, w); }
    let fine = textureSampleLevel(frost_scene, frost_linear, uv, 0, lod.x - 1.0).rgb;
    return mix(fine, coarse, w);
}

// A two-population slope model: a polished core and a broader shoulder.
// Their normalized mixture preserves the transverse second moment. Fade in
// above one render pixel, where the base reconstruction can resolve the core.
struct LensRearLobes { core: vec2f, shoulder: vec2f, mix_weight: f32 }

fn lens_rear_lobes(size: vec2f, sigma: f32, residual: f32, rough_sigma: f32) -> LensRearLobes {
    let mix_in = smoothstep(0.8, 1.6, rough_sigma);
    let w = 0.30 * mix_in;
    let v = sigma * sigma;
    let peak = v * mix(1.0, 0.1225, mix_in);
    if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_PERFORMANCE) {
        // One unit-mass kernel at this hit. For normalized 2D Gaussians
        // center height is proportional to 1/variance: the weighted harmonic
        // mean keeps a narrow bright spot better than the second moment.
        let narrow = peak + residual;
        let gap = (0.8775 / 0.30) * v;
        let variance = narrow / (1.0 - w * gap / max(narrow + gap, 1.0e-20));
        let lod = lens_rear_lod(size, variance);
        return LensRearLobes(lod, lod, 0.0);
    }
    let core = lens_rear_lod(size, peak + residual);
    // Once the narrow population saturates, the wider one uses exactly
    // the same terminal texture at every hit. Sample their combined mass.
    if (w == 0.0 || (LENS_REFLECTION_QUALITY >= LENS_QUALITY_BALANCED && core.y == 1.0 && core.x == f32(textureNumLevels(frost_scene) - 1u))) {
        return LensRearLobes(core, core, 0.0);
    }
    // Algebraically (v - (1-w)*peak)/w, without cancellation near w=0.
    let wing = peak + (0.8775 / 0.30) * v;
    return LensRearLobes(core, lens_rear_lod(size, wing + residual), w);
}

fn lens_rear_radiance(p: vec2f, size: vec2f, lobes: LensRearLobes) -> vec3f {
    let core = lens_rear_prefilter(p, size, lobes.core);
    if (lobes.mix_weight <= 0.0) { return core; }
    return mix(core, lens_rear_prefilter(p, size, lobes.shoulder), lobes.mix_weight);
}

// Nine positive Gaussian weights (sigma 2.4, truncated at ±4 logical px).
// Group neighbors [1,2] and [3,4] at their linear-sample centroids: even a
// one-texel comb gets smoothed, without a disconnected secondary peak. The
// center retains the remaining .1766354 plus any rejected symmetric pair.
const LENS_REAR_OFFSETS: vec2f = vec2f(1.4352613, 3.3525980);
const LENS_REAR_PAIR_WEIGHTS: vec2f = vec2f(0.28676826, 0.12491403);
// @lens:end
const LENS_RASTER_Y: vec2f = vec2f(1.0, -1.0);
// @lens:reflect
// 1 - 2^(-1/4), rounded up. Affine stretching only narrows the
// rear-going band in shape space, so this is also a conservative reject.
const LENS_REAR_MAX_DEPTH: f32 = 0.159104;

struct LensRearPixel {
    xy: vec2f, pixel: vec2f, size: vec2f, local: vec2f,
    scale: vec2f, edge: f32, base_z: f32, slot: u32, rough: f32,
    overlap: u32, indices: vec4u,
}
struct LensRearSoft { logical_px: f32, blend: f32, cover_variance: f32, ellipse: bool }
struct LensRearSlice {
    // Raster receiver at the silhouette and its inward step per unit depth.
    outer: vec2f, inward: vec2f, normal_xy: vec2f, gradient: f32,
}
struct LensRearPoint { receiver: vec2f, z: f32, nz: f32, down: f32, across: f32 }

fn lens_rear_critical(edge: f32, gradient: f32) -> f32 {
    if (gradient == 1.0) { return edge * 0.15910359; }
    // At ray.z = 0, y^3 = |grad d|*x^3. Solve x^4+y^4=1.
    // Rationalize 1-1/root for a strongly stretched ellipse.
    let h = pow(gradient, 4.0 / 3.0);
    let a = sqrt(sqrt(1.0 + h));
    return edge * h / (a * (a + 1.0) * (a * a + 1.0));
}

fn lens_rear_point(ctx: LensRearPixel, section: LensRearSlice, d: f32) -> LensRearPoint {
    let dx = d / ctx.edge;
    let x = 1.0 - dx;
    let y = sqrt(sqrt(dx * (1.0 + x) * (1.0 + x * x)));
    let v = y * y * y;
    let h = section.gradient * x * x * x;
    let inv = 1.0 / (h * h + v * v);
    // The slice is already clipped to the pixel; remove endpoint roundoff.
    let receiver = clamp(section.outer + d * section.inward, ctx.pixel - 0.5, ctx.pixel + 0.5);
    return LensRearPoint(receiver, ctx.base_z + ctx.edge / ctx.size.y * y,
        v * sqrt(inv), (h - v) * (h + v) * inv, 2.0 * h * v * inv);
}

fn lens_rear_in_view(ctx: LensRearPixel, section: LensRearSlice, p: LensRearPoint) -> bool {
    if (p.z <= 0.0 || p.z >= LENS_CAMERA_Z || p.down <= 0.0) { return false; }
    // Signed homogeneous Z=0 test. In particular the critical endpoint
    // never needs a divide by zero or an arbitrary grazing-angle cutoff.
    let offset = section.normal_xy * (p.z * ctx.size.y * p.across);
    return all(offset >= (-0.5 - p.receiver) * p.down) &&
        all(offset <= (ctx.size - 0.5 - p.receiver) * p.down);
}

fn lens_rear_hit(ctx: LensRearPixel, section: LensRearSlice, p: LensRearPoint) -> vec2f {
    return p.receiver + section.normal_xy * (p.z * ctx.size.y * p.across / p.down);
}

fn lens_rear_visible(ctx: LensRearPixel, pos: vec3f, donor: bool) -> bool {
    for (var id = chat_foreground_start(); id < min(u.viewport.z, CHAT_CAPACITY); id++) {
        let pane = u.chat_patches[id];
        if (ctx.slot == MOUNTED_SLOT && pane.half.w == 1.0) { continue; }
        if (pos.z < pane.center.z + pane.half.z &&
            all(abs(pos.xy - pane.center.xy) < pane.half.xy)) {
            let face = chat_face(pane, chat_shape(pane), pos.xy);
            if (face.covered && pane.center.z + face.height > pos.z) { return false; }
        }
    }
    let count = min(u.counts.x, arrayLength(&primitives));
    for (var other = 0u; other < 4u; other++) {
        if (other == ctx.slot) { continue; }
        if (donor) {
            if (ctx.indices[other] >= count) { continue; }
            if (!lens_registered(primitives[ctx.indices[other]], other)) { continue; }
        } else if ((ctx.overlap & (1u << other)) == 0u) { continue; }
        let p = lens_panel(ctx.indices[other], other);
        let front = lens_face(pos.xy - p.a.xy, lens_shape(p));
        let z = p.a.z + front.height;
        if (front.covered && z < LENS_CAMERA_Z && (z > pos.z || (z == pos.z && other < ctx.slot))) {
            return false;
        }
    }
    return true;
}

fn lens_rear_in_domain(p: vec2f, size: vec2f) -> bool {
    return all(p >= vec2f(-0.5)) && all(p <= size - 0.5);
}

fn lens_rear_donor(ctx: LensRearPixel, receiver: vec2f, hit: vec2f, z: f32) -> bool {
    if (!lens_rear_in_domain(receiver, ctx.size) || !lens_rear_in_domain(hit, ctx.size)) { return false; }
    let pos = vec3f(ctx.xy + (receiver - ctx.pixel) * LENS_RASTER_Y / ctx.size.y, z);
    let end = vec3f(pos.xy + (hit - receiver) * LENS_RASTER_Y / ctx.size.y, 0.0);
    return lens_rear_visible(ctx, pos, true) && !lens_blocked(pos, end, ctx.slot);
}

// A fixed angular node emits from inside the physical pixel, in one XY
// direction. Every finite wall segment projects into the pixel extruded in
// that direction. Separate a slab's *whole box* from this semi-infinite
// strip on its transverse or backward axis. Include the camera-to-receiver
// columns (even a slab entirely above the roll can hide the receiving face).
fn lens_rear_bundle_gap(ctx: LensRearPixel, n: vec2f, center: vec3f, half_size: vec3f) -> f32 {
    let r = center.xy - ctx.xy;
    let h = half_size.xy + 0.5 / ctx.size.y;
    let t = vec2f(-n.y, n.x);
    let strip = max(abs(dot(r, t)) - dot(h, abs(t)), -dot(r, n) - dot(h, abs(n)));
    let xy = abs(r) - h;
    let owner = max(max(xy.x, xy.y), ctx.base_z - (center.z + half_size.z));
    let top = ctx.base_z + ctx.edge / ctx.size.y;
    let path = max(strip, max(center.z - half_size.z - top, -(center.z + half_size.z)));
    // Cover world/raster conversions, projection and joined-box roundoff.
    let pad = 1.0e-5 * (2.0 + ctx.size.x / ctx.size.y + dot(abs(center) + half_size, vec3f(1.0)));
    return min(owner, path) - pad;
}

fn lens_rear_bundle_clearance(ctx: LensRearPixel, section: LensRearSlice) -> f32 {
    let n = section.normal_xy * LENS_RASTER_Y;
    let count = min(u.counts.x, arrayLength(&primitives));
    var gap = 4.0 / ctx.size.y;
    for (var slot = 0u; slot < 4u; slot++) {
        if (slot == ctx.slot || ctx.indices[slot] >= count) { continue; }
        let p = lens_panel(ctx.indices[slot], slot);
        if (!lens_registered(p, slot)) { continue; }
        gap = min(gap, lens_rear_bundle_gap(ctx, n, p.a.xyz, p.b.xyz));
        if (gap <= 0.0) { return 0.0; }
    }
    // Same live blocker catalogue as lens_blocked, including off-pixel
    // foreground. Keep the uncut boxes: clip/roll ambiguity falls back.
    for (var id = chat_foreground_start(); id < min(u.viewport.z, CHAT_CAPACITY); id++) {
        let pane = u.chat_patches[id];
        if (ctx.slot == MOUNTED_SLOT && pane.half.w == 1.0) { continue; }
        gap = min(gap, lens_rear_bundle_gap(ctx, n, pane.center.xyz, pane.half.xyz));
        if (gap <= 0.0) { return 0.0; }
    }
    return smoothstep(0.0, 4.0 / ctx.size.y, gap);
}

fn lens_rear_softness(softness: LensRearSoft, variance: f32, lod: vec2f) -> f32 {
    // The media box prefilter lives in the seed, not in raw media lookups.
    let seed_fraction = select(clamp(lod.y, 0.0, 1.0), 1.0, lod.x > 0.0);
    let existing = variance + softness.cover_variance * select(0.0, seed_fraction, lod.x >= 0.0);
    let px2 = softness.logical_px * softness.logical_px;
    // Leave an explicit core while depositing the remaining mass into a
    // compact, monotone shoulder. The projected transverse core already
    // bridges short gaps when it is wide enough in source pixels.
    return 0.64 * softness.blend * (1.0 - smoothstep(1.55 * 1.55 * px2, 2.8 * 2.8 * px2, existing));
}

fn lens_rear_arc_donor(ctx: LensRearPixel, p: LensRearPoint, hit: vec2f, section: LensRearSlice,
        radial: vec2f, next: vec2f, roll_radius: f32, reach: f32, ellipse: bool) -> vec3f {
    if (!ellipse && any(radial * next < vec2f(0.0))) { return vec3f(0.0); }
    let n = next / ctx.scale;
    let g = length(n);
    // Hold the roll depth fixed; only the affine surface gradient changes.
    let v_over_h = p.across * section.gradient / ((1.0 + p.down) * g);
    if (v_over_h >= 1.0) { return vec3f(0.0); }
    let receiver = p.receiver + roll_radius * (next - radial) * ctx.scale * LENS_RASTER_Y;
    let slope = 2.0 * v_over_h / ((1.0 - v_over_h) * (1.0 + v_over_h));
    let endpoint = receiver + n * LENS_RASTER_Y * (p.z * ctx.size.y * slope / g);
    // Near grazing, local arc-length linearization can underestimate reach.
    // Keep the low-pass compact even for a strongly stretched ellipse.
    if (length(endpoint - hit) > 1.2 * reach || !lens_rear_donor(ctx, receiver, endpoint, p.z)) {
        return vec3f(0.0);
    }
    return vec3f(endpoint, 1.0);
}

fn lens_rear_arc_filter(ctx: LensRearPixel, p: LensRearPoint, hit: vec2f, section: LensRearSlice,
        radial: vec2f, roll_radius: f32, speed: f32, lobes: LensRearLobes, softness: LensRearSoft, soft: f32) -> vec3f {
    let center = lens_rear_radiance(hit, ctx.size, lobes);
    if (soft <= 0.0) { return center; }
    var filtered = vec3f(0.0);
    var center_weight = 1.0;
    let ortho = vec2f(-radial.y, radial.x);
    for (var k = 0u; k < 2u; k++) {
        let reach = LENS_REAR_OFFSETS[k] * softness.logical_px;
        // Symmetric distances in the local projected arc-length metric.
        if (reach > 0.2 * speed) { continue; }
        let angle = reach / speed;
        let c = radial * cos(angle);
        let s = ortho * sin(angle);
        let left = lens_rear_arc_donor(ctx, p, hit, section, radial, c - s, roll_radius, reach, softness.ellipse);
        if (left.z == 0.0) { continue; }
        let right = lens_rear_arc_donor(ctx, p, hit, section, radial, c + s, roll_radius, reach, softness.ellipse);
        if (right.z == 0.0) { continue; }
        let w = LENS_REAR_PAIR_WEIGHTS[k] * soft;
        center_weight -= 2.0 * w;
        filtered += w * (lens_rear_radiance(left.xy, ctx.size, lobes) +
            lens_rear_radiance(right.xy, ctx.size, lobes));
    }
    return center_weight * center + filtered;
}

// A single, finite dielectric chord for a rail ray struck by the composer or
// joined topbar. All other registered shapes remain blockers on every leg.
fn lens_contact_allowed(receiver: u32, slot: u32) -> bool {
    return receiver == 2u && (slot == 0u || (slot == 3u && joined.engaged)) &&
        ui_style.appearances[slot].coating.a < 1.0;
}

fn lens_contact_possible(ctx: LensRearPixel) -> bool {
    if (ctx.slot != 2u) { return false; }
    let count = min(u.counts.x, arrayLength(&primitives));
    for (var slot = 0u; slot < 4u; slot += 3u) {
        if (ctx.indices[slot] < count && lens_contact_allowed(ctx.slot, slot) &&
                lens_registered(primitives[ctx.indices[slot]], slot)) { return true; }
    }
    return false;
}

// @lens:end
// Outward normal at a bracketed boundary. Use the actual planar cut or
// the analytic gradient of the L4 sweep, including the back roll.
fn lens_contact_normal(o: vec3f, shape: LensShape) -> vec3f {
    let p = o / vec3f(shape.scale, 1.0);
    if (shape.left > -shape.half_size.x && p.x <= shape.left + 2.0e-7) { return vec3f(-1, 0, 0); }
    let s = sign(p);
    let gradient = lens_side_gradient(abs(p.xy), shape);
    if (shape.edge <= 0.0) {
        if (abs(p.z) >= shape.half_size.z - 2.0e-7) { return vec3f(0.0, 0.0, s.z); }
        return normalize(vec3f(s.xy * gradient / shape.scale, 0.0));
    }
    let roll = max(vec2f(0.0), 1.0 + vec2f(lens_side(abs(p.xy), shape), abs(p.z) - shape.half_size.z) / shape.edge);
    let w = roll * roll * roll;
    return normalize(s * vec3f(w.x * gradient / shape.scale, w.y));
}

// Return a proven outside/inside bracket for the finite incident hit. A
// conservative near-graze can still occlude, but requires a strict interior
// witness before it can supply any contact radiance.
fn lens_contact_entry(o: vec3f, delta: vec3f, panel: Primitive, shape: LensShape, start: f32) -> vec2f {
    let range = lens_segment_bounds(o, delta, panel, shape, start);
    if (range.x >= range.y) { return vec2f(0.0); }
    let inv = vec3f(1.0 / shape.scale, 1.0);
    var a = range.x;
    var b = range.y;
    var inside = 0.0;
    // Fast path for a plane/cut at the AABB entry. A roll requires minimization.
    if (lens_swept_field(abs((o + a * delta) * inv), shape) <= 0.0) {
        return select(vec2f(a, a), vec2f(0.0), a == start);
    }
    for (var k = 0u; k < 12u; k++) {
        let l = mix(a, b, 1.0 / 3.0);
        let r = mix(a, b, 2.0 / 3.0);
        let fl = lens_swept_field(abs((o + l * delta) * inv), shape);
        let fr = lens_swept_field(abs((o + r * delta) * inv), shape);
        if (min(fl, fr) < 0.0) { inside = select(r, l, fl <= fr); break; }
        if (fl <= fr) { b = r; } else { a = l; }
    }
    if (inside == 0.0) { return vec2f(0.0); }
    var outside = range.x;
    for (var k = 0u; k < 18u; k++) {
        let t = 0.5 * (outside + inside);
        if (lens_swept_field(abs((o + t * delta) * inv), shape) < 0.0) { inside = t; }
        else { outside = t; }
    }
    return vec2f(outside, inside);
}

// @lens:reflect
// Overlaps at the entry or along the chord are unresolved multiple media.
// Keep those paths dark, including blockers whose own entry is uncertain.
fn lens_contact_clear(ctx: LensRearPixel, a: vec3f, b: vec3f, skip: u32, skip_rail: bool) -> bool {
    let delta = b - a;
    let count = min(u.counts.x, arrayLength(&primitives));
    for (var slot = 0u; slot < 4u; slot++) {
        if (slot == skip || (skip_rail && slot == ctx.slot) || ctx.indices[slot] >= count) { continue; }
        let panel = lens_panel(ctx.indices[slot], slot);
        if (lens_registered(panel, slot) && lens_segment_hits(a, delta, panel, 0.0)) { return false; }
    }
    // Transient solids still block each leg; use their actual profile/clip.
    for (var id = 0u; id < min(u.viewport.z, CHAT_CAPACITY); id++) {
        let pane = u.chat_patches[id];
        if (pane.half.w == CHAT_SESSION_CARD || chat_scope_applies(pane, 0u) || chat_scope_applies(pane, 1u)) {
            if (chat_segment_hits(pane, a, b, 0.0)) { return false; }
            continue;
        }
        if (max(a.z, b.z) < pane.center.z - pane.half.z || min(a.z, b.z) > pane.center.z + pane.half.z) { continue; }
        let span = chat_line_span(vec2f(0.0, 1.0), a.xy, delta.xy, pane.clip.xy, pane.clip.zw);
        if (span.x >= span.y) { continue; }
        let p = chat_primitive(pane, chat_shape(pane), 0u, 0u);
        if (lens_segment_hits(a + span.x * delta, (span.y - span.x) * delta, p, 0.0)) { return false; }
    }
    return true;
}

fn lens_contact_source(ctx: LensRearPixel, exit: vec3f, ray: vec3f, slot: u32, variance: f32) -> vec3f {
    if (ray.z >= -LENS_Z_EPS || exit.z <= 0.0) { return vec3f(0.0); }
    let xy = exit.xy - ray.xy * (exit.z / ray.z);
    let hit = ctx.pixel + (xy - ctx.xy) * ctx.size.y * LENS_RASTER_Y;
    if (!lens_rear_in_domain(hit, ctx.size) ||
        !lens_contact_clear(ctx, exit, vec3f(xy, 0.0), slot, false)) { return vec3f(0.0); }
    // The finite center hit decides visibility. Reconstruct the struck
    // dielectric's source with the existing variance-bracketed mip filter.
    // The rear quadrature already takes many samples; avoid nesting a full
    // transmission convolution at each node.
    if (variance <= 0.0) { return lens_background(hit); }
    return lens_rear_prefilter(hit, ctx.size, lens_rear_lod(ctx.size, variance));
}

fn lens_contact_radiance(ctx: LensRearPixel, origin: vec3f, end: vec3f) -> vec3f {
    let delta = end - origin;
    let start = LENS_Z_EPS / origin.z;
    let count = min(u.counts.x, arrayLength(&primitives));
    var first = 4u;
    var time = 1.0;
    for (var slot = 0u; slot < 4u; slot += 3u) {
        if (ctx.indices[slot] >= count || !lens_contact_allowed(ctx.slot, slot)) { continue; }
        let p = lens_panel(ctx.indices[slot], slot);
        if (!lens_registered(p, slot)) { continue; }
        let entry = lens_contact_entry(origin - p.a.xyz, delta, p, lens_shape(p), start);
        if (entry.y > start && entry.y < time) { time = entry.y; first = slot; }
    }
    if (first == 4u) { return vec3f(0.0); }
    let p = lens_panel(ctx.indices[first], first);
    let m = materials[p.data.y];
    let coat = clamp(ui_style.appearances[first].coating.a, 0.0, 1.0);
    let open = clamp(m.optical.y, 0.0, 1.0) * (1.0 - coat * coat);
    if (open <= 0.0) { return vec3f(0.0); }
    let entry = origin + time * delta;
    if (!lens_contact_clear(ctx, origin + start * delta, entry, first, true)) { return vec3f(0.0); }

    let shape = lens_shape(p);
    let n = lens_contact_normal(entry - p.a.xyz, shape);
    let incident = normalize(delta);
    let cosine = -dot(incident, n);
    if (cosine <= 0.0) { return vec3f(0.0); }
    let ior = clamp(m.optical.z, 1.001, 3.0);
    let f1 = lens_fresnel(cosine);
    let inside = refract(incident, n, 1.0 / ior);
    // A single reverse ray at the interface can also reach the real wall,
    // for instance where a side strike sends it below the rail. It shares
    // the entry Fresnel budget with transmission and tests the rail again.
    let reflected = f1 * lens_contact_source(ctx, entry, reflect(incident, n), first, 0.0);

    // A chord cannot exceed the box diameter. Advance only from a proven
    // interior point to the first exit of the convex, cut solid.
    let local = entry - p.a.xyz;
    let travel = 2.0 * length(p.b.xyz);
    let step = inside * travel;
    let range = lens_segment_bounds(local, step, p, shape, 0.0);
    let inv = vec3f(1.0 / shape.scale, 1.0);
    var a = min(4.0e-7 / travel, 0.25 * range.y);
    var b = range.y;
    if (b <= a || lens_swept_field(abs((local + a * step) * inv), shape) > 0.0) { return open * reflected; }
    if (lens_swept_field(abs((local + b * step) * inv), shape) > 0.0) {
        for (var k = 0u; k < 18u; k++) {
            let t = 0.5 * (a + b);
            if (lens_swept_field(abs((local + t * step) * inv), shape) <= 0.0) { a = t; }
            else { b = t; }
        }
    }
    let exit = entry + b * step;
    let rear = lens_contact_normal(local + b * step, shape);
    let cosine_exit = dot(inside, rear);
    let outgoing = refract(inside, -rear, ior);
    if (cosine_exit <= 0.0 || outgoing.z >= -LENS_Z_EPS ||
            !lens_contact_clear(ctx, entry, exit, first, false)) { return open * reflected; }
    let beer = exp(-clamp(m.absorption.xyz, vec3f(0.0), vec3f(1.0e4)) * (b * travel));
    let t = (1.0 - f1) * (1.0 - lens_fresnel(cosine_exit));
    let style = ui_style.appearances[first];
    let sigma = clamp(style.optical.z, 0.0, 32.0);
    return open * (reflected + t * beer * max(style.extra.x, 0.0) *
        lens_contact_source(ctx, exit, outgoing, first, sigma * sigma));
}

struct LensRearShadow {
    panel: Primitive,
    tangent: vec2f, // outer tangent limits in receiver shape pixels
    anchor: vec2f,  // outward distance from the silhouette, and world Z
    certified: bool,
}

fn lens_rear_shadow_hits(ctx: LensRearPixel, section: LensRearSlice, d: f32, panel: Primitive) -> bool {
    let p = lens_rear_point(ctx, section, d);
    let origin = vec3f(ctx.xy + (p.receiver - ctx.pixel) * LENS_RASTER_Y / ctx.size.y, p.z);
    let delta = vec3f(section.normal_xy * LENS_RASTER_Y * (p.z * p.across / p.down), -p.z);
    return lens_segment_hits(origin, delta, panel, LENS_Z_EPS / p.z);
}

fn lens_rear_above_anchor(p: LensRearPoint, anchor: vec2f, distance: f32) -> bool {
    return (p.z - anchor.y) * p.across >= distance * p.down;
}

fn lens_rear_shadow_interval(ctx: LensRearPixel, section: LensRearSlice, span: vec2f,
        shadow: LensRearShadow) -> vec2f {
    let a = span.x;
    let b = span.y;
    let rate = length(section.inward) / ctx.size.y;
    let anchor = shadow.anchor;
    let ra = lens_rear_point(ctx, section, a);
    let rb = lens_rear_point(ctx, section, b);
    let above_a = lens_rear_above_anchor(ra, anchor, anchor.x + a * rate);
    let above_b = lens_rear_above_anchor(rb, anchor, anchor.x + b * rate);
    let hit_a = lens_rear_shadow_hits(ctx, section, a, shadow.panel);
    let hit_b = lens_rear_shadow_hits(ctx, section, b, shadow.panel);
    if (hit_a && hit_b) { return span; }
    if ((!hit_a && above_a) || (!hit_b && !above_b)) { return vec2f(0.0); }

    // At each normal coordinate in this separated convex slab, the ray
    // height increases with receiver depth. A ray missing the slab lies on
    // the same side of the entire section as its center-Z anchor. In
    // particular, two misses on opposite sides still bracket an interior
    // contact. Bisect entry and exit independently, keeping the clear side
    // of each bracket so unresolved slivers do not leak light.
    var entry = a;
    var exit = b;
    if (!hit_a) {
        var high = b;
        for (var i = 0u; i < 11u; i++) {
            let m = 0.5 * (entry + high);
            let p = lens_rear_point(ctx, section, m);
            if (lens_rear_above_anchor(p, anchor, anchor.x + m * rate) ||
                    lens_rear_shadow_hits(ctx, section, m, shadow.panel)) { high = m; }
            else { entry = m; }
        }
    }
    if (!hit_b) {
        var low = a;
        for (var i = 0u; i < 11u; i++) {
            let m = 0.5 * (low + exit);
            let p = lens_rear_point(ctx, section, m);
            if (!lens_rear_above_anchor(p, anchor, anchor.x + m * rate) ||
                    lens_rear_shadow_hits(ctx, section, m, shadow.panel)) { low = m; }
            else { exit = m; }
        }
    }
    return vec2f(entry, exit);
}

fn lens_rear_slice(ctx: LensRearPixel, softness: LensRearSoft, outer: vec2f, radial: vec2f, lo: f32, hi: f32,
        radius: f32, tangent_mass: f32, tangent_span: f32, straight: vec4f) -> vec3f {
    let n = radial / ctx.scale;
    let g = length(n);
    let section = LensRearSlice(ctx.pixel + (outer - ctx.local) * ctx.scale * LENS_RASTER_Y,
        -radial * ctx.scale * LENS_RASTER_Y, n * (LENS_RASTER_Y / g), g);
    var a = lo;
    var b = min(hi, lens_rear_critical(ctx.edge, g));
    if (a >= b) { return vec3f(0.0); }

    // Authored glass is wholly in front of the scene plane. Along a roll
    // section the reflected reach grows outward to the critical asymptote.
    // Clip the receiving interval at the finite viewport before quadrature;
    // lost mass is black, never renormalized into the surviving samples.
    let left = lens_rear_point(ctx, section, a);
    if (!lens_rear_in_view(ctx, section, left)) { return vec3f(0.0); }
    var right = lens_rear_point(ctx, section, b);
    if (!lens_rear_in_view(ctx, section, right)) {
        var low = a;
        var high = b;
        right = left;
        for (var i = 0u; i < 12u; i++) {
            let mid = 0.5 * (low + high);
            let p = lens_rear_point(ctx, section, mid);
            if (lens_rear_in_view(ctx, section, p)) { low = mid; right = p; }
            else { high = mid; }
        }
        b = low;
        if (a >= b) { return vec3f(0.0); }
    }

    let span = vec2f(a, b);
    let clear = array<vec2f, 3>(vec2f(0.0), vec2f(0.0), vec2f(0.0));
    let along = vec2f(abs(radial.y), -abs(radial.x));
    let center = 0.5 * (straight.x + straight.y);
    var shadows: array<LensRearShadow, 3>;
    var shadow_count = 0u;
    var collapse = 0.0;
    if (LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE) {
        // The existing finite interval endpoints suffice when each wall
        // coordinate is monotone. For r=(y/x)^3/g, r'/r >= 3/(4d)
        // and r >= (d/edge)^(3/4)/g. Thus (2r/(1-r²))' >= 1.5/(edge*g).
        // Compare the projected outward speed with the affine inward step
        // (clamping the latter to the pixel can only reduce its magnitude).
        let stretch = g * max(ctx.scale.x, ctx.scale.y);
        let monotone = smoothstep(1.0, 1.25, ctx.base_z * ctx.size.y / (ctx.edge * stretch * stretch));
        var facet = 1.0;
        if (radius == 0.0 && tangent_mass == 0.0) {
            // Retain the varying-width sharp-corner/bisector cells.
            facet = smoothstep(0.0, 1.0, straight.z - b - max(abs(straight.x), abs(straight.y)));
        }
        if (min(facet, monotone) > 0.0) {
            collapse = min(min(facet, monotone), lens_rear_bundle_clearance(ctx, section));
        }
    }
    // Only legacy strips need an axis-aligned shadow split.
    if (collapse == 0.0 && !(radius > 0.0 || tangent_mass > 0.0)) {
        let axis = select(0u, 1u, radial.y != 0.0);
        let tangent = 1u - axis;
        let sign_n = radial[axis];
        let raster_to_world = LENS_RASTER_Y / ctx.size.y;
        let outer_world = ctx.xy + (section.outer - ctx.pixel) * raster_to_world;
        let last_world = ctx.xy + (lens_rear_hit(ctx, section, right) - ctx.pixel) * raster_to_world;
        let count = min(u.counts.x, arrayLength(&primitives));
        for (var slot = 0u; slot < 4u; slot++) {
            if (slot == ctx.slot || ctx.indices[slot] >= count) { continue; }
            let panel = lens_panel(ctx.indices[slot], slot);
            if (!lens_registered(panel, slot) || panel.a.z - panel.b.z >= right.z - LENS_Z_EPS) { continue; }
            let shape = lens_shape(panel);
            let low = vec2f(shape.left * shape.scale.x, -panel.b.y);
            let near = min(low[axis] * sign_n, panel.b[axis] * sign_n);
            let gap = (panel.a[axis] - outer_world[axis]) * sign_n + near;
            // If w is the reflection slope, w'/w >= 3/(4d) on the rear-going
            // branch. At outward distance s, z(d) = origin_z(d) - (s+rate*d)/w.
            // s > rate*b/3 ensures z(d) increases over the entire depth band.
            // The extra ray-origin gap keeps any line intersection on the
            // finite segment, strictly outside its excluded starting slice.
            let rate = ctx.scale[axis] / ctx.size.y;
            let separated = gap > max(b * rate / 3.0, LENS_Z_EPS * right.across / right.down);
            // A zero-gap butt join cannot use the separated-slab depth theorem.
            // Still split at its finite tangent ends, and trace each node directly.
            let joined_contact = ctx.slot == 2u && slot == 3u && joined.engaged && axis == 0u && sign_n > 0.0;
            if ((!separated && !joined_contact) || gap >= (last_world[axis] - outer_world[axis]) * sign_n ||
                    panel.a.z - panel.b.z < 0.0) { continue; }
            let extent = vec2f(low[tangent], panel.b[tangent]);
            let tangent_rate = ctx.size.y / ctx.scale[tangent];
            let t_center = center + (panel.a[tangent] - outer_world[tangent]) * tangent_rate;
            var limits = t_center + extent * tangent_rate;
            // World-space f32 center/extent and raster conversion can disagree
            // by an ulp at a coincident footprint edge. Use the footprint's
            // coordinate for that tie, preserving genuine fractional overlap.
            let tie = 1.1920929e-7 * tangent_rate *
                max(1.0, abs(panel.a[tangent]) + panel.b[tangent]);
            limits = select(limits, vec2f(straight.x), abs(limits - straight.x) <= vec2f(tie));
            limits = select(limits, vec2f(straight.y), abs(limits - straight.y) <= vec2f(tie));
            let clipped = vec2f(max(straight.x, limits.x), min(straight.y, limits.y));
            if (clipped.x >= clipped.y) { continue; }
            let anchor = vec2f(gap + 0.5 * (panel.b[axis] - low[axis]), panel.a.z);
            let shadow = LensRearShadow(panel, limits, anchor, separated);
            if (!separated) {
                if (limits.x > straight.x || limits.y < straight.y) {
                    shadows[shadow_count] = shadow;
                    shadow_count++;
                }
                continue;
            }
            // Sections are nested as tangent distance from the shape center
            // grows, also with the actual joined cut. Test the widest section
            // first so rays missing the whole slab retain the original filter.
            let t = clamp(t_center, clipped.x, clipped.y);
            var node = section;
            node.outer += (t - center) * along;
            let range = lens_rear_shadow_interval(ctx, node, span, shadow);
            if (range.x < range.y) {
                shadows[shadow_count] = shadow;
                shadow_count++;
            }
        }
    }
    if (shadow_count == 0u) {
        return lens_rear_cells(ctx, softness, section, radial, span, radius,
            tangent_mass, tangent_span, straight, 0.0, clear, collapse);
    }

    var sum = vec3f(0.0);
    var start = straight.x;
    // Each slab contributes at most two physical tangent cuts; Gaussian
    // nodes within those bands resolve variation over the curved silhouette.
    for (var band = 0u; band < 7u && start < straight.y; band++) {
        var end = straight.y;
        for (var i = 0u; i < shadow_count; i++) {
            let bounds = shadows[i].tangent;
            if (bounds.x > start) { end = min(end, bounds.x); }
            if (bounds.y > start) { end = min(end, bounds.y); }
        }
        let mid = 0.5 * (start + end);
        let half_width = 0.5 * (end - start);
        for (var j = 0u; j < 2u; j++) {
            let t = mid + select(-1.0, 1.0, j == 1u) * half_width / sqrt(3.0);
            let node_span = vec2f(a, min(b, straight.z - abs(t)));
            if (node_span.x >= node_span.y) { continue; }
            var node = section;
            node.outer += (t - center) * along;
            var masks = clear;
            for (var i = 0u; i < shadow_count; i++) {
                let shadow = shadows[i];
                if (shadow.certified && t > shadow.tangent.x && t < shadow.tangent.y) {
                    masks[i] = lens_rear_shadow_interval(ctx, node, node_span, shadow);
                }
            }
            sum += lens_rear_cells(ctx, softness, node, radial, node_span, 0.0,
                half_width, 0.0, straight, t, masks, 0.0);
        }
        start = end;
    }
    return sum;
}

fn lens_rear_cells(ctx: LensRearPixel, softness: LensRearSoft, section: LensRearSlice, radial: vec2f,
        span: vec2f, radius: f32, tangent_mass: f32, tangent_span: f32, straight: vec4f,
        tangent_node: f32, shadows: array<vec2f, 3>, collapse: f32) -> vec3f {
    let n = radial / ctx.scale;
    let g = section.gradient;
    let fixed_node = radius == 0.0 && tangent_mass > 0.0;
    var a = span.x;
    let b = span.y;
    var sum = vec3f(0.0);
    let contact = collapse == 0.0 && lens_contact_possible(ctx);
    var hit_left = lens_rear_hit(ctx, section, lens_rear_point(ctx, section, a));
    // Keep the quadrature mass in receiver space. Both ends need smaller
    // cells: the projected hit starts as d^(3/4) and then steepens again
    // near the grazing asymptote. These cells are only visited on the edge.
    // On an arc, four extra receiver-space cells reduce the projected
    // depth chord without moving angular nodes or borrowing visible area.
    // Only a separated bundle changes its receiver grid. Collapse boundaries
    // continuously over the clearance margin. At full separation retain the
    // first two old intervals (high silhouette Fresnel and the moving core),
    // and integrate the lower-weight half as one finite chord up to b.
    let reference_cells = 10u + select(0u, u32(floor(4.0 * smoothstep(0.0, 0.1, ctx.rough))), radius > 0.0);
    let cells = select(reference_cells, 3u, collapse == 1.0);
    // At most six additional events, even when three blocker intervals
    // overlap. Advance across their union without depositing blocked mass.
    var i = 1u;
    for (var step = 0u; step < cells + 6u && i <= cells; step++) {
        var t = f32(i) / f32(cells);
        if (collapse == 1.0) {
            t = select(0.25 * f32(i), 1.0, i == cells);
        } else if (collapse > 0.0 && i < cells) {
            t = mix(t, 0.25 * f32(min(2u, (4u * i) / cells)), collapse);
        }
        let grid = mix(span.x, b, t * t * (3.0 - 2.0 * t));
        var end = grid;
        var blocked = false;
        if (fixed_node) {
            for (var k = 0u; k < 3u; k++) {
                let shadow = shadows[k];
                if (shadow.x >= shadow.y || shadow.y <= a) { continue; }
                if (shadow.x <= a) {
                    blocked = true;
                    end = min(end, shadow.y);
                } else { end = min(end, shadow.x); }
            }
        }
        if (end == grid) { i++; }
        if (end <= a) { continue; }
        let hit_right = lens_rear_hit(ctx, section, lens_rear_point(ctx, section, end));
        if (blocked && !contact) {
            a = end;
            hit_left = hit_right;
            continue;
        }
        let d = 0.5 * (a + end);
        var p = lens_rear_point(ctx, section, d);
        var area = tangent_mass * (radius - d);
        var width = tangent_span;
        if (fixed_node) {
            area = tangent_mass;
        } else if (radius == 0.0) {
            // Below a sharp/tiny corner the planar patches meet on
            // the SDF's diagonal. Keep only the nearer of their axes.
            let room = straight.z - d;
            let tl = max(straight.x, -room);
            let th = min(straight.y, room);
            area = max(th - tl, 0.0);
            width = area;
            let along = vec2f(abs(radial.y), -abs(radial.x));
            p.receiver += 0.5 * (tl + th - straight.x - straight.y) * along;
        }
        if (area > 0.0 && lens_rear_in_view(ctx, section, p)) {
            let hit = lens_rear_hit(ctx, section, p);
            let pos = vec3f(ctx.xy + (p.receiver - ctx.pixel) * LENS_RASTER_Y / ctx.size.y, p.z);
            let endpoint = vec3f(pos.xy + (hit - p.receiver) * LENS_RASTER_Y / ctx.size.y, 0.0);
            let visible = collapse > 0.0 || lens_rear_visible(ctx, pos, false);
            if (collapse == 0.0 && visible && (blocked || lens_blocked(pos, endpoint, ctx.slot))) {
                if (contact) {
                    // Partition events survive center misses. Use the full
                    // pre-existing receiving area budget, never borrowing
                    // mass from an opaque or unresolved part of the bundle.
                    let dd = (end - a) * (0.5 / sqrt(3.0));
                    let lateral = p.receiver - lens_rear_point(ctx, section, d).receiver;
                    for (var j = 0u; j < 2u; j++) {
                        var ray = lens_rear_point(ctx, section, d + select(-dd, dd, j == 1u));
                        ray.receiver += lateral;
                        let start = vec3f(ctx.xy + (ray.receiver - ctx.pixel) * LENS_RASTER_Y / ctx.size.y, ray.z);
                        let finish = vec3f(start.xy + (lens_rear_hit(ctx, section, ray) - ray.receiver) *
                            LENS_RASTER_Y / ctx.size.y, 0.0);
                        if (lens_rear_in_view(ctx, section, ray) && lens_rear_visible(ctx, start, false)) {
                            sum += (0.5 * (end - a) * area * lens_fresnel(ray.nz)) *
                                lens_contact_radiance(ctx, start, finish);
                        }
                    }
                }
            } else if (visible) {
                let chord = hit_right - hit_left;
                let major = length(chord);
                // Projection onto Z=0 stretches angular width by 1/down
                // in the transverse direction and 1/down^2 in the incidence
                // plane. Use the narrower central lobe as the mip footprint;
                // the long receiving-cell footprint is integrated along its
                // chord below, rather than widening the contour with it.
                let transverse = 2.0 * ctx.rough * ctx.rough * p.z * ctx.size.y / p.down;
                let core = 0.43 * transverse;
                // Integrate the rapidly changing near-silhouette Fresnel
                // weight separately from the filtered lookup centroid.
                let dd = (end - a) * (0.5 / sqrt(3.0));
                let fresnel = 0.5 * (lens_fresnel(lens_rear_point(ctx, section, d - dd).nz) +
                    lens_fresnel(lens_rear_point(ctx, section, d + dd).nz));
                let mass = (end - a) * area * fresnel;
                if (radius == 0.0) {
                    // Subdivide the long chord alone. Use the midpoint ray
                    // to retain the first-order weighting from the nonlinear
                    // projection; distribute samples over each half-chord.
                    // Coarsen the source quadrature for every material. Keep
                    // at least one tap per visible cell and the unresolved
                    // width of the actual clipped chord.
                    let balanced = LENS_REFLECTION_QUALITY >= LENS_QUALITY_BALANCED;
                    let minimal = LENS_REFLECTION_QUALITY >= LENS_QUALITY_MINIMAL;
                    let density = smoothstep(0.0, 0.1, ctx.rough);
                    let budget = select(4.0 + floor(12.0 * density), 3.0 + floor(5.0 * density), balanced);
                    let spacing = select(mix(2.0, 0.9, density), mix(2.0, 1.35, density), balanced) * core;
                    let desired = major / max(1.0, spacing);
                    var taps = u32(clamp(ceil(desired), 1.0, budget));
                    var resolution = f32(taps);
                    var sibling_shift = 0.0;
                    if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_PERFORMANCE) {
                        // Two taps on a polished long chord, up to four on a
                        // rough one. Split each old midpoint into coincident
                        // equal-mass children before smoothly separating them.
                        let cap = 2.0 + 2.0 * smoothstep(0.2, 1.0, density);
                        resolution = clamp(0.5 * desired, 1.0, cap);
                        // Use the clipped interval midpoint once the projected roughness
                        // resolves the core. A polished long chord keeps its moving pair.
                        if (minimal) { resolution = min(resolution, 2.0 - smoothstep(0.8, 1.6, core)); }
                        taps = select(select(1u, 2u, resolution > 1.0), 4u, resolution > 2.0);
                        sibling_shift = (f32(taps) - resolution) / f32(taps * taps);
                    }
                    let step = major / resolution;
                    let residual = step * step / 12.0 * smoothstep(1.0, 2.0, step);
                    let variance = core * core + residual;
                    let side = width * vec2f(abs(radial.y), -abs(radial.x));
                    // Two transverse Gauss nodes match the mean and second
                    // moment of the finite receiver width independently.
                    let offset = side * (0.5 / sqrt(3.0));
                    let lobes = lens_rear_lobes(ctx.size, core, residual, core);
                    var soft = 0.0;
                    if (softness.blend > 0.0) { soft = lens_rear_softness(softness, variance, lobes.core); }
                    let along = vec2f(abs(radial.y), -abs(radial.x));
                    // Validate one representative ray per side and depth cell.
                    // Check actual lobe lookup coordinates again before sampling.
                    var pair_weights = vec2f(0.0);
                    if (soft > 0.0) {
                        let center_t = select(0.5 * (max(straight.x, d - straight.z) +
                            min(straight.y, straight.z - d)), tangent_node, fixed_node);
                        let room = max(0.0, min(straight.w, straight.z - d) - abs(center_t));
                        for (var k = 0u; k < 2u; k++) {
                            let reach = LENS_REAR_OFFSETS[k] * softness.logical_px;
                            let slide = reach * along;
                            if (reach <= room && lens_rear_donor(ctx, p.receiver - slide, hit - slide, p.z) &&
                                    lens_rear_donor(ctx, p.receiver + slide, hit + slide, p.z)) {
                                pair_weights[k] = LENS_REAR_PAIR_WEIGHTS[k] * soft;
                            }
                        }
                    }
                    // If even the polished kernel is wide compared with the
                    // two subpixel offsets, integrate their mass at the mean.
                    // These are source lookups behind the same certified ray.
                    let merge_width = minimal || (balanced && 0.35 * core >= 1.5 * width);
                    let sample_offset = select(offset, vec2f(0.0), merge_width);
                    var filtered = vec3f(0.0);
                    for (var j = 0u; j < taps; j++) {
                        let t = (f32(j) + 0.5) / f32(taps) + select(sibling_shift, -sibling_shift, (j & 1u) != 0u);
                        let sample = hit + min(2.0 * t - 1.0, 0.0) * (hit - hit_left) +
                            max(2.0 * t - 1.0, 0.0) * (hit_right - hit);
                        // Clipped facets and shadow bands already sampled the
                        // tangent dimension: their zero-width lookups coincide.
                        let minus = lens_rear_radiance(sample - sample_offset, ctx.size, lobes);
                        var plus = minus;
                        if (!balanced || !(merge_width || fixed_node)) {
                            plus = lens_rear_radiance(sample + offset, ctx.size, lobes);
                        }
                        let center = minus + plus;
                        if (any(pair_weights > vec2f(0.0))) {
                            var donors = vec3f(0.0);
                            var center_weight = 1.0;
                            for (var k = 0u; k < 2u; k++) {
                                if (pair_weights[k] <= 0.0) { continue; }
                                let slide = LENS_REAR_OFFSETS[k] * softness.logical_px * along;
                                if (lens_rear_in_domain(sample - slide, ctx.size) &&
                                        lens_rear_in_domain(sample + slide, ctx.size)) {
                                    // At the donor distances the subpixel width is
                                    // negligible; use one lookup per side.
                                    let w = 2.0 * pair_weights[k];
                                    center_weight -= w;
                                    donors += w * (lens_rear_radiance(sample - slide, ctx.size, lobes) +
                                        lens_rear_radiance(sample + slide, ctx.size, lobes));
                                }
                            }
                            filtered += center_weight * center + donors;
                        } else {
                            filtered += center;
                        }
                    }
                    sum += (mass * 0.5 / f32(taps)) * filtered;
                } else {
                    // Arc nodes already sample distinct receiver angles.
                    // Estimate the unresolved projected span within a node
                    // from the derivative of the inverse-scale normal.
                    let ortho = vec2f(-radial.y, radial.x);
                    let j = ortho / ctx.scale;
                    let nh = n / g;
                    let dg = dot(j, nh);
                    let dn = (j - nh * dg) / g;
                    let s = p.across / p.down;
                    let ds = -s * dg / (g * p.down);
                    let speed = length((radius - d) * ortho * ctx.scale +
                        (s * dn + ds * nh) * p.z * ctx.size.y);
                    // The existing arc nodes represent finite angular sectors.
                    // Keep that loss of resolution in the footprint, with the
                    // nonlinear radial projection sampled by the depth grid.
                    let angular = width * speed;
                    let radial_residual = major * major / 12.0;
                    let sigma = sqrt(core * core + max(0.0, angular * angular / 12.0 - radial_residual));
                    let lobes = lens_rear_lobes(ctx.size, sigma, radial_residual, core);
                    var soft = 0.0;
                    if (softness.blend > 0.0) {
                        soft = lens_rear_softness(softness, sigma * sigma + radial_residual, lobes.core);
                    }
                    sum += mass * lens_rear_arc_filter(ctx, p, hit, section, radial,
                        radius - d, speed, lobes, softness, soft);
                }
            }
        }
        a = end;
        hit_left = hit_right;
    }
    return sum;
}

fn lens_rear_arc(ctx: LensRearPixel, softness: LensRearSoft, center: vec2f, signs: vec2f, half_pixel: vec2f, radius: f32) -> vec3f {
    let q = (ctx.local - center) * signs;
    let low = max(q - half_pixel, vec2f(0.0));
    let high = q + half_pixel;
    let inner = max(radius - ctx.edge * LENS_REAR_MAX_DEPTH, 1.0e-8);
    if (any(high <= vec2f(0.0)) || length(low) >= radius || length(high) <= inner) { return vec3f(0.0); }

    // Clip the angular span to the pixel rectangle and the annulus first.
    // Each node then integrates a radial interval with its own L4 critical
    // depth. The polar Jacobian is radius-d (shape-space area).
    let begin = max(atan2(low.y, high.x), max(asin(clamp(low.y / radius, 0.0, 1.0)),
        acos(clamp(high.x / inner, 0.0, 1.0))));
    let finish = min(atan2(high.y, low.x), min(acos(clamp(low.x / radius, 0.0, 1.0)),
        asin(clamp(high.y / inner, 0.0, 1.0))));
    if (begin >= finish) { return vec3f(0.0); }
    // Split where the radial clipping switches between X and Y pixel sides.
    var corner = vec2f(begin);
    if (any(low > vec2f(0.0))) { corner.x = atan2(low.y, low.x); }
    corner.y = atan2(high.y, high.x);
    corner = clamp(corner, vec2f(begin), vec2f(finish));
    let cuts = vec4f(begin, min(corner.x, corner.y), max(corner.x, corner.y), finish);
    const nodes = vec3f(-0.77459667, 0.0, 0.77459667);
    const weights = vec3f(5.0 / 9.0, 8.0 / 9.0, 5.0 / 9.0);
    var sum = vec3f(0.0);
    for (var segment = 0u; segment < 3u; segment++) {
        let span = cuts[segment + 1u] - cuts[segment];
        if (span <= 0.0) { continue; }
        for (var i = 0u; i < 3u; i++) {
            let angle = cuts[segment] + 0.5 * span * (1.0 + nodes[i]);
            let direction = max(vec2f(cos(angle), sin(angle)), vec2f(1.0e-8));
            let entry = low / direction;
            let exit = high / direction;
            let lo = max(0.0, radius - min(exit.x, exit.y));
            let hi = radius - max(entry.x, entry.y);
            let radial = direction * signs;
            sum += lens_rear_slice(ctx, softness, center + radius * radial, radial, lo, hi, radius,
                0.5 * span * weights[i], span / 3.0, vec4f(0.0));
        }
    }
    return sum;
}

// Finite octagonal side planes, in unscaled shape units. The diagonal
// support removes a right isosceles triangle with leg `corner` at each end.
fn lens_clipped_plane(half_size: vec2f, corner: f32, index: u32) -> vec3f {
    if (index < 4u) {
        let axis = index / 2u;
        var n = vec2f(0.0);
        n[axis] = select(-1.0, 1.0, (index & 1u) != 0u);
        return vec3f(n, half_size[axis]);
    }
    let signs = select(vec2f(-1.0), vec2f(1.0),
        (vec2u(index - 4u) & vec2u(1u, 2u)) != vec2u(0u));
    return vec3f(signs * inverseSqrt(2.0), (half_size.x + half_size.y - corner) * inverseSqrt(2.0));
}

// A pixel intersected with a finite side's nearest-plane cell, expressed
// in tangent/depth coordinates. This is per-invocation quadrature scratch;
// it adds no buffer, pass, geometry registration or frame history.
struct LensRearPolygon { points: array<vec2f, 16>, count: u32 }
fn lens_rear_clip(poly: LensRearPolygon, normal: vec2f, support: f32) -> LensRearPolygon {
    var result: LensRearPolygon;
    if (poly.count == 0u) { return result; }
    var a = poly.points[poly.count - 1u];
    var da = dot(normal, a) - support;
    for (var i = 0u; i < poly.count; i++) {
        let b = poly.points[i];
        let db = dot(normal, b) - support;
        if ((da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0)) {
            result.points[result.count] = mix(a, b, da / (da - db));
            result.count++;
        }
        if (db <= 0.0) {
            result.points[result.count] = b;
            result.count++;
        }
        a = b;
        da = db;
    }
    return result;
}

fn lens_clipped_rear(ctx: LensRearPixel, softness: LensRearSoft, shape: LensShape,
        half_pixel: vec2f) -> vec3f {
    let half_size = shape.half_size.xy * ctx.size.y;
    let corner = shape.corner * ctx.size.y;
    var sum = vec3f(0.0);
    for (var side = 0u; side < 8u; side++) {
        let plane = lens_clipped_plane(half_size, corner, side);
        let n = plane.xy;
        let tangent = vec2f(-n.y, n.x);
        let center = dot(tangent, ctx.local);
        let width = dot(abs(tangent), half_pixel);
        let depth = min(ctx.edge * LENS_REAR_MAX_DEPTH, lens_rear_critical(ctx.edge, 1.0));
        if (depth <= 0.0) { continue; }
        if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_BALANCED) {
            // Only the finite supporting strip can own this facet's rear
            // roll. Spare the polygon clips for remote sides; keep ties and
            // ulp-scale corner slivers on the exact clipping path.
            let d = plane.z - dot(n, ctx.local);
            let pad = 9.5367432e-7 * (1.0 + abs(plane.z) + dot(abs(n), abs(ctx.local)));
            let reach = dot(abs(n), half_pixel) + pad;
            if (d < -reach || d > depth + reach) { continue; }
        }
        var poly: LensRearPolygon;
        poly.count = 4u;
        poly.points[0] = vec2f(center - width, 0.0);
        poly.points[1] = vec2f(center + width, 0.0);
        poly.points[2] = vec2f(center + width, depth);
        poly.points[3] = vec2f(center - width, depth);
        // Exact pixel bounds in the rotated tangent/depth frame.
        for (var axis = 0u; axis < 2u; axis++) {
            let row = vec2f(tangent[axis], -n[axis]);
            let anchor = n[axis] * plane.z;
            poly = lens_rear_clip(poly, row, ctx.local[axis] + half_pixel[axis] - anchor);
            poly = lens_rear_clip(poly, -row, anchor - ctx.local[axis] + half_pixel[axis]);
        }
        // Own only the nearest side: adjacent L4 rolls meet without
        // overlapping area or extending the finite diagonal into a corner.
        for (var other = 0u; other < 8u; other++) {
            if (other == side) { continue; }
            let limit = lens_clipped_plane(half_size, corner, other);
            let cosine = dot(limit.xy, n);
            poly = lens_rear_clip(poly, vec2f(dot(limit.xy, tangent), 1.0 - cosine),
                limit.z - cosine * plane.z);
        }
        if (poly.count < 3u) { continue; }
        var left = poly.points[0].x;
        var end = left;
        for (var i = 1u; i < poly.count; i++) {
            left = min(left, poly.points[i].x);
            end = max(end, poly.points[i].x);
        }
        // At each polygon vertex the radial chord changes affine piece.
        // Two positive Gauss nodes integrate each band's exact area; the
        // existing radial/critical-angle quadrature evaluates its radiance.
        for (var band = 0u; band < poly.count && left < end; band++) {
            var right = end;
            for (var i = 0u; i < poly.count; i++) {
                if (poly.points[i].x > left) { right = min(right, poly.points[i].x); }
            }
            let half_width = 0.5 * (right - left);
            for (var node = 0u; node < 2u; node++) {
                let t = 0.5 * (left + right) + select(-1.0, 1.0, node == 1u) * half_width / sqrt(3.0);
                var lo = depth;
                var hi = 0.0;
                var a = poly.points[poly.count - 1u];
                for (var i = 0u; i < poly.count; i++) {
                    let b = poly.points[i];
                    if (t > min(a.x, b.x) && t < max(a.x, b.x)) {
                        let d = mix(a.y, b.y, (t - a.x) / (b.x - a.x));
                        lo = min(lo, d);
                        hi = max(hi, d);
                    }
                    a = b;
                }
                if (hi > lo) {
                    sum += lens_rear_slice(ctx, softness, n * plane.z + tangent * t, n,
                        lo, hi, 0.0, half_width, 0.0, vec4f(0.0));
                }
            }
            left = right;
        }
    }
    return sum;
}

// Oneiron's topbar keeps its solid bevel, T and finite-light R. Its lower
// straight rim alone omits the narrow rear-wall W band (screen down is -Y).
fn lens_rear_straight_side_kept(id: u32, oneiron: bool, axis: u32, side: u32) -> bool {
    return !all(vec4<bool>(id == 3003u, oneiron, axis == 1u, side == 0u));
}

fn lens_rear_footprint(p: Primitive, shape: LensShape, xy: vec2f, px: vec2f, size: vec2f,
        strength: f32, rough: f32, slot: u32, overlap: u32, indices: vec4u) -> vec3f {
    let half_size = shape.half_size.xy * size.y;
    let radius = shape.corner * size.y;
    let core = half_size - radius;
    let half_pixel = 0.5 / shape.scale;
    let base_z = p.a.z + shape.half_size.z - shape.edge;
    let logical_px = ui_style.appearances[slot].extra.y;
    var cover_variance = 0.0;
    // Minimal reconstructs the clipped wall footprint at its own hit(s),
    // without drawing an additional shoulder from neighboring receiver rays.
    var soft = select(smoothstep(0.0, 0.09, rough), 0.0, LENS_REFLECTION_QUALITY >= LENS_QUALITY_MINIMAL);
    if (soft > 0.0) {
        // z increases over the roll and down <= 1, so this is a lower
        // bound on every cell's existing projected roughness sigma.
        if (2.0 * rough * rough * base_z * size.y >= 2.8 * logical_px) {
            soft = 0.0;
        } else if (lens_source.base.w != 0u) {
            let cover = vec2f(textureDimensions(raster_background)) / size;
            // The source box spans ONE render pixel. Express its additional
            // cell-center variance in render units, not source-texel units.
            let inv_span = 1.0 / max(1.0, min(cover.x, cover.y));
            cover_variance = (1.0 - inv_span * inv_span) / 12.0;
        }
    }
    let ctx = LensRearPixel(xy, px, size, (xy - p.a.xy) / shape.scale * size.y, shape.scale,
        shape.edge * size.y, base_z, slot, rough, overlap, indices);
    let softness = LensRearSoft(logical_px, soft, cover_variance, p.data.x == 3u);
    if (shape.clipped) { return lens_clipped_rear(ctx, softness, shape, half_pixel) * (strength / LENS_F0); }
    let cut = p.data.w == 3003u && joined.engaged;
    let visible_left = (joined.seam - p.a.x) * size.y;
    var sum = vec3f(0.0);
    for (var axis = 0u; axis < 2u; axis++) {
        let tangent = 1u - axis;
        let tangent_left = select(-core[tangent], visible_left, cut && tangent == 0u);
        let a = max(tangent_left, ctx.local[tangent] - half_pixel[tangent]);
        let b = min(core[tangent], ctx.local[tangent] + half_pixel[tangent]);
        if (a >= b) { continue; }
        for (var i = 0u; i < 2u; i++) {
            if (!lens_rear_straight_side_kept(p.data.w, ui_style.appearances[0].extra.z == 1.0, axis, i)) { continue; }
            if (cut && axis == 0u && i == 0u) { continue; }
            let side = select(-1.0, 1.0, i == 1u);
            let d = half_size[axis] - side * ctx.local[axis];
            let lo = max(0.0, d - half_pixel[axis]);
            let hi = min(d + half_pixel[axis], half_size[tangent] - max(max(a, -b), 0.0));
            if (hi <= lo || lo >= ctx.edge * LENS_REAR_MAX_DEPTH) { continue; }
            var radial = vec2f(0.0);
            radial[axis] = side;
            var outer = radial * half_size;
            outer[tangent] = 0.5 * (a + b);
            sum += lens_rear_slice(ctx, softness, outer, radial, lo, hi, 0.0, 0.0, 0.0, vec4f(a, b, half_size[tangent], core[tangent]));
        }
    }
    if (radius > 0.0) {
        for (var i = 0u; i < 4u; i++) {
            if (cut && (i & 1u) == 0u) { continue; }
            let signs = select(vec2f(-1.0), vec2f(1.0), (vec2u(i) & vec2u(1u, 2u)) != vec2u(0u));
            sum += lens_rear_arc(ctx, softness, core * signs, signs, half_pixel, radius);
        }
    }
    return sum * (shape.scale.x * shape.scale.y * strength / LENS_F0);
}

// @lens:end
// A reduction adds the binomial's 1/2 plus linear interpolation's f*(1-f),
// measured in squared input texels. Exact at even 2:1; use the grid mean at
// odd 2:1 (+/- one texel), away from the finite clamp/reflect halo.
fn lens_frost_step(size: vec2f, src: vec2u, dst: vec2u) -> vec2f {
    let spacing = size / vec2f(src);
    let n = vec2f(dst);
    let phase = select(vec2f(1.0 / 12.0), vec2f(-1.0 / 6.0), dst % 2u == vec2u(1u));
    let odd_var = 2.0 / 3.0 + phase / (n * n);
    let step_var = select(vec2f(0.75), odd_var, src % 2u == vec2u(1u));
    return select(vec2f(0.0), step_var * spacing * spacing, src > dst);
}

const LENS_FROST_ENTER: f32 = 1.08;
const LENS_FROST_EXIT: f32 = 1.25;
const LENS_FROST_MIN_RESIDUAL: f32 = 0.70;
const LENS_FROST_RADIUS: f32 = 3.5;
// Before transition exit the fine level sees sigma <= 2.5 nominal cells.
// Even the 3/2 seed spacing needs at most 13 aligned pairs at that radius.
const LENS_FROST_GROUPS: u32 = 13u;

struct LensFrostAxis {
    taps: array<vec2f, LENS_FROST_GROUPS>, // normalized coordinate, unnormalized mass
    count: u32,
    mass: f32,
}

fn lens_frost_axis(center: f32, texels: u32, sigma: f32) -> LensFrostAxis {
    var axis: LensFrostAxis;
    if (texels == 1u) {
        axis.taps[0] = vec2f(0.5, 1.0);
        axis.count = 1u;
        axis.mass = 1.0;
        return axis;
    }
    // Sample every lattice site at its distance from the refracted center.
    // Fixed adjacent pairs reconstruct the exact two discrete weights using
    // one linear sample; fading the tail to zero keeps support changes smooth.
    let r = LENS_FROST_RADIUS * sigma;
    let start = 2 * i32(floor(0.5 * (center - r)));
    let end = i32(floor(center + r));
    let last = f32(texels - 1u);
    let inv_texels = 1.0 / f32(texels);
    let inv_sigma = 1.0 / sigma;
    for (var i = start; i <= end && axis.count < LENS_FROST_GROUPS; i += 2) {
        let d = abs((f32(i) + vec2f(0.0, 1.0) - center) * inv_sigma);
        let w = exp2(-0.72134752 * d * d) * (1.0 - smoothstep(vec2f(3.0), vec2f(LENS_FROST_RADIUS), d));
        let mass = w.x + w.y;
        if (mass <= 0.0) { continue; }
        let uv = (clamp(f32(i) + w.y / mass, 0.0, last) + 0.5) * inv_texels;
        axis.mass += mass;
        // Fold repeated clamp samples at finite boundaries, including thin mips.
        if (axis.count > 0u) {
            let previous = axis.count - 1u;
            if (axis.taps[previous].x == uv) {
                axis.taps[previous].y += mass;
                continue;
            }
        }
        axis.taps[axis.count] = vec2f(uv, mass);
        axis.count += 1u;
    }
    return axis;
}

fn lens_frost_sample(backdrop: texture_2d_array<f32>, layer: i32, uv: vec2f, size: vec2f, dims: vec2u, level: u32,
        variance: f32, prefilter: vec2f) -> vec3f {
    if (all(dims == vec2u(1u))) { return textureLoad(backdrop, vec2i(0), layer, i32(level)).rgb; }
    let spacing = size / vec2f(dims);
    // The grouped samples realize the discrete kernel itself: no extra
    // bilinear variance. A small width correction compensates the tapered tail.
    let residual = max(vec2f(LENS_FROST_MIN_RESIDUAL * LENS_FROST_MIN_RESIDUAL),
        (variance - prefilter) / (spacing * spacing));
    let sigma = sqrt(1.014 * residual);
    let center = uv * vec2f(dims) - 0.5;
    var x = lens_frost_axis(center.x, dims.x, sigma.x);
    var y = lens_frost_axis(center.y, dims.y, sigma.y);
    var sum = vec3f(0.0);
    for (var j = 0u; j < y.count; j++) {
        let b = y.taps[j];
        var row = vec3f(0.0);
        for (var i = 0u; i < x.count; i++) {
            let a = x.taps[i];
            row += a.y * textureSampleLevel(backdrop, frost_linear, vec2f(a.x, b.x), layer, f32(level)).rgb;
        }
        sum += b.y * row;
    }
    return sum / (x.mass * y.mass);
}

fn lens_blurred_background(backdrop: texture_2d_array<f32>, layer: i32, p: vec2f, size: vec2f, variance: f32,
        band: LensSourceBand) -> vec3f {
    if (variance <= 0.0) { return lens_transmission_background(p, size, band); }
    let uv = (p + 0.5) / size;
    let base = textureDimensions(backdrop);
    var prefilter = lens_frost_step(size, vec2u(size), base);
    let spacing = size / vec2f(base);
    // A half-res mip cannot resolve arbitrarily narrow blur. Fade in the
    // first well-sampled kernel in variance, retaining the exact clear path
    // and the seed's area-filtered minified media for the blurred component.
    let onset = prefilter + (LENS_FROST_MIN_RESIDUAL * LENS_FROST_MIN_RESIDUAL) * spacing * spacing;
    let first_variance = max(onset.x, onset.y);
    if (variance < first_variance) {
        let filtered = lens_frost_sample(backdrop, layer, uv, size, base, 0u, first_variance, prefilter);
        return mix(lens_transmission_background(p, size, band), filtered, variance / first_variance);
    }

    // Choose by nominal spacing to keep cost bounded, but reconstruct with
    // each axis's actual texel size. Blend only as the coarser grid becomes
    // sufficiently sampled, evaluating both levels at the same target variance.
    let sigma = sqrt(variance);
    let last = textureNumLevels(backdrop) - 1u;
    let candidate = min(firstLeadingBit(max(1u, u32(sigma / (2.0 * LENS_FROST_ENTER)))), last);
    var dims = base;
    for (var i = 0u; i < candidate; i++) {
        let next = max(vec2u(1u), dims / 2u);
        if (i + 1u == candidate) {
            let h = f32(2u << candidate);
            let lo = LENS_FROST_ENTER * h;
            let hi = LENS_FROST_EXIT * h;
            if (variance < hi * hi) {
                let fine = lens_frost_sample(backdrop, layer, uv, size, dims, i, variance, prefilter);
                let t = smoothstep(lo * lo, hi * hi, variance);
                if (t <= 0.0) { return fine; }
                let coarse = lens_frost_sample(backdrop, layer, uv, size, next, candidate, variance,
                    prefilter + lens_frost_step(size, dims, next));
                return mix(fine, coarse, t);
            }
        }
        prefilter += lens_frost_step(size, dims, next);
        dims = next;
    }
    return lens_frost_sample(backdrop, layer, uv, size, dims, candidate, variance, prefilter);
}

fn lens_hdr(c: vec3f) -> vec4f {
    return vec4f(clamp(c, vec3f(0.0), vec3f(65504.0)), 1.0);
}

struct LensThroughMaterial { absorption: vec3f, gain: f32, variance_per_unit: f32 }

fn lens_t_material(m: Material, p: Primitive, sigma: f32, gain: f32) -> LensThroughMaterial {
    // The existing flat PSF sets the transverse variance at nominal thickness.
    // Independent small scatters along the chord add in variance, including
    // the reflected legs. No blur is introduced when the material is clear.
    let s = clamp(sigma, 0.0, 32.0);
    return LensThroughMaterial(clamp(m.absorption.xyz, vec3f(0.0), vec3f(1.0e4)),
        clamp(m.optical.y, 0.0, 1.0) * max(gain, 0.0), s * s / (2.0 * p.b.z));
}

fn lens_t_power(node: LensThrough, m: LensThroughMaterial) -> vec3f {
    return (node.power * m.gain) * exp(-m.absorption * node.distance);
}

fn lens_t_sample(backdrop: texture_2d_array<f32>, layer: i32, bend: LensBend, m: LensThroughMaterial, size: vec2f,
        variance: f32, band: LensSourceBand, base_material: LensThroughMaterial) -> vec3f {
    var color = vec3f(0.0);
    for (var i = 0u; i < bend.count; i++) {
        let node = bend.nodes[i];
        var v = variance + m.variance_per_unit * node.distance;
        var power = lens_t_power(node, m);
        if (node.base_distance > 0.0) {
            v += base_material.variance_per_unit * node.base_distance;
            power *= base_material.gain * exp(-base_material.absorption * node.base_distance);
        }
        // The center passed the signed wall test. Reconstruct the existing
        // half-texel border correctly even for clear non-media sampling.
        let px = select(clamp(node.pixel, vec2f(0.0), size - 1.0), node.pixel, lens_source.base.w != 0u);
        color += power * lens_blurred_background(backdrop, layer, px, size, v, band);
    }
    return color;
}

fn lens_t_backdrop(bend: LensBend, m: LensThroughMaterial, size: vec2f, variance: f32, band: LensSourceBand,
        base_material: LensThroughMaterial) -> vec3f {
    let mask = u32(u.glass_optics.w);
    if ((mask & band) != 0u) {
        // Keep the same band for every exit and both mips of a transition.
        // A lone Topbar uses layer 0; in the dual case it uses layer 1.
        let layer = select(0, 1, band == SOURCE_TOPBAR && (mask & SOURCE_LOWER) != 0u);
        return lens_t_sample(composer_frost, layer, bend, m, size, variance, band, base_material);
    }
    return lens_t_sample(frost_scene, 0, bend, m, size, variance, band, base_material);
}

fn lens_transmit(xy: vec2f, px: vec2f, size: vec2f, indices: vec4u,
        faces: array<LensFace, 4>, depths: array<vec3f, 4>, chat: ChatHit, base: ChatHit, band: LensSourceBand) -> vec3f {
    var throughput = vec3f(1.0);
    var blur_variance = 0.0;
    var primary_z = -1.0e20;
    var keep = 0u;
    var curved = 4u;
    for (var slot = 0u; slot < 4u; slot++) {
        let front = faces[slot];
        if (!front.covered) { continue; }
        let depth = depths[slot];
        var duplicate = false;
        for (var other = 0u; other < 4u; other++) {
            if (other == slot || !faces[other].covered) { continue; }
            let candidate = depths[other];
            // Same nominal Z slab: keep the foremost local face, breaking
            // exact ties by the original first-slot rule. A distinct Z slab
            // still contributes even if its XY footprint fully overlaps.
            if (all(abs(candidate.xy - depth.xy) <= vec2f(LENS_Z_EPS)) &&
                (candidate.z > depth.z || (candidate.z == depth.z && other < slot))) {
                duplicate = true;
                break;
            }
        }
        if (duplicate) { continue; }
        keep |= 1u << slot;
        if (!lens_t_flat(front) && depth.z > primary_z) {
            curved = slot;
            primary_z = depth.z;
        }
    }
    if (chat.face.covered && (keep == 0u || chat_foreground(chat.surface))) {
        keep |= 1u << CHAT_SLOT;
        let z = chat.surface.center.z + chat.face.height;
        if (!lens_t_flat(chat.face) && z > primary_z) { curved = CHAT_SLOT; }
    }
    if (keep == 0u) { return lens_background(px); }
    // Only the foremost curved slab supplies spatial paths when layered.
    // Apply every other retained slab once, as attenuation and variance.
    // A single slab (even flat) needs no auxiliary path reduction.
    let primary_slot = select(curved, firstTrailingBit(keep), countOneBits(keep) == 1u);
    while (keep != 0u) {
        // Finish the common stack attenuation and variance before sampling the
        // primary's footprint. Auxiliary slabs retain their original order.
        let auxiliary = keep & ~(1u << primary_slot);
        let slot = firstTrailingBit(select(keep, auxiliary, auxiliary != 0u));
        keep &= ~(1u << slot);
        var p: Primitive;
        var front: LensFace;
        var shape: LensShape;
        var sigma: f32;
        var gain: f32;
        var ior_delta: f32;
        if (slot == CHAT_SLOT) {
            p = chat_primitive(chat.surface, chat.shape, u.viewport.w, chat.id);
            front = chat.face;
            shape = chat.shape;
            sigma = select(bitcast<f32>(u.reserved0[1].z), u.glass_optics.z, band == SOURCE_LOWER && u.glass_optics.y != 0.0);
            gain = bitcast<f32>(u.reserved1.x);
            ior_delta = u.glass_optics.x;
        } else {
            p = lens_panel(indices[slot], slot);
            front = faces[slot];
            shape = lens_shape(p);
            let style = ui_style.appearances[slot];
            sigma = style.optical.z;
            gain = style.extra.x;
            ior_delta = style.extra.w;
        }
        let m = materials[p.data.y];
        let optical = lens_t_material(m, p, sigma, gain);
        if (optical.gain <= 0.0) { return vec3f(0.0); }
        let primary = slot == primary_slot;
        var base_material: LensThroughMaterial;
        if (base.id != 0u) {
            let lower = chat_primitive(base.surface, base.shape, u.viewport.w, base.id);
            base_material = lens_t_material(materials[lower.data.y], lower, bitcast<f32>(u.reserved0[1].z), bitcast<f32>(u.reserved1.x));
        }
        // Normal incidence has no lateral separation. Keep both flat and
        // zero-strength transmission on the original single RGB path.
        let paths = select(1u, 3u, primary && ior_delta > 0.0 && !lens_t_flat(front));
        var color = vec3f(0.0);
        for (var path = 0u; path < paths; path++) {
            var ior = clamp(m.optical.z, 1.001, 3.0);
            if (path == 1u) { ior = clamp(ior - ior_delta, 1.001, 3.0); }
            if (path == 2u) { ior = clamp(ior + ior_delta, 1.001, 3.0); }
            // Each wavelength certifies its own finite exit, blockers,
            // internal reflection branches and path-length Frost variance.
            let bend = lens_bend(p, shape, xy - p.a.xy, front, ior, px, size, indices, slot, base);
            if (primary) {
                let sample_color = lens_t_backdrop(bend, optical, size, blur_variance, band, base_material);
                if (path == 0u) { color = sample_color; }
                if (path == 1u) { color.r = sample_color.r; }
                if (path == 2u) { color.b = sample_color.b; }
            } else {
                var total = vec3f(0.0);
                var mass = 0.0;
                var variance = 0.0;
                for (var i = 0u; i < bend.count; i++) {
                    let node = bend.nodes[i];
                    let w = lens_t_power(node, optical);
                    let y = dot(w, vec3f(0.2126, 0.7152, 0.0722));
                    total += w;
                    mass += y;
                    variance += y * optical.variance_per_unit * node.distance;
                }
                if (mass <= 0.0) { return vec3f(0.0); }
                throughput *= total;
                blur_variance += variance / mass;
            }
        }
        if (primary) { return throughput * color; }
    }
    var flat: LensBend;
    flat.nodes[0] = LensThrough(px, 0.0, 1.0, 0.0);
    flat.count = 1u;
    let air = LensThroughMaterial(vec3f(0.0), 1.0, 0.0);
    return throughput * lens_t_backdrop(flat, air, size, blur_variance, band, air);
}

// Only two partial silhouettes can add cuts. Full surfaces and any further
// partials still participate in ownership at each sample; a third subpixel
// sliver may be missed. Quad/clip cuts are exact in area for two drivers.
struct LensFootprint {
    center: vec2f, shape: LensShape, lo: vec2f, hi: vec2f, y: vec2f, curved: bool,
}

fn lens_footprint(center: vec2f, shape: LensShape, lo: vec2f, hi: vec2f) -> LensFootprint {
    let clipped = vec2f(max(lo.x, center.x + shape.left * shape.scale.x), lo.y);
    let y = lens_coverage_span(center, shape, clipped, hi, 1u);
    let a = (clipped - center) / shape.scale;
    let b = (hi - center) / shape.scale;
    // A clipped flat face or straight side needs just its interval midpoint.
    let inner = shape.half_size.xy - shape.corner;
    let curved = shape.corner > 0.0 && all(max(abs(a), abs(b)) > inner) &&
        lens_side(max(abs(a), abs(b)), shape) > 0.0;
    return LensFootprint(center, shape, clipped, hi, y, curved);
}

// A single partial outline: integrate *across* its steepest flank. Tangent
// strips and the unglazed spans retain their exact positive area. Sampling
// along the clipped chord resolves real exits that its midpoint can miss.
struct LensEdgeRule { axis: u32, rows: u32, cols: u32, tangent: vec2f }
struct LensEdgeTap { point: vec2f, weight: f32 }
struct LensEdgeCursor { chord: vec2f, band: vec2f, limit: u32 }
fn lens_edge_rule(w: LensFootprint, xy: vec2f, half_px: f32, seam: bool) -> LensEdgeRule {
    var rule: LensEdgeRule;
    if (seam) { return rule; }
    let shape = w.shape;
    let local = xy - w.center;
    let far = (abs(local) + half_px) / shape.scale;
    let side = lens_side(far, shape);
    if (shape.edge <= 0.0 || side <= -0.2 * shape.edge) { return rule; }
    let core = shape.half_size.xy - shape.corner;
    let q = abs(local / shape.scale) - core;
    var g = max(vec2f(0.0), q) / shape.scale;
    if (shape.clipped) { g = abs(lens_signed_gradient(local / shape.scale, shape)) / shape.scale; }
    if (all(g == vec2f(0.0))) { g = select(vec2f(0.0, 1.0), vec2f(1.0, 0.0), q.x >= q.y); }
    rule.axis = select(1u, 0u, g.x >= g.y);
    rule.tangent = lens_coverage_span(w.center, shape, w.lo, w.hi, 1u - rule.axis);
    if (rule.tangent.y <= rule.tangent.x) { return rule; }
    rule.rows = select(1u, 5u, all(far > core));
    // Split each affine octagonal chord at its real vertex/pixel events.
    // Three base strata plus at most eight cuts fit twelve positive rows.
    if (shape.clipped) { rule.rows = 12u; }
    rule.cols = 25u;
    // A narrow roll spans fewer physical pixels at the same normalized
    // change of normal. Keep lateral strata at roughly 0.55 px of roll
    // per node, with a floor for subpixel silhouettes and a hard cap.
    // Long rolls preserve the dense rule: a narrow angular exit there
    // maps to a much larger fraction of the pixel's covered energy.
    let roll_pixels = shape.edge * shape.scale[rule.axis] / (2.0 * half_px);
    rule.cols = clamp(u32(ceil(roll_pixels / 0.55)), 13u, 25u);
    if (rule.rows == 5u && roll_pixels <= 8.0) { rule.rows = 3u; }
    return rule;
}
fn lens_edge_tap(w: LensFootprint, r: LensEdgeRule, index: u32, lo: vec2f, hi: vec2f,
        cursor: ptr<function, LensEdgeCursor>) -> LensEdgeTap {
    let a = r.axis;
    let t = 1u - a;
    let extent = hi - lo;
    let span = r.tangent;
    var p = 0.5 * (lo + hi);
    if (index < 2u) {
        let part = select(vec2f(lo[t], span.x), vec2f(span.y, hi[t]), index == 1u);
        p[t] = mix(part.x, part.y, 0.5);
        return LensEdgeTap(p, (part.y - part.x) / extent[t]);
    }
    let stride = r.cols + 2u;
    let row = (index - 2u) / stride;
    let col = (index - 2u) % stride;
    var row_weight: f32;
    if (w.shape.clipped) {
        if (col == 0u) {
            let tangent_lo = (*cursor).band.y;
            var tangent_hi = span.y;
            for (var grid = 1u; grid < 3u; grid++) {
                let cut = mix(span.x, span.y, f32(grid) / 3.0);
                if (cut > tangent_lo) { tangent_hi = min(tangent_hi, cut); }
            }
            tangent_hi = lens_clipped_next_cut(w.center, w.shape, w.lo, w.hi, tangent_lo, tangent_hi, t);
            (*cursor).band = vec2f(tangent_lo, tangent_hi);
            // Finish this row. Once at span.y, all later rows are zero width
            // regardless of chord coverage or which surface owns the taps.
            if (tangent_hi == span.y) { (*cursor).limit = index + stride; }
        }
        let band = (*cursor).band;
        if (band.y <= band.x) {
            p[t] = mix(span.x, span.y, (f32(row) + 0.5) / f32(r.rows));
            return LensEdgeTap(p, 0.0);
        }
        p[t] = 0.5 * (band.x + band.y);
        row_weight = (band.y - band.x) / extent[t];
    } else {
        let v = (f32(row) + 0.5) / f32(r.rows);
        p[t] = mix(span.x, span.y, v);
        row_weight = (span.y - span.x) / (extent[t] * f32(r.rows));
    }
    if (col == 0u) {
        var row_lo = w.lo; row_lo[t] = p[t];
        var row_hi = w.hi; row_hi[t] = p[t];
        (*cursor).chord = lens_coverage_span(w.center, w.shape, row_lo, row_hi, a);
    }
    let chord = (*cursor).chord;
    if (chord.y <= chord.x) { return LensEdgeTap(p, select(0.0, row_weight, col == 0u)); }
    if (col < 2u) {
        let part = select(vec2f(lo[a], chord.x), vec2f(chord.y, hi[a]), col == 1u);
        p[a] = mix(part.x, part.y, 0.5);
        return LensEdgeTap(p, row_weight * (part.y - part.x) / extent[a]);
    }
    // Shift strata between tangent rows; opposite row pairs remain symmetric.
    let shift = select((f32((2u * row + 2u) % 3u) + 0.5) / 3.0,
        (f32((2u * row + 3u) % 5u) + 0.5) / 5.0, r.rows == 5u);
    p[a] = mix(chord.x, chord.y, (f32(col - 2u) + shift) / f32(r.cols));
    return LensEdgeTap(p, row_weight * (chord.y - chord.x) / (extent[a] * f32(r.cols)));
}

fn lens_next_cut(start: f32, end: f32, span: vec2f) -> f32 {
    if (span.y <= span.x || span.y <= start) { return end; }
    return min(end, select(span.y, span.x, span.x > start));
}

fn lens_damage_contains(rect: vec2u, tile: vec2u) -> bool {
    let lo = vec2u(rect.x & 65535u, rect.x >> 16u);
    let hi = vec2u(rect.y & 65535u, rect.y >> 16u);
    return all(tile >= lo) && all(tile < hi);
}

fn lens_damage_needs_chat(lo: vec2f, hi: vec2f) -> bool {
    // Same candidate test as chat_tile_test. Keep the entire tile when any
    // descriptor could feed a silhouette/mounted sample, even when its
    // reconstructed receiver point could drift outside the pixel footprint.
    for (var i = 0u; i < min(u.viewport.z, CHAT_CAPACITY); i++) {
        let slab = u.chat_patches[i];
        if (!all(abs(slab.center) <= vec4f(8.0)) || !all(abs(slab.half) <= vec4f(8.0)) ||
                !all(abs(slab.clip) <= vec4f(8.0))) { return true; }
        let a = max(lo, max(slab.clip.xy, slab.center.xy - slab.half.xy));
        let b = min(hi, min(slab.clip.zw, slab.center.xy + slab.half.xy));
        if (all(a < b)) { return true; }
    }
    return false;
}

// @lens:reflect
const LAMP_CACHE_READ: u32 = 0x80000000u;
const LAMP_CACHE_PIXEL_WORDS: u32 = 6u;

// @lens:end
// @lens:cache
// @lens:uncached fn lens_lamp_cache_entry(tile: vec2u) -> u32 { return 0u; }
fn lens_lamp_cache_entry(tile: vec2u) -> u32 {
    let words = arrayLength(&lamp_cache);
    if (words <= 4u) { return 0u; }
    // Header: tile dimensions and two reserved words. The host owns the
    // table and allocates disjoint payloads; compute only writes payloads.
    let tiles = vec2u(lamp_cache[0], lamp_cache[1]);
    if (any(tile >= tiles)) { return 0u; }
    let table_end = 4u + tiles.x * tiles.y;
    let index = 4u + tile.y * tiles.x + tile.x;
    if (index >= table_end || table_end > words) { return 0u; }
    let entry = lamp_cache[index];
    let start = entry & ~LAMP_CACHE_READ;
    // Check the whole tile so mask preparation uses the same hit decision
    // in every lane, including lanes padded past the viewport.
    if (start == 0u || start < table_end || start + 64u * LAMP_CACHE_PIXEL_WORDS > words) { return 0u; }
    return entry;
}

// @lens:uncached fn lens_lamp_cache_load_rgb(word: u32) -> vec3f { return vec3f(0.0); }
fn lens_lamp_cache_load_rgb(word: u32) -> vec3f {
    return bitcast<vec3f>(vec3u(lamp_cache[word], lamp_cache[word + 1u], lamp_cache[word + 2u]));
}

// @lens:uncached fn lens_lamp_cache_store_rgb(word: u32, rgb: vec3f) {}
fn lens_lamp_cache_store_rgb(word: u32, rgb: vec3f) {
    let bits = bitcast<vec3u>(rgb);
    lamp_cache[word] = bits.x;
    lamp_cache[word + 1u] = bits.y;
    lamp_cache[word + 2u] = bits.z;
}

// @lens:end
@compute @workgroup_size(8,8,1)
fn lens_main(@builtin(global_invocation_id) gid: vec3u, @builtin(workgroup_id) tile: vec3u,
        @builtin(local_invocation_index) lane: u32) {
    let size = vec2f(u.viewport.xy);
    var chat_candidates = vec2u(0u);
    let has_chat = u.viewport.z != 0u;
// @lens:reflect
    // Small sets and overflow retain the original ordered full-span scan.
    let lamp_span = ui_material.indices.w;
    let has_mask = LENS_GLASS_REFLECTIONS && lamp_span > 8u && lamp_span <= LENS_LAMP_MASK_CAPACITY;
// @lens:end
// @lens:off     let has_mask = false;
    let origin = vec2f(tile.xy * 8u);
    let shift = vec2f(size.x, 0.0);
    let offset = vec2f(0.8, 0.5);
    // Slight outward padding covers the separate per-pixel center and
    // half-pixel operations, including at a tile boundary.
    let a = (origin - shift) / size.y * LENS_RASTER_Y + offset;
    let b = (origin + 8.0 - shift) / size.y * LENS_RASTER_Y + offset;
    let tile_lo = min(a, b) - 2.0e-6;
    let tile_hi = max(a, b) + 2.0e-6;
    // Uniform before either barrier. Off these rectangles no OLD or NEW
    // light (including unchanged lights) can open the structural center
    // gate, so neither transformed bevel taps nor the rail rule run. Flat
    // reflection evaluates at the center and has the same outer AABB gate.
// @lens:reflect
    // The host disables the lamp atlas on a damage dispatch; FILL reaches every selected lane.
// @lens:end
    let lens_input = lens_source.base;
    if (lens_source.crop.z == 0u && lens_source.topbar_crop.z == 0u && lens_input.w != 0u && any(lens_input.yz != vec2u(0u)) &&
            !lens_damage_contains(lens_input.yz, tile.xy) &&
            !lens_damage_contains(u.counts.yz, tile.xy) &&
            !lens_damage_contains(u.reserved1.zw, tile.xy) && !lens_damage_needs_chat(tile_lo, tile_hi)) { return; }
// @lens:reflect
    var cache_entry = 0u;
    if (LENS_GLASS_REFLECTIONS) { cache_entry = lens_lamp_cache_entry(tile.xy); }
    let cache_read = (cache_entry & LAMP_CACHE_READ) != 0u;
    let cache_fill = cache_entry != 0u && !cache_read;
    let evaluate_lamp = LENS_GLASS_REFLECTIONS && !cache_read;
    // Keep the original uniform barrier guards. Only the reflection-only
    // work between barriers can depend on the storage-buffer lookup.
    let prepare_lamp_mask = has_mask && !cache_read;
    lens_lamp_masked = prepare_lamp_mask;
// @lens:end
    if (has_chat || has_mask) {
        if (has_chat && lane < 2u) { atomicStore(&chat_tile_bits[lane], 0u); }
// @lens:reflect
        if (prepare_lamp_mask && lane < 4u) { atomicStore(&lens_lamp_tile_bits[lane], 0u); }
// @lens:end
        // Both masks share the same two barriers. Padded lanes participate.
        workgroupBarrier();
        if (has_chat) { chat_tile_test(lane, tile_lo, tile_hi); }
// @lens:reflect
        if (prepare_lamp_mask) {
            lens_lamp_tile_lo = tile_lo;
            lens_lamp_tile_hi = tile_hi;
            let count = lens_light_count();
            let fringe = 0.5 / size.y;
            if (lane < count) { lens_lamp_tile_test(lane, tile_lo, tile_hi, fringe); }
            if (lane + 64u < count) { lens_lamp_tile_test(lane + 64u, tile_lo, tile_hi, fringe); }
        }
// @lens:end
        workgroupBarrier();
        if (has_chat) { chat_candidates = vec2u(atomicLoad(&chat_tile_bits[0]), atomicLoad(&chat_tile_bits[1])); }
// @lens:reflect
        if (prepare_lamp_mask) {
            lens_lamp_bits = vec4u(atomicLoad(&lens_lamp_tile_bits[0]), atomicLoad(&lens_lamp_tile_bits[1]),
                atomicLoad(&lens_lamp_tile_bits[2]), atomicLoad(&lens_lamp_tile_bits[3]));
        }
// @lens:end
    }
    if (any(gid.xy >= u.viewport.xy)) { return; }
// @lens:reflect
    let cache_word = (cache_entry & ~LAMP_CACHE_READ) +
        (gid.x % 8u + (gid.y % 8u) * 8u) * LAMP_CACHE_PIXEL_WORDS;
// @lens:end
    let px = vec2f(gid.xy);
    let hi = size - 1.0;
    let raster_center = px + 0.5;
    let xy = (raster_center - vec2f(size.x, 0.0)) / size.y * vec2f(1.0, -1.0) + vec2f(0.8, 0.5);
    let indices = vec4u(lens_input.x, ui_material.indices.x, ui_style.indices.xy);
    let count = min(u.counts.x, arrayLength(&primitives));
    joined = lens_join(indices, count);
    var guide = vec4f(0.0);
    var nearest_z = -1.0e20;
    var nearest_slot = 4u;
    var nearest_normal = LENS_VIEW;
    var bevel_pixel = false;
    var faces: array<LensFace, 4>;
    var overlap = 0u;
    var coverage_overlap = 0u;
    var partial = 0u;
    var structural_full = false;
    var rear_slots = 0u;
    let half_pixel = 0.5 / size.y;
    // x/y = nominal bottom/top; z = local front including the edge roll.
    var depths: array<vec3f, 4>;

    for (var slot = 0u; slot < 4u; slot++) {
        let index = indices[slot];
        if (index >= count) { continue; }
        let p = lens_panel(index, slot);
        let id = 3000u + slot;
        if (!lens_registered(p, slot)) { continue; }
// @lens:reflect
        if (slot == 0u && ui_style.appearances[0].extra.z == 1.0) { lens_composer_front_z = p.a.z + p.b.z; }
// @lens:end
        let local = xy - p.a.xy;
        let shape = lens_shape(p);
        let lo = max(local - half_pixel, vec2f(shape.left * shape.scale.x, -p.b.y));
        let high = local + half_pixel;
        if (any(high < lo) || any(lo > p.b.xy)) { continue; }
        overlap |= 1u << slot;
        if (p.a.z + p.b.z - shape.edge < LENS_CAMERA_Z) {
            let kind = lens_coverage_kind(p.a.xy, shape, xy - half_pixel, xy + half_pixel);
            if (kind != 0u) { coverage_overlap |= 1u << slot; }
            if (kind == 1u) { partial |= 1u << slot; }
            structural_full = structural_full || (kind == 2u && p.a.z + p.b.z < LENS_CAMERA_Z);
        }
        var visible_lo = lo;
        if (joined.engaged && slot == 3u) { visible_lo.x = max(lo.x, joined.seam - p.a.x); }
        if (shape.edge > 0.0 && visible_lo.x < high.x) {
            // Distance extrema of the parent on the visible receiver footprint.
            let near = max(max(visible_lo, -high), vec2f(0.0)) / shape.scale;
            let far = max(abs(visible_lo), abs(high)) / shape.scale;
            if (lens_side(near, shape) < 0.0) {
                let side = lens_side(far, shape);
                bevel_pixel = bevel_pixel || side > -shape.edge;
// @lens:reflect
                if (LENS_GLASS_REFLECTIONS && side > -shape.edge * LENS_REAR_MAX_DEPTH && ui_style.appearances[slot].optical.x > 0.0) {
                    rear_slots |= 1u << slot;
                }
// @lens:end
            }
        }
        let front = lens_face(local, shape);
        if (!front.covered) { continue; }
        let z = p.a.z + front.height;
        if (z >= LENS_CAMERA_Z) { continue; }

        faces[slot] = front;
        // Keep nominal slab identities for coincident-layer deduplication.
        let optical_z = primitives[index].a.z;
        depths[slot] = vec3f(optical_z - p.b.z, optical_z + p.b.z, z);
        if (z > nearest_z) {
            nearest_z = z;
            nearest_slot = slot;
            nearest_normal = front.normal;
            guide = vec4f(front.normal.xy, LENS_CAMERA_Z - z, f32(id));
        }
    }

    let pixel_lo = xy - half_pixel;
    let pixel_hi = xy + half_pixel;
    let seam_pixel = joined.engaged && (overlap & 12u) == 12u &&
        pixel_lo.x < joined.seam && joined.seam < pixel_hi.x;
    var chat: ChatHit;
    var mounted: ChatHit;
    let mounted_mask = chat_mounted_mask(chat_candidates);
    if (any(mounted_mask != vec2u(0u))) {
        mounted = chat_lens_hit(xy, half_pixel, mounted_mask);
        chat_candidates &= ~mounted_mask;
    }
    let has_mounted = mounted.id != 0u;
    let mounted_partial = any(mounted.partial != vec2u(0u));
    if (!structural_full && (!has_mounted || mounted_partial) && any(chat_candidates != vec2u(0u))) {
        chat = chat_lens_hit(xy, half_pixel, chat_candidates);
    }
    if (!has_mounted && coverage_overlap == 0u && chat.id == 0u && nearest_slot == 4u && !bevel_pixel && !seam_pixel) {
// @lens:reflect
        // Initialize even the uncovered lanes of a partially occupied tile.
        if (cache_fill) {
            lens_lamp_cache_store_rgb(cache_word, vec3f(0.0));
            lens_lamp_cache_store_rgb(cache_word + 3u, vec3f(0.0));
        }
// @lens:end
        let pixel = vec2i(gid.xy);
        textureStore(out_color, pixel, lens_hdr(lens_background(px)));
        textureStore(out_reflection, pixel, lens_hdr(vec3f(0.0)));
        textureStore(out_guide, pixel, vec4f(0.0));
        return;
    }
    let mixed = mounted_partial || partial != 0u || any(chat.partial != vec2u(0u));
    let split = mixed || seam_pixel;
    let composer_mix = mixed && coverage_overlap == 1u && ui_style.appearances[0].extra.z == 1.0;
    // Two measured crops of one current-frame source. Each receiver consumes
    // the source only under its own guide; the wall samples still see native XY.
    let foreground_id = u32(u.glass_optics.y);
    let crop = lens_source.crop;
    let bar = lens_source.topbar_crop;
    let inside_crop = all(gid.xy >= crop.xy) && all(gid.xy < crop.xy + crop.zw);
    let lower_source = lens_replay_crop(crop) && lens_replay_atlas();
    let foreground_source = foreground_id != 0u && has_mounted && inside_crop && lower_source;
    let composer_source = foreground_id == 0u && (coverage_overlap & 1u) != 0u &&
        ui_style.appearances[0].extra.z == 1.0 && lower_source;
    let bar_source = (coverage_overlap & 8u) != 0u && all(gid.xy >= bar.xy) && all(gid.xy < bar.xy + bar.zw) &&
        lens_replay_crop(bar) && lens_replay_atlas();
    // Only wholly covered footprints enter the through-path rule. A steep
    // L4 flank can turn the internal ray onto a different exit/bounce within
    // a pixel. At d = -0.20·edge the circular section reaches n.z ≈ 0.80;
    // the stretched ellipse's smaller side gradient only makes it shallower.
    // Use the outward footprint bound so narrow rolls do not depend on phase.
    var steep = false;
    var critical_wall: LensFootprint;
    if (!split && mounted.face.covered && mounted.shape.edge > 0.0) {
        let far = abs(xy - mounted.surface.center.xy) + half_pixel;
        if (lens_side(far, mounted.shape) > -0.20 * mounted.shape.edge) {
            critical_wall = lens_footprint(mounted.surface.center.xy, mounted.shape, pixel_lo, pixel_hi);
            steep = true;
        }
    }
    if (!steep && !split && (bevel_pixel || chat.face.covered)) {
        var receivers = coverage_overlap;
        if (receivers == 0u && chat.face.covered) { receivers = 1u << CHAT_SLOT; }
        while (receivers != 0u) {
            let slot = firstTrailingBit(receivers);
            receivers &= receivers - 1u;
            var center = chat.surface.center.xy;
            var shape = chat.shape;
            if (slot != CHAT_SLOT) {
                let p = lens_panel(indices[slot], slot);
                center = p.a.xy;
                shape = lens_shape(p);
            }
            let rel = abs(xy - center);
            let far = (rel + half_pixel) / shape.scale;
            let side = lens_side(far, shape);
            if (shape.edge <= 0.0 || side <= -0.20 * shape.edge) { continue; }
            critical_wall = lens_footprint(center, shape, pixel_lo, pixel_hi);
            steep = true;
            // In a stack prefer the curved primary spatial owner; a single
            // footprint still includes the attenuation of every retained slab.
            if (slot == nearest_slot || slot == CHAT_SLOT) { break; }
        }
    }
    var walls: array<LensFootprint, 2>;
    var wall_count = 0u;
    var chat_partial = chat.partial;
    // Mount first, then structural walls, then ordinary chat paint order.
    if (mounted_partial && (mounted.scoped_partial == 0u || any(mounted.authored_partial != vec2u(0u)))) {
        var p = mounted.surface;
        var shape = mounted.shape;
        if (mounted.scoped_partial != 0u) {
            // The difference uses the structural scope wall below. Don't
            // spend a second wall on an authored slab that covers the pixel.
            let group = select(0u, 1u, mounted.authored_partial.y != 0u);
            p = u.chat_patches[group * 32u + firstLeadingBit(mounted.authored_partial[group])];
            shape = chat_shape(p);
        } else if ((foreground_source && mounted.id != foreground_id) || composer_source) {
            // The center guide can be a fully covered lower card. Partition
            // at the retained upper partial as well, so a popup keeps its
            // own area when Composer replay passes through the lower card.
            let group = select(0u, 1u, mounted.partial.y != 0u);
            let index = group * 32u + firstLeadingBit(mounted.partial[group]);
            if (composer_source || CHAT_GUIDE_BASE + index == foreground_id) {
                p = u.chat_patches[index];
                shape = chat_shape(p);
            }
        }
        walls[0] = lens_footprint(p.center.xy, shape, max(pixel_lo, p.clip.xy), min(pixel_hi, p.clip.zw));
        wall_count = 1u;
    }
    for (var i = wall_count; i < 2u; i++) {
        if (partial != 0u) {
            let slot = firstTrailingBit(partial);
            partial &= partial - 1u;
            let p = lens_panel(indices[slot], slot);
            walls[i] = lens_footprint(p.a.xy, lens_shape(p), pixel_lo, pixel_hi);
        } else if (any(chat_partial != vec2u(0u))) {
            let group = select(0u, 1u, chat_partial.y != 0u);
            let bit = firstLeadingBit(chat_partial[group]);
            chat_partial[group] &= ~(1u << bit);
            let p = u.chat_patches[group * 32u + bit];
            walls[i] = lens_footprint(p.center.xy, chat_shape(p), max(pixel_lo, p.clip.xy), min(pixel_hi, p.clip.zw));
        } else { break; }
        wall_count++;
    }

    // Share the display key's outer side bound. The roll belongs to the
    // authored shape over the whole physical pixel; clip only trims its mass.
    let chat_only = coverage_overlap == 0u && chat.id != 0u;
    var check_chat_roll = chat_only && !split;
// @lens:reflect
    let chat_strength = bitcast<f32>(u.reserved0[1].x);
    let coarse_chat = evaluate_lamp && LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE &&
        !has_mounted && chat_only && !seam_pixel && chat_strength > 0.0 && chat.shape.edge > 0.0;
    check_chat_roll = check_chat_roll || coarse_chat;
// @lens:end
    var chat_roll_pixel = false;
    if (check_chat_roll) {
        let center = chat.surface.center.xy;
        let far = max(abs(pixel_lo - center), abs(pixel_hi - center));
        chat_roll_pixel = lens_side(far, chat.shape) > -chat.shape.edge;
    }

    var transmitted = vec3f(0.0);
    // Only for mixed pixels using the host source. Naked taps see sharp scene
    // radiance; their GPUI text must not later attenuate the covered glass.
    var transmitted_with_air = vec3f(0.0);
// @lens:reflect
    var chat_lamp = vec3f(0.0);
    var scoped_lamp = vec3f(0.0);
    var scoped_lamp_near = false;
    if (evaluate_lamp) {
        scoped_lamp_near = has_mounted && lens_lamp_near_pixel(xy, half_pixel);
    }
    var chat_facet_done = false;
    if (coarse_chat && chat_roll_pixel) {
        // chat_lens_hit retains partials above the first full paint owner.
        // Match its whole paint mask, even if the center misses a thin clip.
        let patch_index = chat.id - CHAT_GUIDE_BASE;
        var owner_mask = vec2u(0u);
        owner_mask[patch_index / 32u] = 1u << (patch_index % 32u);
        if (all(chat.mask == owner_mask)) {
            let optical = bitcast<vec4f>(u.reserved0[1]);
            let facet = lens_lamp_filtered_facet(xy, 1.0 / size.y, chat.surface.center.xy, chat.surface.center.z,
                chat.shape, optical.xy, CHAT_SLOT, indices,
                max(pixel_lo, chat.surface.clip.xy), min(pixel_hi, chat.surface.clip.zw));
            if (facet.w == 1.0) {
                chat_lamp = facet.xyz; // already weighted by full pixel area, including zero on air
                chat_facet_done = true;
            }
        }
    }
    let card_lamp_roll = !has_mounted && steep && chat.shape.clipped && chat.face.covered && chat_strength > 0.0;
    let tap_chat_lamp = !chat_facet_done && evaluate_lamp && !has_mounted && (split || card_lamp_roll);
// @lens:end
    var rail_weight = 0.0;
    var composer_weight = 0.0;
    var transient_weight = 0.0;
    var foreground_weight = 0.0;
    var stacked_replay_weight = 0.0;
    var coat_join = seam_pixel && nearest_slot >= 2u && nearest_slot < 4u;
    let inv_area = 1.0 / ((pixel_hi.x - pixel_lo.x) * (pixel_hi.y - pixel_lo.y));
    var y0 = pixel_lo.y;
    var y1 = y0;
    var x0 = pixel_hi.x;
    var row = 0u;
    var rows = 1u;
    var y = xy.y;
    var spans: array<vec2f, 2>;
    var scope_spans: array<vec2f, CHAT_SCOPE_COUNT>;
    var bar_replay_weight = 0.0;
    var other_t = false;
    // Sweep sparse intervals without nesting/copying the optics body. Two
    // walls give at most five Y bands × six X cells (including the seam).
    // A lone curved wall instead uses two Gauss rows inside its projection.
    // Share a positive, normal-oriented rule across the critical roll and
    // its silhouette. Only the clipped ray interval contributes; misses retain
    // zero mass in the radiance sum. Full flat and mild rolls transmit at center.
    var edge_rule: LensEdgeRule;
    if (wall_count == 1u) { critical_wall = walls[0]; }
    if (steep || wall_count == 1u) { edge_rule = lens_edge_rule(critical_wall, xy, half_pixel, seam_pixel); }
    var split_limit = 30u;
    for (var i = 0u; i < wall_count; i++) {
        if (walls[i].shape.clipped) { split_limit = 126u; }
    }
    // Scope edges split both axes even if the authored walls already fill
    // both slots. The topbar rectangle adds at most two cuts on either axis.
    let topbar_cut = (mounted.scoped_partial & 2u) != 0u;
    let scope_bits = select(0u, mounted.scoped_partial, topbar_cut || wall_count == 2u);
    var scope_clips: array<ChatComposerClip, CHAT_SCOPE_COUNT>;
    for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
        if ((scope_bits & (1u << scope)) != 0u) { scope_clips[scope] = chat_scope(scope); }
    }
    if ((scope_bits & 1u) != 0u) { split_limit = 300u; }
    // A rectangular scope partial must visit both sides of the exact cut,
    // including when the one-wall rule would choose a roll-oriented grid.
    // An additional rectangle gives at most two Y events and two X cells;
    // 800 bounds the original two-wall + Composer + rectangle subdivision.
    if (topbar_cut) { split_limit = 800u; edge_rule.rows = 0u; }
    let limit = select(select(1u, split_limit, split), 2u + edge_rule.rows * (edge_rule.cols + 2u), edge_rule.rows != 0u);
    var edge_cursor = LensEdgeCursor(vec2f(0.0), vec2f(edge_rule.tangent.x), limit);
    // One cursor per pixel; call for every column in order, even on misses.
    for (var sample = 0u; sample < edge_cursor.limit; sample++) {
        var point = xy;
        var weight = 1.0;
        var sample_chat = chat;
        if (edge_rule.rows != 0u) {
            let tap = lens_edge_tap(critical_wall, edge_rule, sample, pixel_lo, pixel_hi, &edge_cursor);
            if (tap.weight <= 0.0) { continue; }
            point = tap.point;
            weight = tap.weight;
        } else if (split) {
            if (x0 >= pixel_hi.x) {
                if (row == rows || sample == 0u) {
                    y0 = y1;
                    if (y0 >= pixel_hi.y) { break; }
                    y1 = pixel_hi.y;
                    for (var i = 0u; i < wall_count; i++) {
                        let w = walls[i];
                        y1 = lens_next_cut(y0, y1, w.y);
                        y1 = lens_clipped_next_cut(w.center, w.shape, w.lo, w.hi, y0, y1, 1u);
                    }
                    for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
                        let clip = scope_clips[scope];
                        if (!clip.live) { continue; }
                        let band_y = lens_coverage_span(clip.center, clip.shape, pixel_lo, pixel_hi, 1u);
                        y1 = lens_next_cut(y0, y1, band_y);
                        y1 = lens_silhouette_next_cut(clip.center, clip.shape, pixel_lo, pixel_hi, y0, y1);
                        if (wall_count != 0u) {
                            y1 = lens_silhouette_next_cut(clip.center, clip.shape, walls[0].lo, walls[0].hi, y0, y1);
                        }
                    }
                    rows = select(1u, 2u, (scope_clips[0].live && !scope_clips[0].shape.clipped) ||
                        (wall_count == 1u && walls[0].curved && y0 >= walls[0].y.x && y1 <= walls[0].y.y));
                    row = 0u;
                }
                let ordinate = select(0.5, select(0.211324865, 0.788675135, row == 1u), rows == 2u);
                y = mix(y0, y1, ordinate);
                row++;
                x0 = pixel_lo.x;
                for (var i = 0u; i < wall_count; i++) {
                    let w = walls[i];
                    spans[i] = vec2f(0.0);
                    if (y >= w.y.x && y <= w.y.y) {
                        spans[i] = lens_coverage_span(w.center, w.shape, vec2f(w.lo.x, y), vec2f(w.hi.x, y), 0u);
                    }
                }
                for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
                    let clip = scope_clips[scope];
                    if (clip.live) {
                        scope_spans[scope] = lens_coverage_span(clip.center, clip.shape, vec2f(pixel_lo.x, y), vec2f(pixel_hi.x, y), 0u);
                    }
                }
            }
            var x1 = pixel_hi.x;
            if (seam_pixel && x0 < joined.seam) { x1 = joined.seam; }
            for (var i = 0u; i < wall_count; i++) { x1 = lens_next_cut(x0, x1, spans[i]); }
            for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
                if (scope_clips[scope].live) { x1 = lens_next_cut(x0, x1, scope_spans[scope]); }
            }
            weight = (x1 - x0) * (y1 - y0) * inv_area / f32(rows);
            point = vec2f(mix(x0, x1, 0.5), y);
            x0 = x1;
        }
        var owner = nearest_slot;
        var z_max = nearest_z;
        if (split || steep) {
            var covered = coverage_overlap;
            owner = 4u;
            z_max = -1.0e20;
            while (covered != 0u) {
                let slot = firstTrailingBit(covered);
                covered &= covered - 1u;
                let p = lens_panel(indices[slot], slot);
                let front = lens_face(point - p.a.xy, lens_shape(p));
                let z = p.a.z + front.height;
                faces[slot] = LensFace(front.height, front.normal, front.covered && z < LENS_CAMERA_Z);
                let nominal = primitives[indices[slot]].a.z;
                depths[slot] = vec3f(nominal - p.b.z, nominal + p.b.z, z);
                if (faces[slot].covered && z > z_max) { owner = slot; z_max = z; }
            }
            if (seam_pixel) {
                coat_join = coat_join && (owner == 2u || owner == 3u);
                rail_weight += select(0.0, weight, owner == 2u);
            }
            if (split) {
                sample_chat.face.covered = false;
                if (owner == 4u && any(chat.mask != vec2u(0u))) { sample_chat = chat_sample_hit(point, chat.mask); }
            } else if (sample_chat.face.covered) {
                // Full chat coverage/ownership was already certified above.
                sample_chat.face = lens_face(point - chat.surface.center.xy, chat.shape);
            }
        }
        if (has_mounted) {
            var disc = mounted;
            if (split || steep) { disc = chat_sample_hit(point, mounted.mask); }
            if (disc.face.covered) {
                sample_chat = disc; // still transmit through the retained structural stack
                if (seam_pixel) { coat_join = false; }
            }
// @lens:reflect
            if (evaluate_lamp && scoped_lamp_near) {
                if (chat_in_front(sample_chat, z_max)) {
                    scoped_lamp += weight * lens_lamp_chat(point, sample_chat);
                } else if (owner < 4u) {
                    scoped_lamp += weight * lens_lamp_radiance(vec3f(point, z_max), faces[owner].normal,
                        ui_style.appearances[owner].optical.xy, owner);
                }
            }
// @lens:end
        }
        // Select by this tap's front owner after reverse paint order and
        // structural depth resolution. Keep every existing T stack term.
        var band = SOURCE_WALL;
        if (composer_mix || composer_source || foreground_source || bar_source) {
            let chat_front = chat_in_front(sample_chat, z_max);
            let composer_front = owner == 0u && !chat_front;
            let use_foreground = foreground_source && chat_front && sample_chat.id == foreground_id &&
                sample_chat.surface.half.w == CHAT_FOREGROUND;
            let use_stacked = composer_source && inside_crop && coverage_overlap == 1u && owner == 0u &&
                chat_front && !chat_scope_applies(sample_chat.surface, 0u) && lens_raised(sample_chat);
            let use_bar = bar_source && owner == 3u && !chat_front;
            if ((composer_source && composer_front) || use_stacked || use_foreground) { band = SOURCE_LOWER; }
            if (use_bar) { band = SOURCE_TOPBAR; bar_replay_weight += weight; }
            if (use_foreground || use_bar) { foreground_weight += weight; }
            if (use_stacked) { stacked_replay_weight += weight; }
            if (composer_mix) {
                if (chat_front) { transient_weight += weight; }
                else if (composer_front) { composer_weight += weight; }
            }
        }
        let sample_px = px + (point - xy) * LENS_RASTER_Y * size.y;
        let position = select(clamp(sample_px, vec2f(0.0), hi), sample_px, steep);
        // Base selection is T-only. At a tap with no structural owner, keep
        // the nearest ordinary paint owner below Raised. A structural pane
        // already owns that lower band when present (e.g. Composer 3000).
        var base: ChatHit;
        if (owner == 4u && lens_raised(sample_chat) && any(chat_candidates != vec2u(0u))) {
            let hit = chat_sample_hit(point, chat_candidates);
            if (hit.face.covered && hit.surface.half.w == 0.0 && hit.surface.center.z + hit.surface.half.z + LENS_Z_EPS <
                sample_chat.surface.center.z - sample_chat.surface.half.z) { base = hit; }
        }
        other_t = other_t || (band != SOURCE_TOPBAR && weight > 0.0);
        let t = lens_transmit(point, position, size, indices, faces, depths, sample_chat, base, band);
        transmitted += weight * t;
        if (composer_source && composer_mix) {
            var scene_t = t;
            if (owner == 4u && !sample_chat.face.covered) {
                scene_t = lens_transmission_background(position, size, SOURCE_LOWER);
            }
            transmitted_with_air += weight * scene_t;
        }
// @lens:reflect
        // Preserve the original per-owner taps if the facet was not certified.
        if (tap_chat_lamp && sample_chat.face.covered) {
            chat_lamp += weight * lens_lamp_chat(point, sample_chat);
        }
// @lens:end
    }

    var reflected = vec3f(0.0);
// @lens:reflect
    if (LENS_GLASS_REFLECTIONS) {
        // Restore the initial R before adding any structural rear radiance.
        if (cache_read) {
            reflected = lens_lamp_cache_load_rgb(cache_word);
        } else {
            if (has_mounted) {
                reflected = scoped_lamp;
            } else if (!chat_only && (bevel_pixel || mixed)) {
                if (lens_lamp_near_pixel(xy, half_pixel)) {
                    reflected = lens_lamp_footprint(xy, 1.0 / size.y, overlap, indices);
                }
            } else if (nearest_slot < 4u) {
                reflected = lens_lamp_radiance(vec3f(xy, nearest_z), nearest_normal,
                    ui_style.appearances[nearest_slot].optical.xy, nearest_slot);
            }
            if (cache_fill) { lens_lamp_cache_store_rgb(cache_word, reflected); }
        }

        while (rear_slots != 0u) {
            let slot = firstTrailingBit(rear_slots);
            rear_slots &= rear_slots - 1u;
            let p = lens_panel(indices[slot], slot);
            let optical = ui_style.appearances[slot].optical;
            reflected += lens_rear_footprint(p, lens_shape(p), xy, px, size, clamp(optical.x, 0.0, 4.0),
                clamp(optical.y, 0.0, 1.0), slot, overlap, indices);
        }

        // Keep the second f32 add here, between the structural and chat/mount
        // rear terms. Pre-adding the two cached RGBs would round differently.
        if (cache_read) {
            chat_lamp = lens_lamp_cache_load_rgb(cache_word + 3u);
        } else {
            if (!chat_facet_done && !has_mounted && !split && !card_lamp_roll && chat.face.covered) {
                chat_lamp = lens_lamp_chat(xy, chat);
            }
            if (cache_fill) { lens_lamp_cache_store_rgb(cache_word + 3u, chat_lamp); }
        }
        reflected += chat_lamp;
    }
// @lens:end
    if (chat_only || (split && nearest_slot == 4u && chat.face.covered)) {
// @lens:reflect
        if (LENS_GLASS_REFLECTIONS) {
            // Structural rear is integrated above. Chat rear uses its signed
            // clipped cross-section and existing structural visibility checks.
            let optical = bitcast<vec4f>(u.reserved0[1]);
            reflected += chat_rear(chat, xy, px, size, indices, overlap, optical.xy,
                max(pixel_lo, chat.surface.clip.xy), min(pixel_hi, chat.surface.clip.zw), chat_candidates | mounted_mask);
        }
// @lens:end
        if (chat.face.covered) {
            guide = vec4f(chat.face.normal.xy, LENS_CAMERA_Z - chat.surface.center.z - chat.face.height, f32(chat.id));
        }
    }
    let mounted_z = mounted.surface.center.z + mounted.face.height;
    let mounted_owner = chat_in_front(mounted, nearest_z);
    if (has_mounted) {
// @lens:reflect
        if (LENS_GLASS_REFLECTIONS) {
            // Only the disc owns the covered receiving area. Rear rays must
            // clear finite blockers before returning from the wallpaper.
            let optical = bitcast<vec4f>(u.reserved0[1]);
            reflected += chat_rear(mounted, xy, px, size, indices, overlap, optical.xy,
                max(pixel_lo, mounted.surface.clip.xy), min(pixel_hi, mounted.surface.clip.zw), mounted_mask);
        }
// @lens:end
        if (mounted_owner) {
            guide = vec4f(mounted.face.normal.xy, LENS_CAMERA_Z - mounted_z, f32(mounted.id));
        }
    }
    let pixel = vec2i(gid.xy);
    // The resolve never uses a protected/mixed footprint as a spatial AA or
    // sharpening donor. This key follows geometry even when R is black/disabled.
    let face_key = select(1.0, f32(nearest_slot + 2u), nearest_slot < 4u);
    // Protected keys store geometry only. [-2,-1] represents the rail's
    // coverage; -3 vetoes joined-coating reconstruction across this texel.
    var display_key = select(face_key, 0.0, bevel_pixel || seam_pixel || mixed);
    if (chat_only && !split) {
        display_key = select(f32(6u + chat.id - CHAT_GUIDE_BASE), 0.0, chat_roll_pixel);
    }
    if (seam_pixel) {
        display_key = select(-3.0, -1.0 - clamp(rail_weight, 0.0, 1.0), coat_join);
    }
    if (has_mounted) {
        if (mounted_partial || split) {
            display_key = select(0.0, -3.0, seam_pixel);
        } else if (mounted_owner) {
            let far = abs(xy - mounted.surface.center.xy) + half_pixel;
            display_key = select(f32(6u + mounted.id - CHAT_GUIDE_BASE), 0.0,
                lens_side(far, mounted.shape) > -mounted.shape.edge);
        }
    }
    var reflection = lens_hdr(reflected);
    if (composer_mix) {
        display_key = COMPOSER_MIX - clamp(composer_weight, 0.0, 1.0);
        if (composer_source) {
            // Every binary16 key in [-5,-4] lies on the 1/256 grid. Round to
            // that exact grid in f32 so this decision and the later textureLoad
            // agree, including half-way ties, on the ordinary device features.
            display_key = round(display_key * 256.0) * (1.0 / 256.0);
            if (display_key < COMPOSER_MIX || stacked_replay_weight > 0.0) { transmitted = transmitted_with_air; }
        }
        reflection.a = clamp(transient_weight, 0.0, 1.0);
    }
    if (bar_replay_weight > 0.0) {
        // Full replay gets a categorical flat key distinct from wallpaper.
        // Protect partially covered or bevel pixels from all spatial donors.
        let full_bar_key = select(-0.5, 128.0 + display_key, display_key > 0.0);
        display_key = select(full_bar_key, -0.75, other_t);
    }
    textureStore(out_color, pixel, vec4f(lens_hdr(transmitted + reflected).rgb, display_key));
    textureStore(out_reflection, pixel, reflection);
    // Rgba32Float: the integer part remains the exact center material ID.
    // The fraction is frame-local dedup coverage, even when the center
    // misses a replay owner. Composer stacks also integrate naked taps in T;
    // only unreplayed transient glass keeps its share of ordinary sharp ink.
    if (stacked_replay_weight > 0.0) {
        foreground_weight = 1.0 - max(0.0, transient_weight - stacked_replay_weight);
    }
    guide.w += 0.5 * clamp(foreground_weight, 0.0, 1.0);
    textureStore(out_guide, pixel, guide);
}
