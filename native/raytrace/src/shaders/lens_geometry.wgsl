// SPDX-License-Identifier: MIT
// Shared finite glass geometry and structural seats for optics and resolve.
struct Primitive { a: vec4f, b: vec4f, data: vec4u }
struct Material { base: vec4f, emission: vec4f, optical: vec4f, absorption: vec4f }
struct LensInput { base: vec4u, crop: vec4u, topbar_crop: vec4u, foreground_crop: vec4u, composer_clip: vec4f }
const LENS_VIEW: vec3f = vec3f(0.0, 0.0, 1.0);
const LENS_CAMERA_Z: f32 = 2.5;
const LENS_Z_EPS: f32 = 1.0e-6;

struct LensShape {
    half_size: vec3f, scale: vec2f, corner: f32, edge: f32, left: f32, clipped: bool,
}
struct LensJoin { engaged: bool, seam: f32, bar_seat: f32 }
var<private> joined: LensJoin;
struct LensFace { height: f32, normal: vec3f, covered: bool }

fn lens_shape(p: Primitive) -> LensShape {
    let radius = min(p.b.x, p.b.y);
    var shape = LensShape(p.b.xyz, vec2f(1.0), clamp(p.a.w, 0.0, radius),
        clamp(p.b.w, 0.0, min(radius, p.b.z)), -p.b.x,
        p.data.w == 3000u && ui_style.appearances[0].extra.z == 1.0);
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

// Inside the convex octagon, the maximum normalized half-plane distance
// is the exact nearest side distance. Its inward offsets drive the same L4
// roll, finite volume and bend as the rounded footprint.
fn lens_side(a: vec2f, shape: LensShape) -> f32 {
    if (shape.clipped) {
        let q = a - shape.half_size.xy;
        return max(max(q.x, q.y), (q.x + q.y + shape.corner) * inverseSqrt(2.0));
    }
    let q = a - (shape.half_size.xy - shape.corner);
    // Preserve the signed side distance exactly on straight segments.
    if (q.x >= 0.0 && q.y <= 0.0) { return a.x - shape.half_size.x; }
    if (q.y >= 0.0 && q.x <= 0.0) { return a.y - shape.half_size.y; }
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - shape.corner;
}

fn lens_side_gradient(a: vec2f, shape: LensShape) -> vec2f {
    if (shape.clipped) {
        let q = a - shape.half_size.xy;
        let diagonal = (q.x + q.y + shape.corner) * inverseSqrt(2.0);
        // Shade the straight/diagonal junction with a finite normal blend.
        // lens_face calls this only inside the authored bevel: the exact
        // half-plane distance still owns height, silhouette and coverage.
        // Keep each plane unchanged outside this local junction band.
        let width = min(shape.edge * 0.75, shape.corner * 0.25);
        if (width > 0.0) {
            let sides = vec3f(q, diagonal);
            let nearest = max(max(q.x, q.y), diagonal);
            let weight = smoothstep(vec3f(0.0), vec3f(1.0),
                clamp(vec3f(1.0) + (sides - nearest) / width, vec3f(0.0), vec3f(1.0)));
            return normalize(weight.xy + vec2f(weight.z * inverseSqrt(2.0)));
        }
        if (diagonal > max(q.x, q.y)) { return vec2f(inverseSqrt(2.0)); }
        return select(vec2f(1.0, 0.0), vec2f(0.0, 1.0), q.y > q.x);
    }
    let q = a - (shape.half_size.xy - shape.corner);
    var gradient = select(vec2f(1.0, 0.0), vec2f(0.0, 1.0), q.y > q.x);
    if (all(q > vec2f(0.0))) { gradient = normalize(q); }
    return gradient;
}

fn lens_signed_gradient(p: vec2f, shape: LensShape) -> vec2f {
    let gradient = lens_side_gradient(abs(p), shape);
    return select(vec2f(-1.0), vec2f(1.0), p >= vec2f(0.0)) * gradient;
}

// Orthographic section of the same L4 roll as glass_shape.rs. An ellipse is
// an affine circular extrusion; normals use the inverse XY scale.
fn lens_face(relative_xy: vec2f, shape: LensShape) -> LensFace {
    let p = relative_xy / shape.scale;
    let d = lens_side(abs(p), shape);
    let z = shape.half_size.z;
    if (p.x < shape.left || d > 0.0) { return LensFace(z - shape.edge, LENS_VIEW, false); }
    if (shape.edge <= 0.0 || d <= -shape.edge) { return LensFace(z, LENS_VIEW, true); }

    return lens_roll(z, shape.edge, d, lens_signed_gradient(p, shape) / shape.scale);
}

fn lens_roll(z: f32, edge: f32, d: f32, gradient: vec2f) -> LensFace {
    let x = clamp(1.0 + d / edge, 0.0, 1.0);
    let y = sqrt(sqrt((1.0 - x) * (1.0 + x) * (1.0 + x * x)));
    let n = normalize(vec3f(gradient * (x * x * x), y * y * y));
    return LensFace(z - edge + edge * y, n, true);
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
    var extent = (shape.half_size[axis] - radius) + sqrt(max(0.0, (radius - q) * (radius + q)));
    if (shape.clipped) {
        extent = min(shape.half_size[axis], shape.half_size.x + shape.half_size.y - radius - d);
    }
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

// Rounded silhouette band transitions at the straight sides, arc starts,
// and intersections with the horizontal span's two walls. These are the
// same convex chords as lens_coverage_span, with the two axes exchanged.
fn lens_silhouette_next_cut(center: vec2f, shape: LensShape, lo: vec2f, hi: vec2f,
        start: f32, end: f32) -> f32 {
    if (shape.clipped) { return lens_clipped_next_cut(center,shape,lo,hi,start,end,1u); }
    let inner = shape.half_size.xy - shape.corner;
    var cuts = vec4f(shape.half_size.y,inner.y,shape.half_size.y,shape.half_size.y);
    for (var i = 0u; i < 2u; i++) {
        let x = select(lo.x,hi.x,i == 1u);
        let q = max(0.0,abs((x-center.x)/shape.scale.x)-inner.x);
        if (q <= shape.corner) {
            cuts[i+2u] = inner.y + sqrt(max(0.0,(shape.corner-q)*(shape.corner+q)));
        }
    }
    var next = end;
    for (var i = 0u; i < 4u; i++) {
        for (var side = 0u; side < 2u; side++) {
            let cut = center.y + select(-1.0,1.0,side == 1u)*cuts[i]*shape.scale.y;
            if (cut > start) { next = min(next,cut); }
        }
    }
    return next;
}

// Chord endpoints of the clipped rectangle are piecewise affine. Split
// where a diagonal meets a straight side or either pixel boundary; midpoint
// integration on each resulting band preserves exact silhouette area.
fn lens_clipped_next_cut(center: vec2f, shape: LensShape, lo: vec2f, hi: vec2f,
        start: f32, end: f32, axis: u32) -> f32 {
    if (!shape.clipped) { return end; }
    let across = 1u - axis;
    let h = shape.half_size.xy;
    let diagonal = h.x + h.y - shape.corner;
    let cuts = vec4f(h[axis], h[axis] - shape.corner,
        diagonal - abs((lo[across] - center[across]) / shape.scale[across]),
        diagonal - abs((hi[across] - center[across]) / shape.scale[across]));
    var next = end;
    for (var i = 0u; i < 4u; i++) {
        for (var side = 0u; side < 2u; side++) {
            let cut = center[axis] + select(-1.0, 1.0, side == 1u) * cuts[i] * shape.scale[axis];
            if (cut > start) { next = min(next, cut); }
        }
    }
    return next;
}
