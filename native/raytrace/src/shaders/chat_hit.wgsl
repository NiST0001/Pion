// SPDX-License-Identifier: MIT
// Slot 4 is only a transient optical receiver. No chat patch occupies a scene,
// picking, preferences, or F12 material ID. Guide IDs are frame-local.
const CHAT_SLOT: u32 = 4u;
const MOUNTED_SLOT: u32 = 5u; // visibility/receiver identity; not a scene slot
struct ChatHit {
    surface: ChatPatch,
    shape: LensShape,
    face: LensFace,
    id: u32,
    mask: ChatMask,
    partial: ChatMask,
    authored_partial: ChatMask,
    scoped_partial: u32,
}

// Select the foreground suffix from the tile candidates without loading any
// patch. WGSL extractBits handles empty and entire words, including 255.
fn chat_mounted_mask(candidates: ChatMask) -> ChatMask {
    let start = chat_foreground_start();
    var bits: ChatMask;
    for (var word = 0u; word < CHAT_MASK_WORDS; word++) {
        let base = word * 32u;
        let count = min(start - min(start, base), 32u);
        bits[word] = candidates[word] & ~extractBits(0xffffffffu, 0u, count);
    }
    return bits;
}

fn chat_foreground(slab: ChatPatch) -> bool {
    return slab.half.w == 1.0 || chat_raised_kind(slab);
}

fn chat_in_front(hit: ChatHit, z: f32) -> bool {
    let front = hit.surface.center.z + hit.face.height;
    // An explicit front slab's depth can round to the structural front.
    return hit.face.covered && (front > z || (front == z && chat_raised_kind(hit.surface)));
}

fn chat_primitive(slab: ChatPatch, shape: LensShape, material: u32, id: u32) -> Primitive {
    return Primitive(vec4f(slab.center.xyz, shape.corner), vec4f(slab.half.xyz, shape.edge), vec4u(2u, material, 0u, id));
}

// One finite patch: four circular cuts leave pointed cusps at 0.75R.
// Return the outward XY gradient and side distance for the usual L4 roll.
fn chat_star_profile(slab: ChatPatch, xy: vec2f) -> vec3f {
    let radius = min(slab.half.x, slab.half.y);
    let p = (xy - slab.center.xy) / radius;
    if (any(abs(p) > vec2f(0.75))) { return vec3f(0.0, 0.0, radius); }
    let q = vec2f(0.90) - abs(p);
    let cut = length(vec2f(0.90, 0.15));
    let outward = normalize(q) * select(vec2f(-1.0), vec2f(1.0), p >= vec2f(0.0));
    return vec3f(outward, (cut - length(q)) * radius);
}

fn chat_surface_face(slab: ChatPatch, shape: LensShape, xy: vec2f) -> LensFace {
    if (slab.half.w != CHAT_STAR) { return lens_face(xy - slab.center.xy, shape); }
    let profile = chat_star_profile(slab, xy);
    let z = shape.half_size.z;
    if (profile.z > 0.0) { return LensFace(z - shape.edge, LENS_VIEW, false); }
    if (profile.z <= -shape.edge) { return LensFace(z, LENS_VIEW, true); }
    return lens_roll(z, shape.edge, profile.z, profile.xy);
}

fn chat_face(slab: ChatPatch, shape: LensShape, xy: vec2f) -> LensFace {
    var face = chat_surface_face(slab, shape, xy);
    face.covered = face.covered && all(xy >= slab.clip.xy) && all(xy < slab.clip.zw) && !chat_in_scope(slab, xy);
    return face;
}

// Each of 64 lanes tests up to four descriptors against the workgroup footprint.
// This mask is transient; coverage and reverse paint order are still exact
// per pixel. All lanes, including padded dispatch lanes, reach both barriers.
var<workgroup> chat_tile_bits: array<atomic<u32>, CHAT_MASK_WORDS>;

fn chat_tile_mask() -> ChatMask {
    var bits: ChatMask;
    for (var word = 0u; word < CHAT_MASK_WORDS; word++) { bits[word] = atomicLoad(&chat_tile_bits[word]); }
    return bits;
}

fn chat_tile_test(lane: u32, lo: vec2f, hi: vec2f) {
    for (var index = lane; index < min(u.viewport.z, CHAT_CAPACITY); index += 64u) {
        let slab = u.chat_patches[index];
        let a = max(lo, max(slab.clip.xy, slab.center.xy - slab.half.xy));
        let b = min(hi, min(slab.clip.zw, slab.center.xy + slab.half.xy));
        if (all(a < b)) { atomicOr(&chat_tile_bits[index / 32u], 1u << (index % 32u)); }
    }
}

fn chat_lens_hit(xy: vec2f, half_px: f32, candidates: ChatMask) -> ChatHit {
    var hit: ChatHit;
    let a = xy - half_px;
    let b = xy + half_px;
    // Retain the first center owner for the guide, and only keep candidates
    // until a patch fully covers the footprint in reverse paint order.
    var mask = candidates;
    loop {
        let id = chat_mask_next(&mask);
        if (id == CHAT_CAPACITY) { break; }
        let group = id / 32u;
        let bit = id % 32u;
        let slab = u.chat_patches[id];
        let lo = max(a, slab.clip.xy);
        let hi = min(b, slab.clip.zw);
        if (any(lo >= hi) || any(hi <= slab.center.xy - slab.half.xy) ||
            any(lo >= slab.center.xy + slab.half.xy)) { continue; }
        let shape = chat_shape(slab);
        // A nonconvex inlay never retires the underlying face by its AABB.
        let kind = select(lens_coverage_kind(slab.center.xy, shape, lo, hi), 1u, slab.half.w == CHAT_STAR);
        if (kind == 0u) { continue; }
        var scope_bits = 0u;
        var hidden = false;
        for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
            if (!chat_scope_applies(slab, scope)) { continue; }
            let cut = chat_composer_coverage(chat_scope(scope), lo, hi);
            if (cut == 2u) { hidden = true; break; }
            if (cut == 1u) { scope_bits |= 1u << scope; }
        }
        if (hidden) { continue; }
        let authored_full = kind == 2u && all(lo == a) && all(hi == b);
        let full = authored_full && scope_bits == 0u;
        hit.mask[group] |= 1u << bit;
        if (!authored_full) { hit.authored_partial[group] |= 1u << bit; }
        if (!full) { hit.partial[group] |= 1u << bit; }
        hit.scoped_partial |= scope_bits;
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
fn chat_sample_hit(xy: vec2f, candidates: ChatMask) -> ChatHit {
    var mask = candidates;
    loop {
        let id = chat_mask_next(&mask);
        if (id == CHAT_CAPACITY) { break; }
        let slab = u.chat_patches[id];
        if (any(xy < slab.clip.xy) || any(xy >= slab.clip.zw)) { continue; }
        let shape = chat_shape(slab);
        let face = chat_face(slab, shape, xy);
        if (face.covered) {
            return ChatHit(slab, shape, face, CHAT_GUIDE_BASE + id, chat_mask_empty(), chat_mask_empty(), chat_mask_empty(), 0u);
        }
    }
    var miss: ChatHit;
    return miss;
}
