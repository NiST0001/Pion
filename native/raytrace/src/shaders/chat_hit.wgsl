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
    mask: vec2u,
    partial: vec2u,
    authored_partial: vec2u,
    scoped_partial: u32,
}

// Select the foreground suffix from the tile candidates without loading any
// patch. WGSL extractBits handles empty and entire words (including 31/63).
fn chat_mounted_mask(candidates: vec2u) -> vec2u {
    let start = chat_foreground_start();
    let low = min(start, 32u);
    let high = start - low;
    return candidates & ~vec2u(extractBits(0xffffffffu, 0u, low), extractBits(0xffffffffu, 0u, high));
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

fn chat_face(slab: ChatPatch, shape: LensShape, xy: vec2f) -> LensFace {
    var face = lens_face(xy - slab.center.xy, shape);
    face.covered = face.covered && all(xy >= slab.clip.xy) && all(xy < slab.clip.zw) && !chat_in_scope(slab, xy);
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
        let face = chat_face(slab, shape, xy);
        if (face.covered) {
            return ChatHit(slab, shape, face, CHAT_GUIDE_BASE + id, vec2u(0u), vec2u(0u), vec2u(0u), 0u);
        }
    }
    var miss: ChatHit;
    return miss;
}
