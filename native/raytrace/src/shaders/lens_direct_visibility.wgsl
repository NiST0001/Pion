// SPDX-License-Identifier: MIT
// Direct resolve only. Clip the emitter and the foreground at the same
// subpixel locations; multiplying independent coverages would leak at
// coincident edges. Neither guide center IDs nor replay crop IDs carry this.
struct DirectPane { center: vec2f, shape: LensShape, lo: vec2f, hi: vec2f }

fn direct_pane(slab: ChatPatch, spot: vec2f, lo: vec2f, hi: vec2f, plane: f32) -> DirectPane {
    var pane: DirectPane;
    // The mounted sidebar lens is a legacy optical receiver, not a popup.
    let front = slab.center.z + slab.half.z;
    if (!chat_raised_kind(slab) || front <= plane || front >= LENS_CAMERA_Z) { return pane; }
    var shape = chat_shape(slab);
    let lip = front - shape.edge;
    if (plane > lip && shape.edge > 0.0) {
        // Invert the same L4 front face at the lamp plane. Its section is an
        // inward offset of the rounded rectangle; the independent clip stays put.
        let y = clamp((plane-lip)/shape.edge,0.0,1.0);
        let yy = y*y;
        let r2 = sqrt(max(0.0,(1.0-yy)*(1.0+yy)));
        let dx = yy*yy / ((1.0+sqrt(r2))*(1.0+r2));
        let inset = shape.edge*dx;
        shape.half_size = vec3f(shape.half_size.xy-inset,shape.half_size.z);
        shape.corner = max(0.0,shape.corner-inset);
        shape.left = -shape.half_size.x;
    }
    let center = slab.center.xy-spot;
    pane = DirectPane(center,shape,
        max(lo,max(slab.clip.xy-spot,center-shape.half_size.xy)),
        min(hi,min(slab.clip.zw-spot,center+shape.half_size.xy)));
    return pane;
}

fn direct_light_plane(light: UiLight) -> f32 {
    if (light.shape.x == 2.0 && light.shape.y < 0.0 && ui_style.appearances[0].extra.z == 1.0) {
        let index = lens_source.base.x;
        if (index < min(u.counts.x,arrayLength(&primitives))) {
            let p = primitives[index];
            if (lens_registered(p,0u)) { return lens_corner_mount_plane(light,p.a.z+p.b.z); }
        }
    }
    if (ui_is_trapezoid(light) && light.position.w > 0.0) {
        let indices = vec4u(lens_source.base.x,ui_material.indices.x,ui_style.indices.xy);
        joined = lens_join(indices,min(u.counts.x,arrayLength(&primitives)));
        return lens_topbar_plane(light);
    }
    return UI_EMITTER_PLANE_Z;
}

struct DirectSource {
    // kind: 0 regular disc/annulus/capsule; 1 convex quad; 2 rounded quad;
    // 3 affine cross, the union of two convex quads.
    kind: u32,
    regular: LensRegularArea,
    quad: array<vec2f,4>,
    other: array<vec2f,4>,
    radius: f32,
    lo: vec2f,
    hi: vec2f,
}

fn direct_source(light: UiLight, spot: vec2f) -> DirectSource {
    var s: DirectSource;
    s.lo = light.params.xy;
    s.hi = light.params.zw;
    if (light.shape.x == UI_LIGHT_FILM_BAND) {
        s.kind = 1u;
        s.quad = ui_film_vertices(light);
    } else if (ui_is_trapezoid(light)) {
        let tab = ui_trapezoid(light);
        s.kind = select(1u,2u,tab.radius > 0.0);
        s.radius = tab.radius;
        s.quad = ui_trapezoid_vertices(light);
        for (var i = 0u; i < 4u; i++) {
            if (s.kind == 2u) { s.quad[i] = ui_trapezoid_fillet(light,tab,i).center; }
            s.quad[i] += light.position.xy;
        }
    } else {
        s.regular = lens_regular_area(light,spot);
    }
    return s;
}

fn direct_quad_chord(p: array<vec2f,4>, y: f32, swap: bool) -> vec2f {
    var chord = vec2f(1.0e30,-1.0e30);
    for (var i = 0u; i < 4u; i++) {
        let a = p[i];
        let b = p[(i+1u)%4u];
        chord = lens_clip_strip_edge(chord,select(a,a.yx,swap),select(b,b.yx,swap),y);
    }
    return chord;
}

fn direct_clipped_span(span: vec2f, bounds: vec2f) -> vec2f {
    return vec2f(max(span.x,bounds.x),min(span.y,bounds.y));
}
fn direct_span_width(span: vec2f) -> f32 { return max(0.0,span.y-span.x); }

fn direct_lamp_width(lamp: vec4f, gap: vec2f) -> f32 {
    return direct_span_width(direct_clipped_span(lamp.xy,gap)) +
        direct_span_width(direct_clipped_span(lamp.zw,gap));
}

fn direct_clear_width(lamp: vec4f, gap: vec2f, spill: vec2f) -> f32 {
    if (spill.x >= spill.y) { return direct_lamp_width(lamp,gap); }
    return direct_lamp_width(lamp,vec2f(gap.x,min(gap.y,spill.x))) +
        direct_lamp_width(lamp,vec2f(max(gap.x,spill.y),gap.y));
}

// Spot-local horizontal chords, or vertical chords for split events at an X wall.
fn direct_source_row(s: DirectSource, y: f32, bounds: vec2f, swap: bool) -> vec4f {
    if (s.kind == 0u) {
        let shape = s.regular;
        let d = select(shape.d,shape.d.yx,swap);
        let edge = select(shape.edge,shape.edge.yx,swap);
        return lens_clip_intervals(edge,vec2f(shape.inner,shape.outer),d.y+y,bounds+d.x)-d.x;
    }
    var a = direct_quad_chord(s.quad,y,swap);
    if (s.kind == 2u) {
        // A filleted quad is its eroded core plus the four edge capsules.
        for (var i = 0u; i < 4u; i++) {
            let p0 = s.quad[i];
            let p1 = s.quad[(i+1u)%4u];
            let p = select(p0,p0.yx,swap);
            let b = select(p1,p1.yx,swap);
            let c = lens_clip_capsule_chord(b-p,s.radius,y-p.y)+p.x;
            a = vec2f(min(a.x,c.x),max(a.y,c.y));
        }
    }
    var b = vec2f(1.0,-1.0);
    a = direct_clipped_span(a,bounds);
    if (s.kind == 3u) {
        b = direct_clipped_span(direct_quad_chord(s.other,y,swap),bounds);
        // Keep two positive disjoint intervals, including a possible gap.
        if (b.x < a.x) { let t = a; a = b; b = t; }
        if (a.y > a.x) { b.x = max(b.x,a.y); }
    }
    return vec4f(a,b);
}

fn direct_rect(center: vec2f, a: vec2f, b: vec2f) -> array<vec2f,4> {
    return array<vec2f,4>(center-a-b,center+a-b,center+a+b,center-a+b);
}

fn direct_cross_source(center: vec2f, shape: LensCrossArea) -> DirectSource {
    var s: DirectSource;
    s.kind = 3u;
    s.lo = center-shape.ext;
    s.hi = center+shape.ext;
    s.quad = direct_rect(center,shape.a*shape.long_arm,shape.b*shape.short_arm);
    s.other = direct_rect(center,shape.a*shape.short_arm,shape.b*shape.long_arm);
    return s;
}

struct DirectFootprint { lo: vec2f, hi: vec2f, extent: f32, square: bool }

fn direct_reach(f: DirectFootprint, ordinate: f32) -> f32 {
    if (f.square) { return f.extent; }
    let d = abs(ordinate);
    return sqrt(max(0.0,(f.extent-d)*(f.extent+d)));
}

// Critical ordinates of the source inside the final footprint. For each
// source component, a positive clipped span can start or end only where an
// edge ends, an arc turns, or a source boundary meets an aperture/clip wall.
// Full cap/fillet circles add cuts without needing to classify arc sectors.
struct DirectKnots { ys: array<f32,32>, count: u32 }

fn direct_add_knot(knots: ptr<function,DirectKnots>, f: DirectFootprint, p: vec2f) {
    if (p.x >= f.lo.x && p.x <= f.hi.x && p.y > f.lo.y && p.y < f.hi.y) {
        (*knots).ys[(*knots).count] = p.y;
        (*knots).count++;
    }
}

fn direct_circle_knots(knots: ptr<function,DirectKnots>, f: DirectFootprint, c: vec2f, r: f32) {
    direct_add_knot(knots,f,c-vec2f(0.0,r));
    direct_add_knot(knots,f,c+vec2f(0.0,r));
    if (f.square) { return; }
    let a = f.extent;
    let d = length(c);
    let delta = d-r;
    if (!(d > 0.0 && abs(delta) < a && d-a > -r)) { return; }
    // Common chord of the two circles; use the factored footprint sagitta
    // as in lens_light_disk, including for a source much larger than a pixel.
    let term = select((d-a)+r,(r-a)+d,d < r);
    let h = 0.5*(a-delta)*(term/d);
    let axis = c/d;
    let mid = axis*(a-h);
    let side = lens_light_perp(axis)*sqrt(max(0.0,h*(2.0*a-h)));
    direct_add_knot(knots,f,mid-side);
    direct_add_knot(knots,f,mid+side);
}

fn direct_edge_knots(knots: ptr<function,DirectKnots>, f: DirectFootprint, a: vec2f, b: vec2f) {
    direct_add_knot(knots,f,a);
    direct_add_knot(knots,f,b);
    if (f.square) { return; }
    let edge = b-a;
    let span = length(edge);
    if (span <= 0.0) { return; }
    let axis = edge/span;
    let n = lens_light_perp(axis);
    let d = dot(a,n);
    if (abs(d) >= f.extent) { return; }
    let reach = direct_reach(f,d);
    let along = vec2f(dot(a,axis),dot(b,axis));
    for (var i = 0u; i < 2u; i++) {
        let x = select(-reach,reach,i == 1u);
        if (x >= along.x && x <= along.y) {
            direct_add_knot(knots,f,d*n+x*axis);
        }
    }
}

fn direct_source_knots(s: DirectSource, f: DirectFootprint) -> DirectKnots {
    var knots: DirectKnots;
    // Capacity: each line and circle contributes at most four rows; at
    // most eight primitives (two cross quads, or four edges + four fillets).
    if (s.kind == 0u) {
        let shape = s.regular;
        let a = -shape.d;
        direct_circle_knots(&knots,f,a,shape.outer);
        let span = length(shape.edge);
        if (span > 0.0) {
            let b = a+shape.edge;
            let n = lens_light_perp(shape.edge)*(shape.outer/span);
            direct_circle_knots(&knots,f,b,shape.outer);
            direct_edge_knots(&knots,f,a-n,b-n);
            direct_edge_knots(&knots,f,a+n,b+n);
        } else if (shape.inner > 0.0) {
            direct_circle_knots(&knots,f,a,shape.inner);
        }
    } else {
        for (var i = 0u; i < 4u; i++) {
            let j = (i+1u)%4u;
            let a = s.quad[i];
            let b = s.quad[j];
            var n = vec2f(0.0);
            if (s.kind == 2u) {
                direct_circle_knots(&knots,f,a,s.radius);
                let span = length(b-a);
                if (span > 0.0) { n = lens_light_perp(a-b)*(s.radius/span); }
            }
            direct_edge_knots(&knots,f,a+n,b+n);
            if (s.kind == 3u) { direct_edge_knots(&knots,f,s.other[i],s.other[j]); }
        }
    }
    return knots;
}

fn direct_wall_rows(s: DirectSource, f: DirectFootprint, x: f32, y: vec2f) -> vec4f {
    let reach = direct_reach(f,x);
    let bounds = direct_clipped_span(y,vec2f(-reach,reach));
    if (bounds.x >= bounds.y) { return vec4f(0.0); }
    return direct_source_row(s,x,bounds,true);
}

fn direct_next(y0: f32, y1: f32, knot: f32) -> f32 {
    return select(y1,min(y1,knot),knot > y0);
}

fn direct_next_wall(y0: f32, y1: f32, rows: vec4f) -> f32 {
    var next = y1;
    for (var i = 0u; i < 4u; i += 2u) {
        if (rows[i] < rows[i+1u]) {
            next = direct_next(y0,next,rows[i]);
            next = direct_next(y0,next,rows[i+1u]);
        }
    }
    return next;
}

fn direct_clear_scopes(lamp: vec4f, gap: vec2f, spill: array<vec2f, CHAT_SCOPE_COUNT>) -> f32 {
    if (spill[1].x >= spill[1].y) { return direct_clear_width(lamp,gap,spill[0]); }
    let left = vec2f(gap.x,min(gap.y,spill[1].x));
    let right = vec2f(max(gap.x,spill[1].y),gap.y);
    return direct_clear_width(lamp,left,spill[0]) + direct_clear_width(lamp,right,spill[0]);
}

// Conservative candidates at final target resolution. This is independent
// of the replay admission, render scale, strength of R, and material opacity.
// Only pixels reached by a live source enter the suffix search.
fn direct_candidates(lo: vec2f, hi: vec2f) -> vec2u {
    var bits = vec2u(0u);
    for (var i = chat_foreground_start(); i < min(u.viewport.z,CHAT_CAPACITY); i++) {
        let p = u.chat_patches[i];
        if (chat_raised_kind(p) && all(max(lo,max(p.clip.xy,p.center.xy-p.half.xy)) <
            min(hi,min(p.clip.zw,p.center.xy+p.half.xy)))) {
            bits[i/32u] |= 1u << (i%32u);
        }
    }
    return bits;
}

fn direct_pop(bits: ptr<function,vec2u>) -> u32 {
    let word = select(0u,1u,(*bits).y != 0u);
    let bit = firstLeadingBit((*bits)[word]);
    (*bits)[word] &= ~(1u << bit);
    return 32u*word+bit;
}

fn direct_visible_coverage(source: DirectSource, spot: vec2f, extent: f32, square: bool,
        plane: f32, candidates: vec2u, coverage: f32) -> f32 {
    if (coverage <= 0.0 || all(candidates == vec2u(0u))) { return coverage; }
    let aperture_lo = max(vec2f(-extent),source.lo-spot);
    let aperture_hi = min(vec2f(extent),source.hi-spot);
    var live = vec2u(0u);
    var scoped: array<vec2u, CHAT_SCOPE_COUNT>;
    var clips: array<ChatComposerClip, CHAT_SCOPE_COUNT>;
    var pending = candidates;
    while (any(pending != vec2u(0u))) {
        let i = direct_pop(&pending);
        let slab = u.chat_patches[i];
        let pane = direct_pane(slab,spot,aperture_lo,aperture_hi,plane);
        if (any(pane.lo >= pane.hi)) { continue; }
        let kind = lens_coverage_kind(pane.center,pane.shape,pane.lo,pane.hi);
        if (kind == 0u) { continue; }
        var partial = false;
        var hidden = false;
        for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
            if (!chat_scope_applies(slab, scope)) { continue; }
            var clip = chat_scope(scope);
            clip.center -= spot;
            let cut = chat_composer_coverage(clip,pane.lo,pane.hi);
            if (cut == 2u) { hidden = true; break; }
            if (cut == 1u) {
                partial = true;
                clips[scope] = clip;
                scoped[scope][i/32u] |= 1u << (i%32u);
            }
        }
        if (hidden) { continue; }
        if (!partial && kind == 2u && all(pane.lo == aperture_lo) && all(pane.hi == aperture_hi)) { return 0.0; }
        live[i/32u] |= 1u << (i%32u);
    }
    if (all(live == vec2u(0u))) { return coverage; }

    // Work relative to the aperture center so thin source intervals don't
    // lose precision by translating each quadrature node back to world XY.
    var s = source;
    if (s.kind != 0u) {
        for (var i = 0u; i < 4u; i++) {
            s.quad[i] -= spot;
            if (s.kind == 3u) { s.other[i] -= spot; }
        }
    }
    let f = DirectFootprint(aperture_lo,aperture_hi,extent,square);
    let knots = direct_source_knots(s,f);
    let yrange = vec2f(aperture_lo.y,aperture_hi.y);
    let left_rows = direct_wall_rows(s,f,aperture_lo.x,yrange);
    let right_rows = direct_wall_rows(s,f,aperture_hi.x,yrange);
    var scope_y: array<vec2f, CHAT_SCOPE_COUNT>;
    for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
        let clip = clips[scope];
        if (clip.live) { scope_y[scope] = lens_coverage_span(clip.center,clip.shape,aperture_lo,aperture_hi,1u); }
    }
    var y0 = aperture_lo.y;
    var total = 0.0;
    var visible = 0.0;
    while (y0 < aperture_hi.y) {
        var y1 = aperture_hi.y;
        for (var k = 0u; k < knots.count; k++) { y1 = direct_next(y0,y1,knots.ys[k]); }
        y1 = direct_next_wall(y0,y1,left_rows);
        y1 = direct_next_wall(y0,y1,right_rows);
        // Keep the same regular bands for quadrature accuracy on broad spans.
        for (var k = 1u; k < 8u; k++) {
            y1 = direct_next(y0,y1,mix(aperture_lo.y,aperture_hi.y,f32(k)*0.125));
        }
        for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
            let clip = clips[scope];
            if (!clip.live) { continue; }
            y1 = direct_next(y0,y1,scope_y[scope].x);
            y1 = direct_next(y0,y1,scope_y[scope].y);
            y1 = lens_silhouette_next_cut(clip.center,clip.shape,aperture_lo,aperture_hi,y0,y1);
            for (var i = 0u; i < 2u; i++) {
                let x = clip.center.x + select(-1.0,1.0,i == 1u)*clip.shape.half_size.x;
                if (x > aperture_lo.x && x < aperture_hi.x) {
                    let ys = lens_coverage_span(clip.center,clip.shape,vec2f(x,aperture_lo.y),vec2f(x,aperture_hi.y),1u);
                    y1 = direct_next_wall(y0,y1,direct_wall_rows(s,f,x,ys));
                }
            }
        }
        pending = live;
        while (any(pending != vec2u(0u))) {
            let i = direct_pop(&pending);
            let pane = direct_pane(u.chat_patches[i],spot,aperture_lo,aperture_hi,plane);
            for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
                if ((scoped[scope][i/32u] & (1u << (i%32u))) == 0u) { continue; }
                let clip = clips[scope];
                y1 = lens_silhouette_next_cut(clip.center,clip.shape,pane.lo,pane.hi,y0,y1);
            }
            // Restrict the endpoints to this footprint's horizontal span.
            let span = lens_coverage_span(pane.center,pane.shape,pane.lo,pane.hi,1u);
            y1 = direct_next(y0,y1,span.x);
            y1 = direct_next(y0,y1,span.y);
            if (span.x >= y1 || span.y <= y0) { continue; }
            // A narrow lamp can cross a vertical pane/clip edge strictly
            // between regular rows. Split where that edge meets the source.
            for (var i = 0u; i < 2u; i++) {
                let x = select(pane.lo.x,pane.hi.x,i == 1u);
                if (x <= aperture_lo.x || x >= aperture_hi.x) { continue; }
                let ys = lens_coverage_span(pane.center,pane.shape,vec2f(x,pane.lo.y),vec2f(x,pane.hi.y),1u);
                y1 = direct_next_wall(y0,y1,direct_wall_rows(s,f,x,ys));
            }
        }
        for (var k = 0u; k < 3u; k++) {
            let t = 0.5 + (f32(k)-1.0)*0.387298335;
            let y = mix(y0,y1,t);
            let weight = (y1-y0)*select(5.0/18.0,8.0/18.0,k == 1u);
            let reach = direct_reach(f,y);
            let bounds = direct_clipped_span(vec2f(-reach,reach),vec2f(aperture_lo.x,aperture_hi.x));
            let lamp = direct_source_row(s,y,bounds,false);
            let width = direct_span_width(lamp.xy)+direct_span_width(lamp.zw);
            if (width <= 0.0) { continue; }
            total += width*weight;
            // Sort the covered chords, then consume their union just once.
            // At a given XY any nearer popup section suffices, even if a
            // second popup overlaps it or the center belongs to another face.
            var scope_chords: array<vec2f, CHAT_SCOPE_COUNT>;
            for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
                let clip = clips[scope];
                if (clip.live && y >= scope_y[scope].x && y <= scope_y[scope].y) {
                    scope_chords[scope] = lens_coverage_span(clip.center,clip.shape,
                        vec2f(aperture_lo.x,y),vec2f(aperture_hi.x,y),0u);
                }
            }
            // Each slab contributes its original start plus, at most, a
            // tail per shared scope endpoint. Merge tails with equal starts.
            var cuts: array<vec2f, CHAT_CAPACITY>;
            var spill: array<vec2f, CHAT_SCOPE_COUNT>;
            var count = 0u;
            pending = live;
            while (any(pending != vec2u(0u))) {
                let index = direct_pop(&pending);
                let pane = direct_pane(u.chat_patches[index],spot,aperture_lo,aperture_hi,plane);
                if (y < pane.lo.y || y >= pane.hi.y) { continue; }
                let chord = lens_coverage_span(pane.center,pane.shape,
                    vec2f(pane.lo.x,y),vec2f(pane.hi.x,y),0u);
                if (chord.y <= chord.x) { continue; }
                var parts = array<vec2f, 3>(chord, vec2f(0.0), vec2f(0.0));
                for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
                    let cut = scope_chords[scope];
                    if (cut.x >= cut.y || (scoped[scope][index/32u] & (1u << (index%32u))) == 0u) { continue; }
                    for (var j = 0u; j <= scope; j++) {
                        let part = parts[j];
                        if (part.x >= part.y || cut.x >= part.y || cut.y <= part.x) { continue; }
                        parts[j].y = min(part.y, cut.x);
                        if (cut.y < part.y) { parts[scope + 1u] = vec2f(cut.y, part.y); }
                    }
                }
                for (var scope = 0u; scope < CHAT_SCOPE_COUNT; scope++) {
                    let tail = parts[scope + 1u];
                    let old = spill[scope];
                    if (tail.x < tail.y && (old.x >= old.y || tail.y > old.y)) { spill[scope] = tail; }
                }
                let head = parts[0];
                if (head.y <= head.x) { continue; }
                var i = count;
                while (i > 0u) {
                    if (cuts[i-1u].x <= head.x) { break; }
                    cuts[i] = cuts[i-1u];
                    i--;
                }
                cuts[i] = head;
                count++;
            }
            var end = aperture_lo.x;
            var clear = 0.0;
            for (var i = 0u; i < count; i++) {
                let gap = vec2f(end,cuts[i].x);
                clear += direct_clear_scopes(lamp,gap,spill);
                end = max(end,cuts[i].y);
            }
            let tail = vec2f(end,aperture_hi.x);
            clear += direct_clear_scopes(lamp,tail,spill);
            visible += min(width,clear)*weight;
        }
        y0 = y1;
    }
    // Preserve the original analytic aperture and power profile. Only the
    // fraction lost to foreground is taken from the joint area integration.
    // A live foreground plus unresolved area (e.g. collapsed f32 knots)
    // does not certify any clear source. Never fall back to full radiance.
    if (!(total > 0.0)) { return 0.0; }
    if (visible >= total) { return coverage; }
    return coverage*clamp(visible/total,0.0,1.0);
}
