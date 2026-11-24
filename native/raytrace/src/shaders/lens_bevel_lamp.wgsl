// SPDX-License-Identifier: MIT
// Receiver-space integration of the foreground-lamp term only. Pixel
// intervals are clipped against the actual inset contours, before sampling.
// T, the center guide, rear reflection, and front cores have separate paths.

struct LensLampPixel {
    xy: vec2f, inv_height: f32, slot: u32, indices: vec4u, overlap: u32,
    center: vec2f, shape: LensShape, base_z: f32, optical: vec2f,
}

fn lens_lamp_top_edge(ctx: LensLampPixel) -> vec3f {
    let half_size = ctx.shape.half_size.xy * ctx.shape.scale;
    return vec3f(ctx.center.x - half_size.x, ctx.center.x + half_size.x, ctx.center.y + half_size.y);
}

// A conservative half-vector slope box for capsules that can reach this
// pixel. Used only to space quadrature nodes, never to truncate radiance.
struct LensRailRule { step: f32, min_x: f32, y: vec2f }
fn lens_rail_rule(ctx: LensLampPixel) -> LensRailRule {
    var rule: LensRailRule;
    if (ctx.slot != 0u || ctx.shape.edge <= 0.0) { return rule; }
    let half_px = 0.5 * ctx.inv_height;
    let local_y = (ctx.xy.y + half_px - ctx.center.y) / ctx.shape.scale.y;
    if (local_y <= ctx.shape.half_size.y - max(ctx.shape.corner, ctx.shape.edge)) { return rule; }
    let edge = lens_lamp_top_edge(ctx);
    var lo = vec2f(1.0e30);
    var hi = -lo;
    var lamps = lens_lamp_iter(ctx.xy);
    for (var i = lens_lamp_next(&lamps); i != 0xffffffffu; i = lens_lamp_next(&lamps)) {
        let light = ui_lights[i];
        if (lens_overhead_rail(light,edge) && lens_light_enabled(light) &&
            lens_light_aabb(light,ctx.xy,LENS_LAMP_SUPPORT_PX * light.shape.w + half_px)) {
            lo = min(lo,light.params.xy);
            hi = max(hi,light.params.zw);
        }
    }
    if (lo.y > hi.y) { return rule; }
    rule.step = ctx.shape.edge * max(0.004, 0.75 * ctx.optical.y * ctx.optical.y);
    lo -= ctx.xy + half_px;
    hi -= ctx.xy - half_px;
    let dx = vec2f(max(0.0,max(lo.x,-hi.x)),max(abs(lo.x),abs(hi.x)));
    let dy = max(vec2f(0.0),vec2f(lo.y,hi.y));
    let dz = UI_EMITTER_PLANE_Z - (ctx.base_z + ctx.shape.half_size.z);
    if (dz <= LENS_Z_EPS) {
        rule.y = vec2f(0.0,1.0e30); // A receiver crossing the lamp plane keeps the fine rule.
        return rule;
    }
    let far_z = dz + ctx.shape.edge;
    // With v=+Z the half-slope is wi.xy / (1+wi.z). Its y component
    // increases with dy, decreases with |dx| and dz (likewise for x).
    rule.y = dy / vec2f(length(vec3f(dx.y,dy.x,far_z))+far_z, length(vec3f(dx.x,dy.y,dz))+dz);
    rule.min_x = dx.x / (length(vec3f(dx.x,dy.y,far_z))+far_z);
    return rule;
}

fn lens_rail_slope(y: vec2f, half_size: f32, edge: f32) -> vec2f {
    let q = clamp(vec2f(1.0) + (y - half_size)/edge, vec2f(0.0), vec2f(1.0));
    let v = sqrt(sqrt((1.0-q)*(1.0+q)*(1.0+q*q)));
    return q*q*q / max(v*v*v,vec2f(1.0e-8));
}

fn lens_lamp_receiver(ctx: LensLampPixel, local: vec2f, mass: f32, group: u32) -> vec3f {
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
    return lens_lamp_group_radiance(vec3f(xy,z),front.normal,ctx.optical,ctx.slot,group,lens_lamp_top_edge(ctx))*mass;
}

// Positive side of an inward offset of a rounded box, at tangent coordinate t.
// Offsets beyond the corner radius have a square corner, as in lens_side.
fn lens_lamp_chord(size: vec2f, corner: f32, inset: f32, t: f32) -> f32 {
    let h = size - inset;
    if (abs(t) >= h.y) { return 0.0; }
    let r = max(0.0, corner - inset);
    let q = max(0.0, abs(t) - (h.y - r));
    return h.x - r + sqrt(max(0.0, (r - q) * (r + q)));
}

fn lens_lamp_interval(ctx: LensLampPixel, axis: u32, t: f32, span: vec2f,
        tangent_mass: f32, rail: LensRailRule) -> vec3f {
    let size = select(ctx.shape.half_size.yx, ctx.shape.half_size.xy, axis == 0u);
    let scale = select(ctx.shape.scale.yx, ctx.shape.scale.xy, axis == 0u);
    let corner = ctx.shape.corner;
    let edge = ctx.shape.edge;
    // Partition in a fixed fraction of the authored roll. Bias toward the
    // outer rim, where the L4 normal turns fastest. Even a clipped sliver
    // gets a sample weighted by its actual span; empty intervals cost no shading.
    const cuts = array<f32, 7>(0.0, 0.025, 0.065, 0.13, 0.24, 0.45, 1.0);
    var outer = lens_lamp_chord(size, corner, 0.0, t);
    var sum = vec3f(0.0);
    for (var i = 1u; i < 8u; i++) {
        if (outer <= 0.0 || span.x >= outer || span.y <= -outer) { break; }
        var inner = 0.0;
        if (i < 7u) { inner = lens_lamp_chord(size, corner, edge * cuts[i], t); }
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
            var nodes = 1u;
            if (i < 7u && rail.step > 0.0) {
                var step = rail.step;
                if (axis == 1u && lo > 0.0 && abs(t) <= size.y - max(corner,edge)) {
                    // On a straight upper roll only the normal's y slope varies.
                    // Away from every specular peak the GGX tail varies over
                    // the slope mismatch itself; keep the full interval mass.
                    let s = lens_rail_slope(vec2f(lo,hi),size.x,edge);
                    let miss = max(rail.min_x,max(rail.y.x-s.y,s.x-rail.y.y));
                    step = max(step,0.5*edge*miss);
                }
                nodes = u32(clamp(ceil(width / step), 1.0, 24.0));
            }
            // Keep film, Cross and all other lamps at their original midpoint.
            // Integrate rails *instead* at positive, equal-area strata. Each
            // stratum resolves the real face, visible owner and source ray.
            let split = nodes > 1u;
            let extra = select(0u, nodes, split);
            for (var j = 0u; j <= extra; j++) {
                var x = 0.5 * (lo + hi);
                var mass = width * tangent_mass;
                var group = select(LENS_ALL, LENS_EXCEPT_RAILS, split);
                if (j > 0u) {
                    x = lo + width * ((f32(j) - 0.5) / f32(nodes));
                    mass /= f32(nodes);
                    group = LENS_ONLY_RAILS;
                }
                let p = vec2f(x, t) * scale;
                sum += lens_lamp_receiver(ctx, select(p.yx, p, axis == 0u), mass, group);
            }
        }
        outer = inner;
    }
    return sum;
}

fn lens_lamp_shape_pixel(ctx: LensLampPixel) -> vec3f {
    let local = (ctx.xy - ctx.center) / ctx.shape.scale;
    let half_pixel = (0.5 * ctx.inv_height) / ctx.shape.scale;
    let d = abs(local) - ctx.shape.half_size.xy;
    let axis = select(1u, 0u, d.x >= d.y);
    let tangent = 1u - axis;
    let rail = lens_rail_rule(ctx);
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
            sum += lens_lamp_interval(ctx, axis, mid + delta, span, (hi - lo) * unit / f32(nodes), rail);
        }
        lo = hi;
    }
    return sum;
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
