// SPDX-License-Identifier: MIT
// Read the same finite descriptors in optics and final-pixel resolve.
const CHAT_GUIDE_BASE: u32 = 3100u;
const CHAT_CAPACITY: u32 = 256u;
const CHAT_MASK_WORDS: u32 = 8u;
alias ChatMask = array<u32, 8>;

fn chat_mask_empty() -> ChatMask { var bits: ChatMask; return bits; }
fn chat_mask_any(bits: ChatMask) -> bool {
    for (var word = 0u; word < CHAT_MASK_WORDS; word++) {
        if (bits[word] != 0u) { return true; }
    }
    return false;
}
fn chat_mask_and(a: ChatMask, b: ChatMask) -> ChatMask {
    var bits: ChatMask;
    for (var word = 0u; word < CHAT_MASK_WORDS; word++) { bits[word] = a[word] & b[word]; }
    return bits;
}
fn chat_mask_and_not(a: ChatMask, b: ChatMask) -> ChatMask {
    var bits: ChatMask;
    for (var word = 0u; word < CHAT_MASK_WORDS; word++) { bits[word] = a[word] & ~b[word]; }
    return bits;
}
fn chat_mask_has(bits: ChatMask, index: u32) -> bool {
    return (bits[index / 32u] & (1u << (index % 32u))) != 0u;
}
// Pop the last painted candidate. CHAT_CAPACITY is the empty sentinel.
fn chat_mask_next(bits: ptr<function, ChatMask>) -> u32 {
    for (var remaining = CHAT_MASK_WORDS; remaining > 0u; remaining--) {
        let word = remaining - 1u;
        if ((*bits)[word] == 0u) { continue; }
        let bit = firstLeadingBit((*bits)[word]);
        (*bits)[word] &= ~(1u << bit);
        return word * 32u + bit;
    }
    return CHAT_CAPACITY;
}
const CHAT_SESSION_CARD: f32 = 2.0;
const CHAT_FOREGROUND: f32 = 3.0;
const CHAT_TRANSCRIPT_RAISED: f32 = 4.0;
const CHAT_BODY_RAISED: f32 = 5.0;
const CHAT_BODY_TRANSCRIPT_RAISED: f32 = 6.0;
const CHAT_DIVIDER: f32 = 7.0;
const CHAT_STAR: f32 = 8.0;
const CHAT_SCOPE_COUNT: u32 = 2u;
struct ChatPatch { center: vec4f, half: vec4f, clip: vec4f }

// GlassPose's high byte selects the material independently of the depth seat.
const CHAT_MENU_FROST: f32 = 4.0;
const CHAT_SIDEBAR_FROST: f32 = 5.0;
const CHAT_REQUEST_FROST: f32 = 6.0;
fn chat_neutral_frost(material: f32) -> bool {
    return material == CHAT_MENU_FROST || material == CHAT_SIDEBAR_FROST;
}
fn chat_packed_pose(index: u32) -> u32 {
    return u.chat_poses[index / 4u][index % 4u];
}

fn chat_foreground_start() -> u32 {
    return u.reserved1.y;
}

fn chat_raised_kind(slab: ChatPatch) -> bool {
    return (slab.half.w >= CHAT_FOREGROUND && slab.half.w <= CHAT_BODY_TRANSCRIPT_RAISED) ||
        slab.half.w == CHAT_STAR;
}

// The projected finite 3000 silhouette is a subtractive clip for transcript
// geometry only. Its cut has no new optical surface or material. Read the same
// registration and authored shape as the live structural lens in both passes.
struct ChatComposerClip { center: vec2f, shape: LensShape, clip: vec4f, live: bool }
var<private> chat_composer: ChatComposerClip;
var<private> chat_composer_loaded: bool;

fn chat_composer_clip() -> ChatComposerClip {
    if (!chat_composer_loaded) {
        chat_composer_loaded = true;
        let index = lens_source.base.x;
        if (index < min(u.counts.x, arrayLength(&primitives))) {
            let p = lens_panel(index, 0u);
            if (lens_registered(p, 0u)) {
                let shape = lens_shape(p);
                if (p.a.z + p.b.z - shape.edge < LENS_CAMERA_Z) {
                    chat_composer = ChatComposerClip(p.a.xy, shape, lens_source.composer_clip, true);
                }
            }
        }
    }
    return chat_composer;
}

fn chat_composer_coverage(clip: ChatComposerClip, lo: vec2f, hi: vec2f) -> u32 {
    if (!clip.live) { return 0u; }
    let low = max(lo, clip.clip.xy);
    let high = min(hi, clip.clip.zw);
    if (any(low > high)) { return 0u; }
    let kind = lens_coverage_kind(clip.center, clip.shape, low, high);
    if (kind == 2u && (any(low != lo) || any(high != hi))) { return 1u; }
    return kind;
}

fn chat_clip_span(clip: ChatComposerClip, lo: vec2f, hi: vec2f, axis: u32) -> vec2f {
    let low = max(lo, clip.clip.xy);
    let high = min(hi, clip.clip.zw);
    if (!clip.live || any(low > high)) { return vec2f(0.0); }
    return lens_coverage_span(clip.center, clip.shape, low, high, axis);
}

var<private> chat_topbar: ChatComposerClip;
var<private> chat_topbar_loaded: bool;

fn chat_scope_applies(slab: ChatPatch, scope: u32) -> bool {
    if (scope == 0u) {
        return slab.half.w == CHAT_TRANSCRIPT_RAISED || slab.half.w == CHAT_BODY_TRANSCRIPT_RAISED;
    }
    return slab.half.w == CHAT_BODY_RAISED || slab.half.w == CHAT_BODY_TRANSCRIPT_RAISED;
}

fn chat_scope(scope: u32) -> ChatComposerClip {
    if (scope == 0u) { return chat_composer_clip(); }
    if (!chat_topbar_loaded) {
        chat_topbar_loaded = true;
        let index = ui_style.indices.y;
        if (ui_style.appearances[0].extra.z == 1.0 && index < min(u.counts.x, arrayLength(&primitives))) {
            let p = primitives[index];
            if (lens_registered(p, 3u) && p.a.z + p.b.z < LENS_CAMERA_Z) {
                // A finite rectangular paint scope; the authored optical
                // profile of 3003 still determines its own T/R coverage.
                let shape = LensShape(p.b.xyz, vec2f(1.0), 0.0, 0.0, -p.b.x, false);
                chat_topbar = ChatComposerClip(p.a.xy, shape, vec4f(-1.0e20, -1.0e20, 1.0e20, 1.0e20), true);
            }
        }
    }
    return chat_topbar;
}

fn chat_in_scope(slab: ChatPatch, xy: vec2f) -> bool {
    for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
        if (!chat_scope_applies(slab, scope)) { continue; }
        let clip = chat_scope(scope);
        if (clip.live && all(xy >= clip.clip.xy) && all(xy <= clip.clip.zw) &&
            lens_side(abs((xy - clip.center) / clip.shape.scale), clip.shape) <= 0.0) { return true; }
    }
    return false;
}

fn chat_shape(slab: ChatPatch) -> LensShape {
    let edge = bitcast<f32>(u.reserved0[1].w);
    let mounted = slab.half.w == 1.0;
    // A mounted circle's corner is its XY radius. Its packed profile lane
    // limits the real roll; for cards the lane is the octagon's corner cut.
    let cap = select(slab.half.x, slab.center.w, mounted);
    let roll = min(min(edge, cap), min(slab.half.x, min(slab.half.y, slab.half.z)));
    if (slab.half.w == CHAT_STAR) {
        let radius = min(slab.half.x, slab.half.y);
        return LensShape(slab.half.xyz, vec2f(1.0), 0.0, min(roll, 0.20 * radius), -slab.half.x, false);
    }
    let corner = select(slab.center.w, slab.half.x, mounted);
    let chamfered = slab.half.w == CHAT_SESSION_CARD;
    // Inverse-scale the outline so only the L4 roll widens in screen XY.
    let scale = select(1.0, 2.0, slab.half.w == CHAT_DIVIDER);
    let half_size = vec3f(slab.half.xy / scale, slab.half.z);
    return LensShape(half_size, vec2f(scale), corner / scale, roll, -half_size.x, chamfered);
}
