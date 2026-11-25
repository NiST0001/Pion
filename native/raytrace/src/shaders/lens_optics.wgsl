// SPDX-License-Identifier: MIT
// Assemble with media sampling, finite area geometry and reflected lamp radiance.
struct Uniforms {
    viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, reserved0: array<vec4u,2>,
    quality: vec4f, reserved1: vec4u, post: vec4f, fog_min: vec4f, fog_size: vec4f,
    chat_patches: array<ChatPatch, CHAT_CAPACITY>,
}
struct Primitive { a: vec4f, b: vec4f, data: vec4u }
struct Material { base: vec4f, emission: vec4f, optical: vec4f, absorption: vec4f }

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var<storage, read> primitives: array<Primitive>;
@group(0) @binding(2) var<storage, read> materials: array<Material>;
@group(0) @binding(3) var raster_background: texture_2d<f32>;
@group(0) @binding(4) var out_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var out_reflection: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var out_guide: texture_storage_2d<rgba32float, write>;
@group(0) @binding(7) var frost_scene: texture_2d<f32>;
@group(0) @binding(9) var frost_linear: sampler;
@group(0) @binding(14) var<uniform> lens_input: vec4u;

const LENS_VIEW: vec3f = vec3f(0.0, 0.0, 1.0);
const LENS_CAMERA_Z: f32 = 2.5;
const LENS_F0: f32 = 0.04;
const LENS_Z_EPS: f32 = 1.0e-6;

struct LensShape { half_size: vec3f, scale: vec2f, corner: f32, edge: f32, left: f32 }
struct LensJoin { engaged: bool, seam: f32, bar_seat: f32 }
var<private> joined: LensJoin;
struct LensFace { height: f32, normal: vec3f, covered: bool }
// Each node is a certified finite-wall exit of one internal Fresnel branch.
const LENS_T_EXITS: u32 = 6u;
struct LensExit { local: vec3f, distance: f32, normal: vec3f }
struct LensThrough { pixel: vec2f, distance: f32, power: f32 }
struct LensBend { nodes: array<LensThrough, LENS_T_EXITS>, count: u32 }

fn lens_shape(p: Primitive) -> LensShape {
    let radius = min(p.b.x, p.b.y);
    var shape = LensShape(p.b.xyz, vec2f(1.0), clamp(p.a.w, 0.0, radius),
        clamp(p.b.w, 0.0, min(radius, p.b.z)), -p.b.x);
    if (p.data.w == 3003u && joined.engaged) { shape.left = joined.seam - p.a.x; }
    if (p.data.x == 3u) {
        shape.half_size = vec3f(radius, radius, p.b.z);
        shape.scale = p.b.xy / radius;
        shape.corner = radius;
        shape.left = -radius;
    }
    return shape;
}

fn lens_registered(p: Primitive, slot: u32) -> bool {
    // lens_input.x may alias another registered slot when the input is off.
    return p.data.w == 3000u + slot && p.data.x == select(2u, 3u, slot == 1u) &&
        p.data.y < arrayLength(&materials) && all(p.b.xyz > vec3f(0.0)) &&
        ui_style.appearances[slot].optical.w > 0.0;
}

// Same measured contact and depth bounds as Scene::joined_panels.
fn lens_join(indices: vec4u, count: u32) -> LensJoin {
    var result: LensJoin;
    if (indices.z >= count || indices.w >= count) { return result; }
    let rail = primitives[indices.z];
    let bar = primitives[indices.w];
    if (!lens_registered(rail, 2u) || !lens_registered(bar, 3u)) { return result; }
    let seam = rail.a.x + rail.b.x;
    let left = bar.a.x - bar.b.x;
    let eps = 4.7683716e-7 * max(1.0, abs(rail.a.x) + rail.b.x + abs(bar.a.x) + bar.b.x);
    if (rail.a.w != 0.0 || abs(left - seam) > eps ||
        bar.a.y + bar.b.y > rail.a.y + rail.b.y + eps || bar.a.y - bar.b.y < rail.a.y - rail.b.y - eps) {
        return result;
    }
    let lip = rail.a.z + (rail.b.z - rail.b.w);
    return LensJoin(true, seam, min(bar.a.z, lip - bar.b.z - 2.0e-7));
}

fn lens_panel(index: u32, slot: u32) -> Primitive {
    var p = primitives[index];
    if (joined.engaged && slot == 3u) {
        p.a.z = joined.bar_seat;
        // Evaluate the continuing top/bottom profile up to the butt plane.
        // Only the cut solid participates in intersections and ownership.
        let offset = 0.5 * max(max(p.a.w, p.b.w) + (p.a.x - p.b.x - joined.seam), 0.0);
        p.a.x -= offset;
        p.b.x += offset;
    }
    return p;
}

fn lens_side(a: vec2f, shape: LensShape) -> f32 {
    let q = a - (shape.half_size.xy - shape.corner);
    // Preserve the signed side distance exactly on straight segments.
    if (q.x >= 0.0 && q.y <= 0.0) { return a.x - shape.half_size.x; }
    if (q.y >= 0.0 && q.x <= 0.0) { return a.y - shape.half_size.y; }
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - shape.corner;
}

// Orthographic section of the same L4 roll as glass_shape.rs. An ellipse is
// an affine circular extrusion; normals use the inverse XY scale.
fn lens_face(relative_xy: vec2f, shape: LensShape) -> LensFace {
    let p = relative_xy / shape.scale;
    let d = lens_side(abs(p), shape);
    let q = abs(p) - (shape.half_size.xy - shape.corner);
    let outside = max(q, vec2f(0.0));
    let z = shape.half_size.z;
    if (p.x < shape.left || d > 0.0) { return LensFace(z - shape.edge, LENS_VIEW, false); }
    if (shape.edge <= 0.0 || d <= -shape.edge) { return LensFace(z, LENS_VIEW, true); }

    let x = clamp(1.0 + d / shape.edge, 0.0, 1.0);
    let y = sqrt(sqrt((1.0 - x) * (1.0 + x) * (1.0 + x * x)));
    let direction = select(vec2f(1.0, 0.0), vec2f(0.0, 1.0), q.y > q.x);
    var gradient = direction;
    if (q.x > 0.0 && q.y > 0.0) { gradient = normalize(outside); }
    let side = select(vec2f(-1.0), vec2f(1.0), p >= vec2f(0.0));
    let n = normalize(vec3f((side * gradient / shape.scale) * (x * x * x), y * y * y));
    return LensFace(z - shape.edge + shape.edge * y, n, true);
}

// Convex membership function of the same swept L4 profile as lens_face.
// Takes absolute coordinates in shape space. Values <= 0 are inside.
fn lens_swept_field(a: vec3f, shape: LensShape) -> f32 {
    let d = lens_side(a.xy, shape);
    if (shape.edge <= 0.0) { return d; } // Z already clipped.
    let roll = max(vec2f(0.0), 1.0 + vec2f(d, a.z - shape.half_size.z) / shape.edge);
    let squared = roll * roll;
    return dot(squared, squared) - 1.0;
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
    let o = origin - p.a.xyz;
    let shape = lens_shape(p);
    let range = lens_segment_bounds(o, delta, p, shape, start);
    if (range.x >= range.y) { return false; }
    let inv_scale = vec3f(1.0 / shape.scale, 1.0);
    var a = (o + range.x * delta) * inv_scale;
    var b = (o + range.y * delta) * inv_scale;
    // Minimize the convex field on the clipped segment. The component-wise
    // closest point of its bounding box gives a conservative lower bound,
    // including for the final unresolved interval near a grazing contact.
    for (var step = 0u; step < 12u; step++) {
        let box_near = max(max(min(a, b), -max(a, b)), vec3f(0.0));
        if (lens_swept_field(box_near, shape) > 0.0) { return false; }
        let left = mix(a, b, 1.0 / 3.0);
        let right = mix(a, b, 2.0 / 3.0);
        let fl = lens_swept_field(abs(left), shape);
        let fr = lens_swept_field(abs(right), shape);
        if (min(fl, fr) <= 0.0) { return true; }
        if (fl <= fr) { b = right; }
        if (fr <= fl) { a = left; }
    }
    let box_near = max(max(min(a, b), -max(a, b)), vec3f(0.0));
    return lens_swept_field(box_near, shape) <= 0.0;
}

fn lens_blocked(origin: vec3f, end: vec3f, skip: u32) -> bool {
    // Preserve the origin gap used by ascending emitter segments, measured
    // along Z in either direction. The caller supplies the finite endpoint.
    let delta = end - origin;
    let dz = abs(delta.z);
    if (dz <= LENS_Z_EPS) { return false; }
    let start = LENS_Z_EPS / dz;
    let indices = vec4u(lens_input.x, ui_material.indices.x, ui_style.indices.xy);
    let count = min(u.counts.x, arrayLength(&primitives));
    for (var slot = 0u; slot < 4u; slot++) {
        if (slot == skip || indices[slot] >= count) { continue; }
        let p = lens_panel(indices[slot], slot);
        if (lens_registered(p, slot) && lens_segment_hits(origin, delta, p, start)) { return true; }
    }
    // Foreground rectangles and the legacy disc use their actual clipped
    // swept volume, including paths starting outside the projected face.
    for (var id = 0u; id < min(u.viewport.z, CHAT_CAPACITY); id++) {
        let pane = u.chat_patches[id];
        if (!chat_foreground(pane)) { continue; }
        if (skip == MOUNTED_SLOT && pane.half.w == 1.0) { continue; }
        if (skip == CHAT_SLOT && pane.half.w == 0.0) {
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
    let q = abs(pos.xy) - (shape.half_size.xy - shape.corner);
    var gradient = select(vec2f(1.0, 0.0), vec2f(0.0, 1.0), q.y > q.x);
    if (all(q > vec2f(0.0))) { gradient = normalize(q); }
    gradient *= select(vec2f(-1.0), vec2f(1.0), pos.xy >= vec2f(0.0));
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
    if (lens_swept_field(abs(fma(v, vec3f(hi), a)), shape) <= 0.0) {
        // A flat face or the explicit clipped end wins (exact box-plane hit).
        return LensExit(fma(dir, vec3f(hi), o), hi, n);
    }
    // A rounded side/shoulder wins. An interior witness must precede the
    // outer bound; convexity then certifies a unique outward crossing.
    // Starting on an interface can leave a few ULPs of error, so don't use
    // t=0 itself as the witness for an internal reflection.
    var lo = hi * 0.5;
    for (var step = 0u; step < 14u; step++) {
        if (lens_swept_field(abs(fma(v, vec3f(lo), a)), shape) < 0.0) { break; }
        lo *= 0.5;
    }
    if (lens_swept_field(abs(fma(v, vec3f(lo), a)), shape) >= 0.0) { return LensExit(); }
    for (var step = 0u; step < 20u; step++) {
        let t = 0.5 * (lo + hi);
        if (lens_swept_field(abs(fma(v, vec3f(t), a)), shape) > 0.0) { hi = t; }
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

fn lens_bend(p: Primitive, shape: LensShape, xy: vec2f, front: LensFace, ior: f32,
        px: vec2f, size: vec2f, indices: vec4u, slot: u32) -> LensBend {
    var bend: LensBend;
    if (lens_t_flat(front)) {
        let r = lens_t_fresnel(1.0, 1.0, ior);
        bend.nodes[0] = LensThrough(px, 2.0 * front.height, (1.0 - r) * (1.0 - r));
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
                let d = -out.z;
                let a = px + (o.xy - xy) * size.y * LENS_RASTER_Y;
                let numer = a * d + out.xy * z * size.y * LENS_RASTER_Y;
                if (all(numer >= vec2f(-0.5 * d)) && all(numer <= (size - 0.5) * d)) {
                    let lookup = numer / d;
                    let start = p.a.xyz + o;
                    let end = vec3f(start.xy + (lookup - a) * LENS_RASTER_Y / size.y, 0.0);
                    if (!lens_t_occluded(start, end, indices, slot)) {
                        bend.nodes[bend.count] = LensThrough(lookup, distance, power * (1.0 - f));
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

// Raster positions use integer pixel centers. These two sources contain scene
// radiance only. Foreground lamp cores are evaluated later on the display surface.
fn lens_background(p: vec2f) -> vec3f {
    if (lens_input.w != 0u) { return media_sample_position(p); }
    let hi = vec2i(textureDimensions(raster_background)) - vec2i(1);
    let base = vec2i(floor(p));
    let f = fract(p);
    let a = textureLoad(raster_background, base, 0).xyz;
    if (all(f == vec2f(0.0))) { return a; }
    let b = textureLoad(raster_background, min(base + vec2i(1, 0), hi), 0).xyz;
    let c = textureLoad(raster_background, min(base + vec2i(0, 1), hi), 0).xyz;
    let d = textureLoad(raster_background, min(base + vec2i(1, 1), hi), 0).xyz;
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// x = coarse level, y = coarse weight; level -1 denotes the sharp source.
fn lens_rear_lod(size: vec2f, variance: f32) -> vec2f {
    if (variance <= 0.0) { return vec2f(-1.0, 1.0); }

    // Bracket the residual source footprint with the existing linear-light
    // pyramid. Reuse the bracket across the directional quadrature taps.
    var src = vec2u(size);
    var dst = textureDimensions(frost_scene);
    var accumulated = vec2f(0.0);
    let last = textureNumLevels(frost_scene) - 1u;
    for (var level = 0u; level <= last; level++) {
        let previous = max(accumulated.x, accumulated.y);
        accumulated += lens_frost_step(size, src, dst);
        let current = max(accumulated.x, accumulated.y);
        if (variance < current) {
            return vec2f(f32(level), (variance - previous) / (current - previous));
        }
        src = dst;
        dst = max(vec2u(1u), dst / 2u);
    }
    return vec2f(f32(last), 1.0);
}

fn lens_rear_prefilter(p: vec2f, size: vec2f, lod: vec2f) -> vec3f {
    // Retain the original half-pixel-border and media cover mapping.
    let sharp_position = select(clamp(p, vec2f(0.0), size - 1.0), p, lens_input.w != 0u);
    if (lod.x < 0.0) { return lens_background(sharp_position); }
    let uv = (p + 0.5) / size;
    let coarse = textureSampleLevel(frost_scene, frost_linear, uv, lod.x).rgb;
    if (lod.y >= 1.0) { return coarse; }
    if (lod.x == 0.0) { return mix(lens_background(sharp_position), coarse, lod.y); }
    let fine = textureSampleLevel(frost_scene, frost_linear, uv, lod.x - 1.0).rgb;
    return mix(fine, coarse, lod.y);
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
    let core = lens_rear_lod(size, peak + residual);
    if (w == 0.0) { return LensRearLobes(core, core, 0.0); }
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
const LENS_RASTER_Y: vec2f = vec2f(1.0, -1.0);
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
    for (var id = 0u; id < min(u.viewport.z, CHAT_CAPACITY); id++) {
        let pane = u.chat_patches[id];
        if (!chat_foreground(pane) || (ctx.slot == MOUNTED_SLOT && pane.half.w == 1.0)) { continue; }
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

// Outward normal at a bracketed boundary. Use the actual planar cut or
// the analytic gradient of the L4 sweep, including the back roll.
fn lens_contact_normal(o: vec3f, shape: LensShape) -> vec3f {
    let p = o / vec3f(shape.scale, 1.0);
    if (shape.left > -shape.half_size.x && p.x <= shape.left + 2.0e-7) { return vec3f(-1, 0, 0); }
    let q = abs(p.xy) - (shape.half_size.xy - shape.corner);
    let s = sign(p);
    var gradient = select(vec2f(1, 0), vec2f(0, 1), q.y > q.x);
    if (all(q > vec2f(0.0))) { gradient = normalize(q); }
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
    if (radius > 0.0) {
        return lens_rear_cells(ctx, softness, section, radial, span, radius,
            tangent_mass, tangent_span, straight, 0.0, clear);
    }

    let axis = select(0u, 1u, radial.y != 0.0);
    let tangent = 1u - axis;
    let sign_n = radial[axis];
    let raster_to_world = LENS_RASTER_Y / ctx.size.y;
    let outer_world = ctx.xy + (section.outer - ctx.pixel) * raster_to_world;
    let last_world = ctx.xy + (lens_rear_hit(ctx, section, right) - ctx.pixel) * raster_to_world;
    let along = vec2f(abs(radial.y), -abs(radial.x));
    let center = 0.5 * (straight.x + straight.y);
    let count = min(u.counts.x, arrayLength(&primitives));
    var shadows: array<LensRearShadow, 3>;
    var shadow_count = 0u;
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
    if (shadow_count == 0u) {
        return lens_rear_cells(ctx, softness, section, radial, span, radius,
            tangent_mass, tangent_span, straight, 0.0, clear);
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
                half_width, 0.0, straight, t, masks);
        }
        start = end;
    }
    return sum;
}

fn lens_rear_cells(ctx: LensRearPixel, softness: LensRearSoft, section: LensRearSlice, radial: vec2f,
        span: vec2f, radius: f32, tangent_mass: f32, tangent_span: f32, straight: vec4f,
        tangent_node: f32, shadows: array<vec2f, 3>) -> vec3f {
    let n = radial / ctx.scale;
    let g = section.gradient;
    let fixed_node = radius == 0.0 && tangent_mass > 0.0;
    var a = span.x;
    let b = span.y;
    var sum = vec3f(0.0);
    let contact = lens_contact_possible(ctx);
    var hit_left = lens_rear_hit(ctx, section, lens_rear_point(ctx, section, a));
    // Keep the quadrature mass in receiver space. Both ends need smaller
    // cells: the projected hit starts as d^(3/4) and then steepens again
    // near the grazing asymptote. These cells are only visited on the edge.
    // On an arc, four extra receiver-space cells reduce the projected
    // depth chord without moving angular nodes or borrowing visible area.
    let cells = 10u + select(0u, u32(floor(4.0 * smoothstep(0.0, 0.1, ctx.rough))), radius > 0.0);
    // At most six additional events, even when three blocker intervals
    // overlap. Advance across their union without depositing blocked mass.
    var i = 1u;
    for (var step = 0u; step < cells + 6u && i <= cells; step++) {
        let t = f32(i) / f32(cells);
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
            if (lens_rear_visible(ctx, pos, false) && (blocked || lens_blocked(pos, endpoint, ctx.slot))) {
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
            } else if (lens_rear_visible(ctx, pos, false)) {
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
                    // Spend the extra taps on the rough footprint; retain the
                    // original quadrature budget in the mirror limit.
                    let density = smoothstep(0.0, 0.1, ctx.rough);
                    let budget = 4.0 + floor(12.0 * density);
                    let taps = u32(clamp(ceil(major / max(1.0, mix(2.0, 0.9, density) * core)), 1.0, budget));
                    let step = major / f32(taps);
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
                    var filtered = vec3f(0.0);
                    for (var j = 0u; j < taps; j++) {
                        let t = (f32(j) + 0.5) / f32(taps);
                        let sample = hit + min(2.0 * t - 1.0, 0.0) * (hit - hit_left) +
                            max(2.0 * t - 1.0, 0.0) * (hit_right - hit);
                        let center = lens_rear_radiance(sample - offset, ctx.size, lobes) +
                            lens_rear_radiance(sample + offset, ctx.size, lobes);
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

fn lens_rear_footprint(p: Primitive, shape: LensShape, xy: vec2f, px: vec2f, size: vec2f,
        strength: f32, rough: f32, slot: u32, overlap: u32, indices: vec4u) -> vec3f {
    let half_size = shape.half_size.xy * size.y;
    let radius = shape.corner * size.y;
    let core = half_size - radius;
    let half_pixel = 0.5 / shape.scale;
    let base_z = p.a.z + shape.half_size.z - shape.edge;
    let logical_px = ui_style.appearances[slot].extra.y;
    var cover_variance = 0.0;
    var soft = smoothstep(0.0, 0.09, rough);
    if (soft > 0.0) {
        // z increases over the roll and down <= 1, so this is a lower
        // bound on every cell's existing projected roughness sigma.
        if (2.0 * rough * rough * base_z * size.y >= 2.8 * logical_px) {
            soft = 0.0;
        } else if (lens_input.w != 0u) {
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

fn lens_frost_sample(uv: vec2f, size: vec2f, dims: vec2u, level: u32,
        variance: f32, prefilter: vec2f) -> vec3f {
    if (all(dims == vec2u(1u))) { return textureLoad(frost_scene, vec2i(0), i32(level)).rgb; }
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
            row += a.y * textureSampleLevel(frost_scene, frost_linear, vec2f(a.x, b.x), f32(level)).rgb;
        }
        sum += b.y * row;
    }
    return sum / (x.mass * y.mass);
}

fn lens_blurred_background(p: vec2f, size: vec2f, variance: f32) -> vec3f {
    if (variance <= 0.0) { return lens_background(p); }
    let uv = (p + 0.5) / size;
    let base = textureDimensions(frost_scene);
    var prefilter = lens_frost_step(size, vec2u(size), base);
    let spacing = size / vec2f(base);
    // A half-res mip cannot resolve arbitrarily narrow blur. Fade in the
    // first well-sampled kernel in variance, retaining the exact clear path
    // and the seed's area-filtered minified media for the blurred component.
    let onset = prefilter + (LENS_FROST_MIN_RESIDUAL * LENS_FROST_MIN_RESIDUAL) * spacing * spacing;
    let first_variance = max(onset.x, onset.y);
    if (variance < first_variance) {
        let filtered = lens_frost_sample(uv, size, base, 0u, first_variance, prefilter);
        return mix(lens_background(p), filtered, variance / first_variance);
    }

    // Choose by nominal spacing to keep cost bounded, but reconstruct with
    // each axis's actual texel size. Blend only as the coarser grid becomes
    // sufficiently sampled, evaluating both levels at the same target variance.
    let sigma = sqrt(variance);
    let last = textureNumLevels(frost_scene) - 1u;
    let candidate = min(firstLeadingBit(max(1u, u32(sigma / (2.0 * LENS_FROST_ENTER)))), last);
    var dims = base;
    for (var i = 0u; i < candidate; i++) {
        let next = max(vec2u(1u), dims / 2u);
        if (i + 1u == candidate) {
            let h = f32(2u << candidate);
            let lo = LENS_FROST_ENTER * h;
            let hi = LENS_FROST_EXIT * h;
            if (variance < hi * hi) {
                let fine = lens_frost_sample(uv, size, dims, i, variance, prefilter);
                let t = smoothstep(lo * lo, hi * hi, variance);
                if (t <= 0.0) { return fine; }
                let coarse = lens_frost_sample(uv, size, next, candidate, variance,
                    prefilter + lens_frost_step(size, dims, next));
                return mix(fine, coarse, t);
            }
        }
        prefilter += lens_frost_step(size, dims, next);
        dims = next;
    }
    return lens_frost_sample(uv, size, dims, candidate, variance, prefilter);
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

fn lens_t_sample(bend: LensBend, m: LensThroughMaterial, size: vec2f, variance: f32) -> vec3f {
    var color = vec3f(0.0);
    for (var i = 0u; i < bend.count; i++) {
        let node = bend.nodes[i];
        let v = variance + m.variance_per_unit * node.distance;
        // The center passed the signed wall test. Reconstruct the existing
        // half-texel border correctly even for clear non-media sampling.
        let px = select(clamp(node.pixel, vec2f(0.0), size - 1.0), node.pixel, lens_input.w != 0u);
        color += lens_t_power(node, m) * lens_blurred_background(px, size, v);
    }
    return color;
}

fn lens_transmit(xy: vec2f, px: vec2f, size: vec2f, indices: vec4u,
        faces: array<LensFace, 4>, depths: array<vec3f, 4>, chat: ChatHit) -> vec3f {
    var throughput = vec3f(1.0);
    var blur_variance = 0.0;
    var primary: LensBend;
    primary.nodes[0] = LensThrough(px, 0.0, 1.0);
    primary.count = 1u;
    var primary_material = LensThroughMaterial(vec3f(0.0), 1.0, 0.0);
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
        let slot = firstTrailingBit(keep);
        keep &= keep - 1u;
        var p: Primitive;
        var front: LensFace;
        var shape: LensShape;
        var sigma: f32;
        var gain: f32;
        if (slot == CHAT_SLOT) {
            p = chat_primitive(chat.surface, chat.shape, u.viewport.w, chat.id);
            front = chat.face;
            shape = chat.shape;
            sigma = bitcast<f32>(u.reserved0[1].z);
            gain = bitcast<f32>(u.reserved1.x);
        } else {
            p = lens_panel(indices[slot], slot);
            front = faces[slot];
            shape = lens_shape(p);
            let style = ui_style.appearances[slot];
            sigma = style.optical.z;
            gain = style.extra.x;
        }
        let m = materials[p.data.y];
        let optical = lens_t_material(m, p, sigma, gain);
        if (optical.gain <= 0.0) { return vec3f(0.0); }
        let bend = lens_bend(p, shape, xy - p.a.xy, front, clamp(m.optical.z, 1.001, 3.0),
            px, size, indices, slot);
        if (slot == primary_slot) {
            primary = bend;
            primary_material = optical;
            continue;
        }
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
    return throughput * lens_t_sample(primary, primary_material, size, blur_variance);
}

// Project a footprint along one axis onto the other. For a rounded
// rectangle the widest cross section occurs at the point nearest its
// center; a zero-width cross range gives the exact chord at that ordinate.
// Scaling before the circular section also handles the attachment ellipse.
fn lens_coverage_span(center: vec2f, shape: LensShape, lo: vec2f, hi: vec2f, axis: u32) -> vec2f {
    let across = 1u - axis;
    let a = (lo - center) / shape.scale;
    let b = (hi - center) / shape.scale;
    let d = max(0.0, max(a[across], -b[across]));
    let radius = shape.corner;
    if (any(hi < lo) || d > shape.half_size[across]) { return vec2f(0.0); }
    let q = max(0.0, d - (shape.half_size[across] - radius));
    let extent = (shape.half_size[axis] - radius) + sqrt(max(0.0, (radius - q) * (radius + q)));
    let left = select(-extent, max(-extent, shape.left), axis == 0u);
    return vec2f(max(lo[axis], center[axis] + left * shape.scale[axis]),
        min(hi[axis], center[axis] + extent * shape.scale[axis]));
}

fn lens_coverage_kind(center: vec2f, shape: LensShape, lo: vec2f, hi: vec2f) -> u32 {
    let a = (lo - center) / shape.scale;
    let b = (hi - center) / shape.scale;
    if (lens_side(max(abs(a), abs(b)), shape) <= 0.0 && a.x >= shape.left) { return 2u; }
    let span = lens_coverage_span(center, shape, lo, hi, 0u);
    return select(0u, 1u, span.y > span.x);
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
fn lens_edge_rule(w: LensFootprint, xy: vec2f, half_px: f32, seam: bool) -> LensEdgeRule {
    var rule: LensEdgeRule;
    if (seam) { return rule; }
    let shape = w.shape;
    let far = (abs(xy - w.center) + half_px) / shape.scale;
    if (shape.edge <= 0.0 || lens_side(far, shape) <= -0.2 * shape.edge) { return rule; }
    let core = shape.half_size.xy - shape.corner;
    let q = abs((xy - w.center) / shape.scale) - core;
    var g = max(vec2f(0.0), q) / shape.scale;
    if (all(g == vec2f(0.0))) { g = select(vec2f(0.0, 1.0), vec2f(1.0, 0.0), q.x >= q.y); }
    rule.axis = select(1u, 0u, g.x >= g.y);
    rule.tangent = lens_coverage_span(w.center, shape, w.lo, w.hi, 1u - rule.axis);
    if (rule.tangent.y <= rule.tangent.x) { return rule; }
    rule.rows = select(1u, 5u, all(far > core));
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
        cached_chord: ptr<function, vec2f>) -> LensEdgeTap {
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
    let row = (index - 2u) / (r.cols + 2u);
    let col = (index - 2u) % (r.cols + 2u);
    let v = (f32(row) + 0.5) / f32(r.rows);
    p[t] = mix(span.x, span.y, v);
    if (col == 0u) {
        var row_lo = w.lo; row_lo[t] = p[t];
        var row_hi = w.hi; row_hi[t] = p[t];
        *cached_chord = lens_coverage_span(w.center, w.shape, row_lo, row_hi, a);
    }
    let chord = *cached_chord;
    let row_weight = (span.y - span.x) / (extent[t] * f32(r.rows));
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

@compute @workgroup_size(8,8,1)
fn lens_main(@builtin(global_invocation_id) gid: vec3u, @builtin(workgroup_id) tile: vec3u,
        @builtin(local_invocation_index) lane: u32) {
    let size = vec2f(u.viewport.xy);
    var chat_candidates = vec2u(0u);
    let has_chat = u.viewport.z != 0u;
    // Small sets and overflow retain the original ordered full-span scan.
    let lamp_span = ui_material.indices.w;
    let has_mask = lamp_span > 8u && lamp_span <= LENS_LAMP_MASK_CAPACITY;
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
    if (lens_input.w != 0u && any(lens_input.yz != vec2u(0u)) &&
            !lens_damage_contains(lens_input.yz, tile.xy) &&
            !lens_damage_contains(u.counts.yz, tile.xy) &&
            !lens_damage_contains(u.reserved1.zw, tile.xy) && !lens_damage_needs_chat(tile_lo, tile_hi)) { return; }
    lens_lamp_masked = has_mask;
    if (has_chat || has_mask) {
        if (has_chat && lane < 2u) { atomicStore(&chat_tile_bits[lane], 0u); }
        if (has_mask && lane < 4u) { atomicStore(&lens_lamp_tile_bits[lane], 0u); }
        // Both masks share the same two barriers. Padded lanes participate.
        workgroupBarrier();
        if (has_chat) { chat_tile_test(lane, tile_lo, tile_hi); }
        if (has_mask) {
            lens_lamp_tile_lo = tile_lo;
            lens_lamp_tile_hi = tile_hi;
            let count = lens_light_count();
            let fringe = 0.5 / size.y;
            if (lane < count) { lens_lamp_tile_test(lane, tile_lo, tile_hi, fringe); }
            if (lane + 64u < count) { lens_lamp_tile_test(lane + 64u, tile_lo, tile_hi, fringe); }
        }
        workgroupBarrier();
        if (has_chat) { chat_candidates = vec2u(atomicLoad(&chat_tile_bits[0]), atomicLoad(&chat_tile_bits[1])); }
        if (has_mask) {
            lens_lamp_bits = vec4u(atomicLoad(&lens_lamp_tile_bits[0]), atomicLoad(&lens_lamp_tile_bits[1]),
                atomicLoad(&lens_lamp_tile_bits[2]), atomicLoad(&lens_lamp_tile_bits[3]));
        }
    }
    if (any(gid.xy >= u.viewport.xy)) { return; }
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
                if (side > -shape.edge * LENS_REAR_MAX_DEPTH && ui_style.appearances[slot].optical.x > 0.0) {
                    rear_slots |= 1u << slot;
                }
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
        let pixel = vec2i(gid.xy);
        textureStore(out_color, pixel, lens_hdr(lens_background(px)));
        textureStore(out_reflection, pixel, lens_hdr(vec3f(0.0)));
        textureStore(out_guide, pixel, vec4f(0.0));
        return;
    }
    let mixed = mounted_partial || partial != 0u || any(chat.partial != vec2u(0u));
    let split = mixed || seam_pixel;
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
            if (shape.edge <= 0.0 || lens_side(far, shape) <= -0.20 * shape.edge) { continue; }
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
    if (mounted_partial) {
        let p = mounted.surface;
        walls[0] = lens_footprint(p.center.xy, mounted.shape, max(pixel_lo, p.clip.xy), min(pixel_hi, p.clip.zw));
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

    var transmitted = vec3f(0.0);
    var chat_lamp = vec3f(0.0);
    var scoped_lamp = vec3f(0.0);
    let scoped_lamp_near = has_mounted && lens_lamp_near_pixel(xy, half_pixel);
    var rail_weight = 0.0;
    var coat_join = seam_pixel && nearest_slot >= 2u && nearest_slot < 4u;
    let inv_area = 1.0 / ((pixel_hi.x - pixel_lo.x) * (pixel_hi.y - pixel_lo.y));
    var y0 = pixel_lo.y;
    var y1 = y0;
    var x0 = pixel_hi.x;
    var row = 0u;
    var rows = 1u;
    var y = xy.y;
    var spans: array<vec2f, 2>;
    // Sweep sparse intervals without nesting/copying the optics body. Two
    // walls give at most five Y bands × six X cells (including the seam).
    // A lone curved wall instead uses two Gauss rows inside its projection.
    // Share a positive, normal-oriented rule across the critical roll and
    // its silhouette. Only the clipped ray interval contributes; misses retain
    // zero mass in the radiance sum. Full flat and mild rolls use the center.
    var edge_rule: LensEdgeRule;
    if (wall_count == 1u) { critical_wall = walls[0]; }
    if (steep || wall_count == 1u) { edge_rule = lens_edge_rule(critical_wall, xy, half_pixel, seam_pixel); }
    let limit = select(select(1u, 30u, split), 2u + edge_rule.rows * (edge_rule.cols + 2u), edge_rule.rows != 0u);
    var edge_chord: vec2f;
    for (var sample = 0u; sample < limit; sample++) {
        var point = xy;
        var weight = 1.0;
        var sample_chat = chat;
        if (edge_rule.rows != 0u) {
            let tap = lens_edge_tap(critical_wall, edge_rule, sample, pixel_lo, pixel_hi, &edge_chord);
            if (tap.weight <= 0.0) { continue; }
            point = tap.point;
            weight = tap.weight;
        } else if (split) {
            if (x0 >= pixel_hi.x) {
                if (row == rows || sample == 0u) {
                    y0 = y1;
                    if (y0 >= pixel_hi.y) { break; }
                    y1 = pixel_hi.y;
                    for (var i = 0u; i < wall_count; i++) { y1 = lens_next_cut(y0, y1, walls[i].y); }
                    rows = select(1u, 2u, wall_count == 1u && walls[0].curved &&
                        y0 >= walls[0].y.x && y1 <= walls[0].y.y);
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
            }
            var x1 = pixel_hi.x;
            if (seam_pixel && x0 < joined.seam) { x1 = joined.seam; }
            for (var i = 0u; i < wall_count; i++) { x1 = lens_next_cut(x0, x1, spans[i]); }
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
            if (scoped_lamp_near) {
                let z = sample_chat.surface.center.z + sample_chat.face.height;
                if (sample_chat.face.covered && z > z_max) {
                    let optical = bitcast<vec4f>(u.reserved0[1]);
                    let slot = select(CHAT_SLOT, MOUNTED_SLOT, sample_chat.surface.half.w == 1.0);
                    scoped_lamp += weight * lens_lamp_radiance(vec3f(point, z), sample_chat.face.normal, optical.xy, slot);
                } else if (owner < 4u) {
                    scoped_lamp += weight * lens_lamp_radiance(vec3f(point, z_max), faces[owner].normal,
                        ui_style.appearances[owner].optical.xy, owner);
                }
            }
        }
        let sample_px = px + (point - xy) * LENS_RASTER_Y * size.y;
        transmitted += weight * lens_transmit(point, select(clamp(sample_px, vec2f(0.0), hi), sample_px, steep),
            size, indices, faces, depths, sample_chat);
        // Chat lamp reflection keeps its original center (or silhouette
        // area) evaluation independently of through-path quadrature.
        if (!has_mounted && split && sample_chat.face.covered) {
            let optical = bitcast<vec4f>(u.reserved0[1]);
            chat_lamp += weight * lens_lamp_radiance(vec3f(point, sample_chat.surface.center.z + sample_chat.face.height),
                sample_chat.face.normal, optical.xy, CHAT_SLOT);
        }
    }

    var reflected = vec3f(0.0);
    let chat_only = coverage_overlap == 0u && chat.id != 0u;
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

    while (rear_slots != 0u) {
        let slot = firstTrailingBit(rear_slots);
        rear_slots &= rear_slots - 1u;
        let p = lens_panel(indices[slot], slot);
        let optical = ui_style.appearances[slot].optical;
        reflected += lens_rear_footprint(p, lens_shape(p), xy, px, size, clamp(optical.x, 0.0, 4.0),
            clamp(optical.y, 0.0, 1.0), slot, overlap, indices);
    }

    if (!has_mounted && !split && chat.face.covered) {
        let optical = bitcast<vec4f>(u.reserved0[1]);
        chat_lamp = lens_lamp_radiance(vec3f(xy, chat.surface.center.z + chat.face.height), chat.face.normal, optical.xy, CHAT_SLOT);
    }
    reflected += chat_lamp;
    if (chat_only || (split && nearest_slot == 4u && chat.face.covered)) {
        // Structural rear is integrated above. Chat rear uses its signed
        // clipped cross-section and existing structural visibility checks.
        let optical = bitcast<vec4f>(u.reserved0[1]);
        reflected += chat_rear(chat, xy, px, size, indices, overlap, optical.xy,
            max(pixel_lo, chat.surface.clip.xy), min(pixel_hi, chat.surface.clip.zw));
        if (chat.face.covered) {
            guide = vec4f(chat.face.normal.xy, LENS_CAMERA_Z - chat.surface.center.z - chat.face.height, f32(chat.id));
        }
    }
    let mounted_z = mounted.surface.center.z + mounted.face.height;
    let mounted_owner = mounted.face.covered && mounted_z > nearest_z;
    if (has_mounted) {
        // Only the disc owns the covered receiving area. Rear rays must
        // clear finite blockers before returning from the wallpaper.
        let optical = bitcast<vec4f>(u.reserved0[1]);
        reflected += chat_rear(mounted, xy, px, size, indices, overlap, optical.xy,
            max(pixel_lo, mounted.surface.clip.xy), min(pixel_hi, mounted.surface.clip.zw));
        if (mounted_owner) {
            guide = vec4f(mounted.face.normal.xy, LENS_CAMERA_Z - mounted_z, f32(mounted.id));
        }
    }
    let pixel = vec2i(gid.xy);
    // The resolve never uses a protected/mixed footprint as a spatial AA or
    // sharpening donor. This key follows geometry even when R is black/disabled.
    let face_key = select(1.0, f32(nearest_slot + 2u), nearest_slot < 4u);
    // Negative keys remain protected; [-2,-1] carries the rail's strip
    // coverage, and -3 vetoes joined coating reconstruction across this texel.
    // Neither tag depends on display-only tint or opacity.
    var display_key = select(face_key, 0.0, bevel_pixel || seam_pixel || mixed);
    if (chat_only && !split) {
        let far = max(abs(pixel_lo - chat.surface.center.xy), abs(pixel_hi - chat.surface.center.xy));
        display_key = select(f32(6u + chat.id - CHAT_GUIDE_BASE), 0.0,
            lens_side(far, chat.shape) > -chat.shape.edge);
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
    textureStore(out_color, pixel, vec4f(lens_hdr(transmitted + reflected).rgb, display_key));
    textureStore(out_reflection, pixel, lens_hdr(reflected));
    textureStore(out_guide, pixel, guide);
}
