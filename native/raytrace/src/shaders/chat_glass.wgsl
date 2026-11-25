// SPDX-License-Identifier: MIT
// Slot 4 is only a transient optical receiver. No chat patch occupies a scene,
// picking, preferences, or F12 material ID. Guide IDs are frame-local.
const CHAT_SLOT: u32 = 4u;
const MOUNTED_SLOT: u32 = 5u; // visibility/receiver identity; not a scene slot
const CHAT_GUIDE_BASE: u32 = 3100u;
const CHAT_CAPACITY: u32 = 64u;
struct ChatPatch { center: vec4f, half: vec4f, clip: vec4f }
struct ChatHit {
    surface: ChatPatch,
    shape: LensShape,
    face: LensFace,
    id: u32,
    mask: vec2u,
    partial: vec2u,
}

fn chat_mounted_tail() -> u32 {
    let tail = u.reserved1.y;
    return select(0u, tail, tail == min(u.viewport.z, CHAT_CAPACITY));
}

fn chat_mounted_mask(candidates: vec2u) -> vec2u {
    var mask = vec2u(0u);
    for (var id = 0u; id < min(u.viewport.z, CHAT_CAPACITY); id++) {
        if (chat_foreground(u.chat_patches[id])) {
            mask[id / 32u] |= candidates[id / 32u] & (1u << (id % 32u));
        }
    }
    return mask;
}

// Explicit-depth rectangles retain kind zero. Their center is in front of
// the structural front (0.295); legacy patches keep their original depth.
fn chat_foreground(slab: ChatPatch) -> bool {
    return slab.half.w == 1.0 || slab.center.z > 0.295;
}

fn chat_shape(slab: ChatPatch) -> LensShape {
    let edge = bitcast<f32>(u.reserved0[1].w);
    let mounted = slab.half.w == 1.0;
    // A mounted circle's corner is its XY radius. Its packed profile lane
    // limits the real roll in receiving, transmission and visibility alike.
    let cap = select(slab.half.x, slab.center.w, mounted);
    let roll = min(min(edge, cap), min(slab.half.x, min(slab.half.y, slab.half.z)));
    return LensShape(slab.half.xyz, vec2f(1.0), select(slab.center.w, slab.half.x, mounted), roll, -slab.half.x);
}

fn chat_primitive(slab: ChatPatch, shape: LensShape, material: u32, id: u32) -> Primitive {
    return Primitive(vec4f(slab.center.xyz, shape.corner), vec4f(slab.half.xyz, shape.edge), vec4u(2u, material, 0u, id));
}

fn chat_face(slab: ChatPatch, shape: LensShape, xy: vec2f) -> LensFace {
    var face = lens_face(xy - slab.center.xy, shape);
    face.covered = face.covered && all(xy >= slab.clip.xy) && all(xy < slab.clip.zw);
    return face;
}

// Each lane tests one descriptor against the whole workgroup footprint.
// This mask is transient; coverage and reverse paint order are still exact
// per pixel. All lanes, including padded dispatch lanes, reach both barriers.
var<workgroup> chat_tile_bits: array<atomic<u32>, 2>;

fn chat_tile_test(lane: u32, lo: vec2f, hi: vec2f) {
    if (lane < min(u.viewport.z, CHAT_CAPACITY)) {
        let slab = u.chat_patches[lane];
        let a = max(lo, max(slab.clip.xy, slab.center.xy - slab.half.xy));
        let b = min(hi, min(slab.clip.zw, slab.center.xy + slab.half.xy));
        if (all(a < b)) { atomicOr(&chat_tile_bits[lane / 32u], 1u << (lane % 32u)); }
    }
}

fn chat_lens_hit(xy: vec2f, half_px: f32, candidates: vec2u) -> ChatHit {
    var hit: ChatHit;
    let a = xy - half_px;
    let b = xy + half_px;
    // Retain the first center owner for the guide, and only keep candidates
    // until a patch fully covers the footprint in reverse paint order.
    var mask = candidates;
    while (any(mask != vec2u(0u))) {
        let group = select(0u, 1u, mask.y != 0u);
        let bit = firstLeadingBit(mask[group]);
        mask[group] &= ~(1u << bit);
        let id = group * 32u + bit;
        let slab = u.chat_patches[id];
        let lo = max(a, slab.clip.xy);
        let hi = min(b, slab.clip.zw);
        if (any(lo >= hi) || any(hi <= slab.center.xy - slab.half.xy) ||
            any(lo >= slab.center.xy + slab.half.xy)) { continue; }
        let shape = chat_shape(slab);
        let kind = lens_coverage_kind(slab.center.xy, shape, lo, hi);
        if (kind == 0u) { continue; }
        hit.mask[id / 32u] |= 1u << (id % 32u);
        let full = kind == 2u && all(lo == a) && all(hi == b);
        if (!full) { hit.partial[id / 32u] |= 1u << (id % 32u); }
        if (!hit.face.covered) {
            let face = chat_face(slab, shape, xy);
            if (hit.id == 0u || face.covered) {
                hit.surface = slab;
                hit.shape = shape;
                hit.face = face;
                hit.id = CHAT_GUIDE_BASE + id;
            }
        }
        if (full) { return hit; }
    }
    return hit;
}

// Resolve reverse paint order only after structural ownership is known.
fn chat_sample_hit(xy: vec2f, candidates: vec2u) -> ChatHit {
    var mask = candidates;
    while (any(mask != vec2u(0u))) {
        let group = select(0u, 1u, mask.y != 0u);
        let bit = firstLeadingBit(mask[group]);
        mask[group] &= ~(1u << bit);
        let id = group * 32u + bit;
        let slab = u.chat_patches[id];
        if (any(xy < slab.clip.xy) || any(xy >= slab.clip.zw)) { continue; }
        let shape = chat_shape(slab);
        let face = lens_face(xy - slab.center.xy, shape);
        if (face.covered) { return ChatHit(slab, shape, face, CHAT_GUIDE_BASE + id, vec2u(0u), vec2u(0u)); }
    }
    var miss: ChatHit;
    return miss;
}

fn chat_line_span(span: vec2f, point: vec2f, direction: vec2f, low: vec2f, high: vec2f) -> vec2f {
    var clip = span;
    for (var axis = 0u; axis < 2u; axis++) {
        if (abs(direction[axis]) < 1.0e-7) {
            if (point[axis] < low[axis] || point[axis] > high[axis]) { return vec2f(0.0); }
        } else {
            let a = (low[axis] - point[axis]) / direction[axis];
            let b = (high[axis] - point[axis]) / direction[axis];
            clip = vec2f(max(clip.x, min(a,b)), min(clip.y, max(a,b)));
        }
    }
    return clip;
}

// Same finite swept solid used by transmission. Clip confines visibility
// without adding a new reflective/refractive interface at the scroller cut.
fn chat_segment_hits(pane: ChatPatch, a: vec3f, b: vec3f, start: f32) -> bool {
    if (max(a.z, b.z) < pane.center.z - pane.half.z || min(a.z, b.z) > pane.center.z + pane.half.z) { return false; }
    let delta = b - a;
    // Match the half-open scroller mask for a path lying on a clip plane.
    if ((delta.x == 0.0 && a.x >= pane.clip.z) || (delta.y == 0.0 && a.y >= pane.clip.w)) { return false; }
    let lo = max(pane.clip.xy, pane.center.xy - pane.half.xy);
    let hi = min(pane.clip.zw, pane.center.xy + pane.half.xy);
    let span = chat_line_span(vec2f(start, 1.0), a.xy, delta.xy, lo, hi);
    if (span.x >= span.y) { return false; }
    let p = chat_primitive(pane, chat_shape(pane), 0u, 0u);
    return lens_segment_hits(a + span.x * delta, (span.y - span.x) * delta, p, 0.0);
}

fn chat_rear(hit: ChatHit, xy: vec2f, px: vec2f, size: vec2f, indices: vec4u,
        overlap: u32, optical: vec2f, lo: vec2f, hi: vec2f) -> vec3f {
    if (optical.x <= 0.0 || hit.shape.edge <= 0.0) { return vec3f(0.0); }
    let local = xy - hit.surface.center.xy;
    let side = lens_side(abs(local), hit.shape);
    if (side < -hit.shape.edge * LENS_REAR_MAX_DEPTH - 0.707107 / size.y) { return vec3f(0.0); }
    let q = abs(local) - (hit.shape.half_size.xy - hit.shape.corner);
    let axis = select(vec2f(1.0,0.0), vec2f(0.0,1.0), q.y > q.x);
    var radial = axis;
    if (q.x > 0.0 && q.y > 0.0) { radial = normalize(q); }
    radial *= select(vec2f(-1.0),vec2f(1.0),local >= vec2f(0.0));
    // Integrate a local cross-section of the authored roll. The clip only
    // constrains each receiving interval; the outward normal and origin
    // come from the rounded slab. Two positive nodes bound chat's rear cost.
    let extent = hit.shape.edge * size.y;
    let slot = select(CHAT_SLOT, MOUNTED_SLOT, hit.surface.half.w == 1.0);
    let ctx = LensRearPixel(xy, px, size, local * size.y, vec2f(1.0), extent,
        hit.surface.center.z + hit.surface.half.z - hit.shape.edge, slot, optical.y, overlap, indices);
    let outer = xy - side * radial;
    let span = chat_line_span(vec2f(0.0, lens_rear_critical(extent, 1.0)), outer, -radial / size.y, lo, hi);
    if (span.x >= span.y) { return vec3f(0.0); }
    let normal = radial * LENS_RASTER_Y;
    let section = LensRearSlice(px + (outer - xy) * LENS_RASTER_Y * size.y, -normal, normal, 1.0);
    // Narrow the signed finite receiving interval before sampling. A
    // viewport exit loses weight; the surviving samples are never boosted.
    var end = span.y;
    if (!lens_rear_in_view(ctx, section, lens_rear_point(ctx, section, span.x))) { return vec3f(0.0); }
    if (!lens_rear_in_view(ctx, section, lens_rear_point(ctx, section, end))) {
        var a = span.x;
        var b = end;
        for (var i = 0u; i < 7u; i++) {
            let m = 0.5 * (a + b);
            if (lens_rear_in_view(ctx, section, lens_rear_point(ctx, section, m))) { a = m; }
            else { b = m; }
        }
        end = a;
    }
    let width = end - span.x;
    if (width <= 0.0) { return vec3f(0.0); }
    let a = lens_rear_hit(ctx, section, lens_rear_point(ctx, section, span.x));
    let b = lens_rear_hit(ctx, section, lens_rear_point(ctx, section, end));
    let footprint = length(b - a) * 0.5;
    var sum = vec3f(0.0);
    for (var i = 0u; i < 2u; i++) {
        let depth = span.x + width * select(0.211324865, 0.788675135, i == 1u);
        let node = lens_rear_point(ctx, section, depth);
        let sample = lens_rear_hit(ctx, section, node);
        if (!lens_rear_donor(ctx, node.receiver, sample, node.z)) { continue; }
        let rough = optical.y * optical.y * node.z * size.y / max(node.down, 1.0e-5);
        let variance = rough * rough + footprint * footprint / 12.0;
        sum += lens_fresnel(node.nz) * lens_rear_prefilter(sample, size, lens_rear_lod(size, variance));
    }
    let coverage = width / max(abs(radial.x), abs(radial.y));
    return sum * (0.5 * min(coverage, 1.0) * optical.x);
}

