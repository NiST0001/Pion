// SPDX-License-Identifier: MIT
// Receiver-space integration of the foreground-lamp term only. Pixel
// intervals are clipped against the actual inset contours, before sampling.
// T, the center guide, rear reflection, and front cores have separate paths.

struct LensLampPixel {
    xy: vec2f, inv_height: f32, slot: u32, indices: vec4u, overlap: u32,
    center: vec2f, shape: LensShape, base_z: f32, optical: vec2f,
}

fn lens_lamp_receiver(ctx: LensLampPixel, local: vec2f, mass: f32) -> vec3f {
    let front = lens_face(local, ctx.shape);
    let z = ctx.base_z + front.height;
    if (!front.covered || z >= LENS_CAMERA_Z) { return vec3f(0.0); }
    let xy = ctx.center + local;
    var other_slots = ctx.overlap & ~(1u << ctx.slot);
    while (other_slots != 0u) {
        let other = firstTrailingBit(other_slots);
        other_slots &= other_slots - 1u;
        let p = lens_panel(ctx.indices[other], other);
        if (p.a.z + p.b.z < z) { continue; }
        let face = lens_face(xy - p.a.xy, lens_shape(p));
        let oz = p.a.z + face.height;
        if (face.covered && oz < LENS_CAMERA_Z && (oz > z || (oz == z && other < ctx.slot))) {
            return vec3f(0.0);
        }
    }
    return lens_lamp_radiance(vec3f(xy,z),front.normal,ctx.optical,ctx.slot)*mass;
}

// Positive side of an inward offset of a rounded box, at tangent coordinate t.
// Offsets beyond the corner radius have a square corner, as in lens_side.
fn lens_lamp_chord(size: vec2f, corner: f32, inset: f32, t: f32, clipped: bool) -> f32 {
    let h = size - inset;
    if (abs(t) >= h.y) { return 0.0; }
    if (clipped) { return max(0.0, min(h.x, size.x + size.y - corner - sqrt(2.0) * inset - abs(t))); }
    let r = max(0.0, corner - inset);
    let q = max(0.0, abs(t) - (h.y - r));
    return h.x - r + sqrt(max(0.0, (r - q) * (r + q)));
}

const LENS_LAMP_CUTS = array<f32, 7>(0.0, 0.025, 0.065, 0.13, 0.24, 0.45, 1.0);

fn lens_lamp_interval(ctx: LensLampPixel, axis: u32, t: f32, span: vec2f, tangent_mass: f32) -> vec3f {
    let size = select(ctx.shape.half_size.yx, ctx.shape.half_size.xy, axis == 0u);
    let scale = select(ctx.shape.scale.yx, ctx.shape.scale.xy, axis == 0u);
    let corner = ctx.shape.corner;
    let edge = ctx.shape.edge;
    // Partition in a fixed fraction of the authored roll. Bias toward the
    // outer rim, where the L4 normal turns fastest. Even a clipped sliver
    // gets a sample weighted by its actual span; empty intervals cost no shading.
    var roll_pitch = max(edge * max(0.004, 0.75 * ctx.optical.y * ctx.optical.y), (ctx.inv_height / scale.x) / 24.0);
    if (LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE) {
        // Keep polished rolls on the reference grid. Broader lobes tolerate
        // wider cells without moving a shell boundary or dropping a sliver.
        roll_pitch *= 1.0 + 1.125 * smoothstep(0.10, 0.18, ctx.optical.y);
    }
    var outer = lens_lamp_chord(size, corner, 0.0, t, ctx.shape.clipped);
    var sum = vec3f(0.0);
    for (var i = 1u; i < 8u; i++) {
        if (outer <= 0.0 || span.x >= outer || span.y <= -outer) { break; }
        var inner = 0.0;
        if (i < 7u) { inner = lens_lamp_chord(size, corner, edge * LENS_LAMP_CUTS[i], t, ctx.shape.clipped); }
        // This shell occupies [-outer,-inner] and [inner,outer]. When
        // the inner shape disappears, integrate the whole remaining chord.
        let a = vec4f(max(span.x, -outer), min(span.y, select(-inner, outer, inner == 0.0)),
            max(span.x, inner), min(span.y, outer));
        let sides = select(2u, 1u, inner == 0.0);
        for (var side = 0u; side < sides; side++) {
            let lo = a[2u * side];
            let hi = a[2u * side + 1u];
            if (hi <= lo) { continue; }
            let width = hi - lo;
            // All sources see the same cells. Only the composer's curved slabs
            // subdivide: anchor at lo so a growing last cell enters at zero mass.
            let pitch = select(width, roll_pitch, ctx.slot == 0u && i < 7u);
            var left = lo;
            for (var cell = 1u; cell <= 24u && left < hi; cell++) {
                let offset = f32(cell) * pitch;
                // The final cell absorbs any remaining f32 endpoint roundoff.
                let right = select(hi, min(hi, lo + offset), cell < 24u && offset < width);
                if (right > left) {
                    let p = vec2f(0.5 * (left + right), t) * scale;
                    sum += lens_lamp_receiver(ctx, select(p.yx, p, axis == 0u), (right - left) * tangent_mass);
                }
                left = right;
            }
        }
        outer = inner;
    }
    return sum;
}

// Octagonal inset contours remain straight, with diagonal support reduced
// by sqrt(2)*inset. Split at every shell/pixel crossing before applying the
// original positive lamp quadrature, including subpixel corner slivers.
fn lens_lamp_clipped_pixel(ctx: LensLampPixel) -> vec3f {
    let local = ctx.xy - ctx.center;
    let half_pixel = vec2f(0.5 * ctx.inv_height);
    let h = ctx.shape.half_size.xy;
    let delta = abs(local) - h;
    let axis = select(1u, 0u, delta.x >= delta.y);
    let tangent = 1u - axis;
    let span = local[axis] + vec2f(-half_pixel.x, half_pixel.x);
    let tr = local[tangent] + vec2f(-half_pixel.y, half_pixel.y);
    let near_x = max(0.0, max(span.x, -span.y));
    let far_x = max(abs(span.x), abs(span.y));
    let outer = max(0.0, min(h[tangent], h.x + h.y - ctx.shape.corner - near_x));
    var lo = max(tr.x, -outer);
    let end = min(tr.y, outer);
    let unit = 0.25 / (half_pixel.x * half_pixel.y);
    var sum = vec3f(0.0);
    // Seven contours give at most 42 signed breakpoints.
    for (var band = 0u; band < 43u && lo < end; band++) {
        var hi = end;
        for (var shell = 0u; shell < 7u; shell++) {
            let inset = ctx.shape.edge * LENS_LAMP_CUTS[shell];
            let diagonal = h.x + h.y - ctx.shape.corner - sqrt(2.0) * inset;
            let extent = max(0.0, h[tangent] - inset);
            let points = clamp(vec3f(diagonal - near_x, diagonal - far_x,
                diagonal - (h[axis] - inset)), vec3f(0.0), vec3f(extent));
            for (var i = 0u; i < 3u; i++) {
                if (points[i] > lo) { hi = min(hi, points[i]); }
                if (-points[i] > lo) { hi = min(hi, -points[i]); }
            }
        }
        // Even on a straight chord a lamp highlight can be subpixel along the tangent.
        for (var node = 0u; node < 2u; node++) {
            let sign = select(-1.0, 1.0, node == 1u);
            let t = 0.5 * (lo + hi) + sign * (hi - lo) * 0.28867513;
            let weight = 0.5 * (hi - lo) * unit;
            sum += lens_lamp_interval(ctx, axis, t, span, weight);
        }
        lo = hi;
    }
    return sum;
}

// Extremize the differences between the eight signed octagon supports on
// the rectangle. Signs choose the nearest of each opposing pair. For the
// diagonal-minus-X margin the worst corner is (far X, near Y), since
// 1/sqrt(2)-1 < 0; swap axes for diagonal-minus-Y. Strict margins avoid
// certifying ties. A round box must also stay in the straight tangent slab.
fn lens_lamp_single_side(mid: vec2f, half_xy: vec2f, shape: LensShape) -> vec2f {
    let n = lens_signed_gradient(mid, shape);
    let near = abs(mid)-half_xy;
    let far = abs(mid)+half_xy;
    let low = near-shape.half_size.xy;
    let high = far-shape.half_size.xy;
    let k = inverseSqrt(2.0);
    if (all(abs(n) > vec2f(0.0))) {
        if (!shape.clipped || any(near <= vec2f(0.0)) ||
            k*(high.x+low.y+shape.corner) <= high.x || k*(low.x+high.y+shape.corner) <= high.y) {
            return vec2f(0.0);
        }
    } else {
        let a = select(0u,1u,n.x == 0.0);
        let b = 1u-a;
        if (near[a] <= 0.0 || low[a] <= high[b]) { return vec2f(0.0); }
        if (shape.clipped) {
            if (low[a] <= k*(low[a]+high[b]+shape.corner)) { return vec2f(0.0); }
        } else if (shape.corner > 0.0 && high[b] > -shape.corner) { return vec2f(0.0); }
    }
    return n;
}

// Certify ascending segments. The caller's indices come from the same
// uniforms as lens_blocked. Use the same slot skip and joined panel geometry,
// and check the entire foreground suffix, even outside the pixel/tile masks.
fn lens_lamp_facet_clear(slot: u32, indices: vec4u, floor_z: f32) -> bool {
    let count = min(u.counts.x, arrayLength(&primitives));
    for (var other = 0u; other < 4u; other++) {
        if (other == slot || indices[other] >= count) { continue; }
        let p = lens_panel(indices[other], other);
        // The baseline clips Z in translated f32 slab space. World-Z
        // separation alone can round back to equality in that subtraction.
        let below = floor_z > p.a.z + p.b.z && floor_z - p.a.z > p.b.z;
        if (!below && lens_registered(p, other)) { return false; }
    }
    for (var i = chat_foreground_start(); i < min(u.viewport.z, CHAT_CAPACITY); i++) {
        let pane = u.chat_patches[i];
        // chat_segment_hits already rejects above this absolute top. Keep
        // all panes here even where the per-ray self exclusions might apply.
        if (!(floor_z > pane.center.z + pane.half.z)) { return false; }
    }
    return true;
}

// p spans a rectangle from its deepest corner towards its shallowest.
// On the chord at projection s, return midpoint UV and chord density.
// Projected sides a >= b; the rise/plateau/fall are affine separately.
fn lens_lamp_slice(s: f32, a: f32, b: f32) -> vec3f {
    if (s < b) { return vec3f(0.5*s/a, 0.5*s/b, s/b); }
    if (s <= a || b == 0.0) { return vec3f((s-0.5*b)/a, 0.5, 1.0); }
    let t = max(0.0, a+b-s);
    return vec3f(1.0-0.5*t/a, 1.0-0.5*t/b, t/b);
}

// Integrate area and first XY moments between two parallel lines. All
// coordinates are pixel-relative; never subtract large world-area moments.
fn lens_lamp_strip(s0: f32, s1: f32, projected: vec2f) -> vec3f {
    let a = max(projected.x, projected.y);
    let b = min(projected.x, projected.y);
    var l = max(0.0, s0);
    let end = min(a+b, s1);
    var moments = vec3f(0.0);
    for (var i = 0u; i < 3u && l < end; i++) {
        var h = end;
        if (l < b) { h = min(end, b); }
        else if (l < a) { h = min(end, a); }
        let v = lens_lamp_slice(l,a,b);
        let w = lens_lamp_slice(h,a,b);
        let area = (h-l)/(6.0*a);
        moments += area * vec3f((2.0*v.z+w.z)*v.xy + (v.z+2.0*w.z)*w.xy, 3.0*(v.z+w.z));
        l = h;
    }
    return select(moments.yxz, moments, projected.x >= projected.y);
}

fn lens_lamp_roll_section(depth: f32, edge: f32) -> vec2f {
    let d = clamp(depth/edge, 0.0, 1.0);
    let x = 1.0-d;
    return vec2f(x, sqrt(sqrt(d*(1.0+x)*(1.0+x*x))));
}

fn lens_lamp_roll_angle(section: vec2f) -> f32 {
    let v = section*section*section;
    return atan2(v.x, v.y);
}

// With orthographic +Z view, every ascending ray has half-angle <= pi/4.
// Keep full density through that cone. Outside it, integrate the smooth
// positive density (tail/(tail+d))²; tail is one GGX core width, floored
// at the angular resolution. This remaps cuts, never their projected areas.
const LENS_LAMP_HALF_CONE: f32 = 0.78539816;
fn lens_lamp_angle_coord(theta: f32, tail: f32) -> f32 {
    let d = max(0.0,theta-LENS_LAMP_HALF_CONE);
    return min(theta,LENS_LAMP_HALF_CONE) + d*tail/(tail+d);
}

// lo,hi = WORLD XY intersection of pixel and receiver clip. Caller supplies
// one paint owner (for ordinary chat: no competing card/structural owner).
// w=1: integrated premultiplied R, including empty; w=0: use existing rule.
fn lens_lamp_filtered_facet(xy: vec2f, inv_height: f32, center: vec2f, base_z: f32,
        shape: LensShape, optical: vec2f, slot: u32, indices: vec4u, lo: vec2f, hi: vec2f) -> vec4f {
    if (LENS_REFLECTION_QUALITY != LENS_QUALITY_COARSE || any(shape.scale != vec2f(1.0)) ||
        shape.edge <= 0.0 || base_z+shape.half_size.z >= LENS_CAMERA_Z) { return vec4f(0.0); }
    let half_px = 0.5*inv_height;
    var low = select((lo-xy)/inv_height, vec2f(-0.5), lo <= xy-half_px);
    if (shape.left > -shape.half_size.x) { low.x = max(low.x, (shape.left-(xy.x-center.x))/inv_height); }
    let high = select((hi-xy)/inv_height, vec2f(0.5), hi >= xy+half_px);
    let extent = high-low;
    if (any(extent <= vec2f(0.0))) { return vec4f(0.0,0.0,0.0,1.0); }
    let middle = 0.5*(low+high);
    let local = (xy-center) + middle*inv_height;
    // Certify the original pixel, including a margin for world subtraction.
    // Moving a scroller clip may trim its area, never choose its facet rule.
    let guard_xy = 9.536743e-7*(abs(xy)+abs(center)+shape.half_size.xy+vec2f(shape.corner+inv_height));
    let n = lens_lamp_single_side(xy-center, vec2f(half_px)+guard_xy, shape);
    if (all(n == vec2f(0.0))) { return vec4f(0.0); }
    let projected = abs(n)*extent;
    let span = projected.x+projected.y;
    let deep = -lens_side(abs(local),shape)/inv_height + 0.5*span;
    let outer = max(0.0, deep-span);
    if (deep <= 0.0) { return vec4f(0.0,0.0,0.0,1.0); }
    if (deep <= outer) { return vec4f(0.0); } // positive span lost to f32: defer
    let edge = shape.edge/inv_height;
    let z0 = base_z + (shape.half_size.z-shape.edge);
    // Both z formulas below stay at or above the lip z0. Allow Z roundoff
    // before certifying this slot's entire pixel for upward lamp segments.
    if (!lens_lamp_facet_clear(slot, indices, z0-LENS_Z_EPS)) { return vec4f(0.0); }
    let direction = select(-extent, extent, n >= vec2f(0.0));
    let rough = clamp(optical.y,0.0,1.0);
    let broad = smoothstep(0.10,0.18,rough);
    var flat_end = edge;
    if (deep > edge) {
        // The clipped chord density rises at most linearly from the deep
        // corner: its mean lies at most 2/3 of the way to the cut. Extending
        // by <= 1/4 of the flat depth keeps that centroid on the true plane.
        // On the extension the L4 section has x <= 0.6*r, hence tan(tilt)
        // <= (0.6*r)^3/(1-0.6^4)^0.75 < 0.25*r^2 for 0 < r <= 1.
        let room = min(0.25*(deep-edge), edge*0.6*rough*broad);
        let roll = max(0.0,edge-outer);
        // Give back the separate curved strip continuously from zero area.
        // All subsequent angular cuts and their bandwidths stay anchored.
        flat_end = select(max(outer,edge-max(0.0,2.0*room-roll)),outer,roll <= room);
    }
    let pitch = max(0.012, rough*rough*mix(1.2,5.4,broad));
    let tail = max(0.012,rough*rough);
    var max_theta = 0.0;
    var last_coord = 0.0;
    var coord = 0.0;
    if (flat_end > outer) {
        max_theta = lens_lamp_roll_angle(lens_lamp_roll_section(outer,edge));
        last_coord = lens_lamp_angle_coord(max_theta,tail);
        coord = lens_lamp_angle_coord(lens_lamp_roll_angle(lens_lamp_roll_section(deep,edge)),tail);
    }
    var bottom = deep;
    var sum = vec3f(0.0);
    // A growing final strip enters at zero area. Exactly one shared lamp
    // evaluation per nonempty strip; no per-source receiver selection. The
    // coordinate is <= pi/4 + tail, pitch >= tail >= .012: <=67 curved
    // strips plus flat. Have the final iteration absorb any endpoint ulps.
    for (var i = 0u; i < 68u && bottom > outer; i++) {
        let flat = bottom > edge;
        var top = outer;
        let next_coord = select(min(last_coord,coord+pitch),last_coord,i == 67u);
        if (flat) { top = flat_end; }
        else if (next_coord < last_coord) {
            let d = max(0.0,next_coord-LENS_LAMP_HALF_CONE);
            let angle = min(max_theta,min(next_coord,LENS_LAMP_HALF_CONE) + d*tail/max(1.0e-7,tail-d));
            // Invert tan(theta)=(x/y)^3 on x^4+y^4=1.
            let cot = max(0.0,1.0/tan(angle));
            top = clamp(edge*(1.0-inverseSqrt(sqrt(1.0+pow(cot,4.0/3.0)))), outer, bottom);
        }
        var m = vec3f(0.5,0.5,1.0); // exact uncut flat centroid and area
        if (!flat || top > outer) {
            // A complete flat band (also the near-flat merge) covers the
            // whole clip rectangle: room < edge implies outer > 0 there.
            // A fully covered last chord ends at span exactly. Recovering it
            // as deep-(deep-span) loses area at large depth / narrow clips.
            let end = select(deep-top,span,top == outer && deep >= span);
            m = lens_lamp_strip(deep-bottom, end, projected);
        }
        if (m.z > 0.0) {
            let uv = clamp(m.xy/m.z,vec2f(0.0),vec2f(1.0));
            let at = xy + (middle+direction*(uv-0.5))*inv_height;
            var normal = LENS_VIEW;
            var z = base_z+shape.half_size.z;
            var material = optical;
            var cross_ratio = 1.0;
            if (!flat) {
                let sec = lens_lamp_roll_section(clamp(deep-dot(projected,uv),top,bottom),edge);
                let g = sec*sec*sec;
                normal = normalize(vec3f(n*g.x,g.y));
                z = z0 + shape.edge*sec.y;
                // The certified side turns in one meridian. Filter its span
                // in the reachable half-angle coordinate; keep the transverse
                // material width up to the 4:1 limit. An exactly polished
                // strip reaches the same limit as roughness approaches zero.
                let spread = 0.45*max(0.0,next_coord-coord);
                let alpha_m = length(vec2f(rough*rough,spread));
                material.y = sqrt(alpha_m);
                if (alpha_m > 0.0) { cross_ratio = clamp(rough*rough/alpha_m,0.25,1.0); }
            }
            sum += (m.z*extent.x*extent.y)*lens_lamp_band_radiance(vec3f(at,z),normal,material,slot,cross_ratio,true);
        }
        bottom = top;
        if (!flat) { coord = next_coord; }
    }
    return vec4f(sum,1.0);
}

fn lens_lamp_shape_pixel(ctx: LensLampPixel) -> vec3f {
    if (LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE) {
        let half_px = 0.5*ctx.inv_height;
        var lo = ctx.xy-half_px;
        if (joined.engaged && ctx.slot == 3u) { lo.x = max(lo.x,joined.seam); }
        let r = lens_lamp_filtered_facet(ctx.xy, ctx.inv_height, ctx.center, ctx.base_z, ctx.shape,
            ctx.optical, ctx.slot, ctx.indices, lo, ctx.xy+half_px);
        if (r.w != 0.0) { return r.xyz; }
    }
    if (ctx.shape.clipped) { return lens_lamp_clipped_pixel(ctx); }
    let local = (ctx.xy - ctx.center) / ctx.shape.scale;
    let half_pixel = (0.5 * ctx.inv_height) / ctx.shape.scale;
    let d = abs(local) - ctx.shape.half_size.xy;
    let axis = select(1u, 0u, d.x >= d.y);
    let tangent = 1u - axis;
    let half_size = ctx.shape.half_size.xy;
    let corner = ctx.shape.corner;
    let edge = ctx.shape.edge;
    var span = local[axis] + vec2f(-half_pixel[axis], half_pixel[axis]);
    var tr = local[tangent] + vec2f(-half_pixel[tangent], half_pixel[tangent]);
    if (joined.engaged && ctx.slot == 3u) {
        // Every bar receiver left of the rail edge lies behind the rail.
        // Clip the *interval* here: testing its midpoint would pop at subpixel phases.
        let seam = joined.seam - ctx.center.x;
        if (axis == 0u) { span.x = max(span.x, seam); }
        else { tr.x = max(tr.x, seam); }
        if (span.x >= span.y || tr.x >= tr.y) { return vec3f(0.0); }
    }
    let far_t = max(abs(tr.x), abs(tr.y));
    let unit = 0.25 / (half_pixel.x * half_pixel.y);
    // A straight strip needs one tangent sample. At a join, split where
    // the outer or flat contour crosses a pixel side so a sliver is sampled
    // even when it only clips a pixel corner.
    let core = half_size - corner;
    var lo = tr.x;
    var end = tr.y;
    var event_count = 0u;
    var events: array<f32, 12>;
    if (far_t > half_size[tangent] - max(corner, edge)) {
        let near_x = max(0.0, abs(local[axis]) - half_pixel[axis]);
        let far_x = abs(local[axis]) + half_pixel[axis];
        for (var i = 0u; i < 2u; i++) {
            let inset = f32(i) * edge;
            let r = max(0.0, corner - inset);
            let base = half_size[tangent] - inset - r;
            let c = core[axis];
            let q = clamp(vec2f(near_x, far_x) - c, vec2f(0.0), vec2f(r));
            let crossings = base + sqrt(max(vec2f(0.0), (r - q) * (r + q)));
            let offset = 6u * i;
            events[offset] = -crossings.x;
            events[offset + 1u] = -crossings.y;
            events[offset + 2u] = -base;
            events[offset + 3u] = base;
            events[offset + 4u] = crossings.y;
            events[offset + 5u] = crossings.x;
        }
        lo = max(lo, -events[5]);
        end = min(end, events[5]);
        event_count = 12u;
    }
    var sum = vec3f(0.0);
    for (var i = 0u; i <= event_count && lo < end; i++) {
        var hi = end;
        for (var j = 0u; j < event_count; j++) {
            if (events[j] > lo) { hi = min(hi, events[j]); }
        }
        let mid = 0.5 * (lo + hi);
        let nodes = select(2u, 1u, corner == 0.0 || abs(mid) <= half_size[tangent] - max(corner, edge));
        for (var node = 0u; node < nodes; node++) {
            let delta = select(0.0, (f32(node) * 2.0 - 1.0) * (hi - lo) * 0.28867513, nodes == 2u);
            sum += lens_lamp_interval(ctx, axis, mid + delta, span, (hi - lo) * unit / f32(nodes));
        }
        lo = hi;
    }
    return sum;
}

// Transient slabs share the finite lamp path. Each tap supplies the local
// covered face and normal, with its clip and paint owner already resolved.
fn lens_lamp_chat(xy: vec2f, hit: ChatHit) -> vec3f {
    let optical = bitcast<vec4f>(u.reserved0[1]);
    let slot = select(CHAT_SLOT, MOUNTED_SLOT, hit.surface.half.w == 1.0);
    return lens_lamp_radiance(vec3f(xy, hit.surface.center.z + hit.face.height), hit.face.normal, optical.xy, slot);
}

fn lens_lamp_footprint(xy: vec2f, inv_height: f32, overlap: u32, indices: vec4u) -> vec3f {
    var sum = vec3f(0.0);
    var slots = overlap;
    while (slots != 0u) {
        let slot = firstTrailingBit(slots);
        slots &= slots - 1u;
        let optical = ui_style.appearances[slot].optical.xy;
        if (optical.x <= 0.0) { continue; }
        let p = lens_panel(indices[slot], slot);
        sum += lens_lamp_shape_pixel(LensLampPixel(xy, inv_height, slot, indices, overlap,
            p.a.xy, lens_shape(p), p.a.z, optical));
    }
    return sum;
}
