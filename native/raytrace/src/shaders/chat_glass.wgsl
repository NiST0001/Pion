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

fn chat_line_span(span: vec2f, point: vec2f, direction: vec2f, low: vec2f, high: vec2f) -> vec2f {
    var clip = span;
    for (var axis = 0u; axis < 2u; axis++) {
        if (direction[axis] == 0.0) {
            if (point[axis] < low[axis] || point[axis] > high[axis]) { return vec2f(0.0); }
        } else {
            let a = (low[axis] - point[axis]) / direction[axis];
            let b = (high[axis] - point[axis]) / direction[axis];
            clip = vec2f(max(clip.x, min(a,b)), min(clip.y, max(a,b)));
        }
    }
    return clip;
}

// Exact projected chord through the active Composer. The convex octagon is
// the box intersected with its four diagonal half-planes; the rounded profile
// is the union of the two central strips and four corner discs.
fn chat_scope_chord(clip: ChatComposerClip, span: vec2f, origin: vec2f, delta: vec2f) -> vec2f {
    if (!clip.live) { return vec2f(0.0); }
    let shape = clip.shape;
    let p = (origin - clip.center) / shape.scale;
    let d = delta / shape.scale;
    let extent = shape.half_size.xy;
    let bounds = chat_line_span(span, p, d, -extent, extent);
    if (bounds.x >= bounds.y) { return vec2f(0.0); }
    if (shape.corner <= 0.0) { return bounds; }
    if (shape.clipped) {
        var chord = bounds;
        let edge = extent.x + extent.y - shape.corner;
        for (var i = 0u; i < 4u; i++) {
            let n = select(vec2f(-1.0), vec2f(1.0), vec2u(i & 1u, i & 2u) != vec2u(0u));
            let speed = dot(n, d);
            let gap = edge - dot(n, p);
            if (speed > 0.0) { chord.y = min(chord.y, gap / speed); }
            else if (speed < 0.0) { chord.x = max(chord.x, gap / speed); }
            else if (gap < 0.0) { return vec2f(0.0); }
        }
        return chord;
    }
    let inner = extent - shape.corner;
    let s0 = chat_line_span(bounds, p, d, -vec2f(inner.x, extent.y), vec2f(inner.x, extent.y));
    let s1 = chat_line_span(bounds, p, d, -vec2f(extent.x, inner.y), vec2f(extent.x, inner.y));
    var chord = vec2f(bounds.y, bounds.x);
    if (s0.x < s0.y) { chord = s0; }
    if (s1.x < s1.y) { chord = vec2f(min(chord.x, s1.x), max(chord.y, s1.y)); }
    let speed = length(d);
    if (speed == 0.0) { return select(vec2f(0.0), bounds, lens_side(abs(p), shape) <= 0.0); }
    let axis = d / speed;
    for (var i = 0u; i < 4u; i++) {
        let sign_xy = select(vec2f(-1.0), vec2f(1.0), vec2u(i & 1u, i & 2u) != vec2u(0u));
        let r = inner * sign_xy - p;
        let across = abs(dot(r, vec2f(-axis.y, axis.x)));
        if (across >= shape.corner) { continue; }
        let reach = sqrt((shape.corner - across) * (shape.corner + across));
        let mid = dot(r, axis);
        let a = max(bounds.x, (mid - reach) / speed);
        let b = min(bounds.y, (mid + reach) / speed);
        if (a < b) { chord = vec2f(min(chord.x, a), max(chord.y, b)); }
    }
    return chord;
}

fn chat_visible_spans(slab: ChatPatch, span: vec2f, origin: vec2f, delta: vec2f) -> array<vec2f, 3> {
    var visible = array<vec2f, 3>(span, vec2f(0.0), vec2f(0.0));
    for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
        if (!chat_scope_applies(slab, scope)) { continue; }
        let cut = chat_scope_chord(chat_scope(scope), span, origin, delta);
        if (cut.x >= cut.y) { continue; }
        for (var i = 0u; i <= scope; i++) {
            let part = visible[i];
            if (part.x >= part.y || cut.x >= part.y || cut.y <= part.x) { continue; }
            visible[i] = vec2f(part.x, min(part.y, cut.x));
            let tail = vec2f(max(part.x, cut.y), part.y);
            if (tail.x < tail.y) { visible[scope + 1u] = tail; }
        }
    }
    return visible;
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
    let shape = chat_shape(pane);
    let p = chat_primitive(pane, shape, 0u, 0u);
    let visible = chat_visible_spans(pane, span, a.xy, delta.xy);
    for (var i = 0u; i < 3u; i++) {
        let lo = visible[i].x;
        let hi = visible[i].y;
        if (lo < hi && lens_shaped_segment_hits(a + lo * delta, (hi - lo) * delta, p, shape, 0.0)) { return true; }
    }
    return false;
}

// @lens:reflect
fn chat_rear(hit: ChatHit, xy: vec2f, px: vec2f, size: vec2f, indices: vec4u,
        overlap: u32, optical: vec2f, lo: vec2f, hi: vec2f, candidates: vec2u) -> vec3f {
    if (optical.x <= 0.0 || hit.shape.edge <= 0.0) { return vec3f(0.0); }
    let local = xy - hit.surface.center.xy;
    let side = lens_side(abs(local), hit.shape);
    if (side < -hit.shape.edge * LENS_REAR_MAX_DEPTH - 0.707107 / size.y) { return vec3f(0.0); }
    let q = abs(local) - (hit.shape.half_size.xy - hit.shape.corner);
    let axis = select(vec2f(1.0,0.0), vec2f(0.0,1.0), q.y > q.x);
    var radial = axis;
    if (q.x > 0.0 && q.y > 0.0) { radial = normalize(q); }
    radial *= select(vec2f(-1.0),vec2f(1.0),local >= vec2f(0.0));
    if (hit.shape.clipped) { radial = lens_signed_gradient(local, hit.shape); }
    // Integrate a local cross-section of the authored roll. The clip only
    // constrains each receiving interval; the normal and origin come from
    // the authored footprint. Use two positive nodes per surviving interval.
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
    let first = lens_rear_point(ctx, section, span.x);
    if (!lens_rear_in_view(ctx, section, first)) { return vec3f(0.0); }
    if (!lens_rear_in_view(ctx, section, lens_rear_point(ctx, section, end))) {
        var a = span.x;
        var b = end;
        for (var i = 0u; i < 7u; i++) {
            let m = 0.5 * (a + b);
            let p = lens_rear_point(ctx, section, m);
            if (lens_rear_in_view(ctx, section, p)) { a = m; }
            else { b = m; }
        }
        end = a;
    }
    let visible = chat_visible_spans(hit.surface, vec2f(span.x, end), outer, -radial / size.y);
    var width = 0.0;
    for (var i = 0u; i < 3u; i++) { width += max(0.0, visible[i].y - visible[i].x); }
    if (width <= 0.0) { return vec3f(0.0); }
    let behind_composer = !chat_foreground(hit.surface) && (overlap & 1u) != 0u &&
        ui_style.appearances[0].extra.z == 1.0;
    // Both receiving intervals share this conservative blocker proof. The
    // remaining nodes retain their own wall coordinates and Fresnel masses.
    let clear_bundle = LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE && lens_rear_bundle_clearance(ctx, section) > 0.0;
    let coverage = 0.5 * min(width / max(abs(radial.x), abs(radial.y)), 1.0) * optical.x;
    var result = vec3f(0.0);
    for (var i = 0u; i < 3u; i++) {
        let part = visible[i];
        if (part.x >= part.y) { continue; }
        result += chat_rear_interval(hit, ctx, section, part, radial, candidates, behind_composer, clear_bundle) *
            (coverage * ((part.y - part.x) / width));
    }
    return result;
}

fn chat_rear_interval(hit: ChatHit, ctx: LensRearPixel, section: LensRearSlice, span: vec2f,
        radial: vec2f, candidates: vec2u, behind_composer: bool, clear_bundle: bool) -> vec3f {
    let width = span.y - span.x;
    let a = lens_rear_hit(ctx, section, lens_rear_point(ctx, section, span.x));
    let b = lens_rear_hit(ctx, section, lens_rear_point(ctx, section, span.y));
    let footprint = length(b - a) * 0.5;
    // A long finite wall chord can already exhaust the shared W pyramid
    // before adding either receiver's roughness. Keep both visible rays;
    // only skip their level walks when the same terminal mip is certain.
    let residual = footprint * footprint / 12.0;
    let size = ctx.size;
    let terminal = LENS_REFLECTION_QUALITY >= LENS_QUALITY_BALANCED && residual >= lens_rear_terminal_bound(size);
    var sum = vec3f(0.0);
    var bracket: LensRearBracket;
    for (var i = 0u; i < 2u; i++) {
        let depth = span.x + width * select(0.211324865, 0.788675135, i == 1u);
        let node = lens_rear_point(ctx, section, depth);
        let at = ctx.xy + (node.receiver - ctx.pixel) * LENS_RASTER_Y / size.y;
        if (chat_in_scope(hit.surface, at)) { continue; }
        if (behind_composer) {
            let pane = lens_panel(ctx.indices.x, 0u);
            if (lens_face(at - pane.a.xy, lens_shape(pane)).covered) { continue; }
        }
        if (hit.shape.clipped) {
            // At a chamfer endpoint the adjoining facet can take over the
            // cross-section. Require the authored facet and paint owner.
            let visible = chat_sample_hit(at, candidates);
            if (visible.id != hit.id || abs(hit.surface.center.z + visible.face.height - node.z) > LENS_Z_EPS ||
                dot(lens_signed_gradient(at - hit.surface.center.xy, hit.shape), radial) < 0.99) { continue; }
        }
        let sample = lens_rear_hit(ctx, section, node);
        if (clear_bundle) {
            if (!lens_rear_in_domain(node.receiver, size) || !lens_rear_in_domain(sample, size)) { continue; }
        } else if (!lens_rear_donor(ctx, node.receiver, sample, node.z)) { continue; }
        let rough = ctx.rough * ctx.rough * node.z * size.y / max(node.down, 1.0e-5);
        var lod: vec2f;
        if (terminal) { lod = vec2f(f32(textureNumLevels(frost_scene) - 1u), 1.0); }
        else if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_PERFORMANCE) {
            // Reuse only the mip interval from the previous *visible* ray.
            // Each node still uses its own variance, wall hit and Fresnel mass.
            let v = rough * rough + residual;
            if (v > 0.0 && v >= bracket.span.x && v < bracket.span.y) {
                lod = vec2f(bracket.lod.x, (v - bracket.span.x) / (bracket.span.y - bracket.span.x));
            } else {
                bracket = lens_rear_bracket(size, v);
                lod = bracket.lod;
            }
        } else { lod = lens_rear_lod(size, rough * rough + residual); }
        sum += lens_fresnel(node.nz) * lens_rear_prefilter(sample, size, lod);
    }
    return sum;
}
// @lens:end

