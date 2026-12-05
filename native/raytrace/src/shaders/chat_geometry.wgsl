// SPDX-License-Identifier: MIT
// Read the same finite descriptors in optics and final-pixel resolve.
const CHAT_GUIDE_BASE: u32 = 3100u;
const CHAT_CAPACITY: u32 = 64u;
const CHAT_SESSION_CARD: f32 = 2.0;
const CHAT_FOREGROUND: f32 = 3.0;
const CHAT_TRANSCRIPT_RAISED: f32 = 4.0;
struct ChatPatch { center: vec4f, half: vec4f, clip: vec4f }

fn chat_foreground_start() -> u32 {
    return u.reserved1.y;
}

fn chat_raised_kind(slab: ChatPatch) -> bool {
    return slab.half.w == CHAT_FOREGROUND || slab.half.w == CHAT_TRANSCRIPT_RAISED;
}

// The projected finite 3000 silhouette is a subtractive clip for transcript
// geometry only. Its cut has no new optical surface or material. Read the same
// registration and authored shape as the live structural lens in both passes.
struct ChatComposerClip { center: vec2f, shape: LensShape, live: bool }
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
                    chat_composer = ChatComposerClip(p.a.xy, shape, true);
                }
            }
        }
    }
    return chat_composer;
}

fn chat_composer_coverage(clip: ChatComposerClip, lo: vec2f, hi: vec2f) -> u32 {
    if (!clip.live) { return 0u; }
    return lens_coverage_kind(clip.center, clip.shape, lo, hi);
}

fn chat_in_composer(slab: ChatPatch, xy: vec2f) -> bool {
    if (slab.half.w != CHAT_TRANSCRIPT_RAISED) { return false; }
    let clip = chat_composer_clip();
    return clip.live && lens_side(abs((xy - clip.center) / clip.shape.scale), clip.shape) <= 0.0;
}

fn chat_shape(slab: ChatPatch) -> LensShape {
    let edge = bitcast<f32>(u.reserved0[1].w);
    let mounted = slab.half.w == 1.0;
    // A mounted circle's corner is its XY radius. Its packed profile lane
    // limits the real roll; for cards the lane is the octagon's corner cut.
    let cap = select(slab.half.x, slab.center.w, mounted);
    let roll = min(min(edge, cap), min(slab.half.x, min(slab.half.y, slab.half.z)));
    let corner = select(slab.center.w, slab.half.x, mounted);
    let chamfered = slab.half.w == CHAT_SESSION_CARD;
    return LensShape(slab.half.xyz, vec2f(1.0), corner, roll, -slab.half.x, chamfered);
}
