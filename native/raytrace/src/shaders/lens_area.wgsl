// SPDX-License-Identifier: MIT
// Finite emitter geometry and one-pixel area coverage, shared by optics and
// resolve. The aperture is supplied in world units by the calling raster.
const LENS_LIGHT_PI: f32 = 3.14159265;

fn lens_light_aperture(pixel_width: f32) -> f32 {
    // Equal-area disk for a square physical pixel in the orthographic plane.
    return 0.56418958*pixel_width;
}

fn lens_light_cap(h: f32, r: f32, aperture: f32) -> f32 {
    let x = clamp(h/r,0.0,2.0);
    let k = r/aperture;
    if (x < 0.02) {
        // Small-height expansion avoids subtracting two nearly equal angles.
        return (h/aperture)*k*sqrt(x)*1.88561808*(1.0-x*(0.15+0.013392857*x))/LENS_LIGHT_PI;
    }
    let c = 1.0-x;
    let s = sqrt(x*(2.0-x));
    return (atan2(s,c)-s*c)*(k*k)/LENS_LIGHT_PI;
}

fn lens_light_disk(d: f32, r: f32, aperture: f32) -> f32 {
    if (r <= 0.0) { return 0.0; }
    if (d-r >= aperture) { return 0.0; }
    if (r-d >= aperture) { return 1.0; }
    if (aperture-d >= r || d == 0.0) {
        let k = min(r/aperture,1.0);
        return k*k;
    }
    // Common chord splits the overlap into two caps. Use factored sagittas,
    // retaining the small overlap even when a source dwarfs the aperture.
    let gap = max(0.0, min(r,aperture)+(max(r,aperture)-d));
    let src_term = select((d-r)+aperture,(aperture-r)+d,d < aperture);
    let ap_term = select((d-aperture)+r,(r-aperture)+d,d < r);
    let h_src = 0.5*gap*(src_term/d);
    let h_ap = 0.5*gap*(ap_term/d);
    return clamp(lens_light_cap(h_src,r,aperture)+lens_light_cap(h_ap,aperture,aperture),0.0,1.0);
}

fn lens_light_ring_arc(r: f32, d: f32, aperture: f32) -> f32 {
    // d/dr of the disk intersection is the length of this covered arc.
    let gap = min(r,aperture)+(max(r,aperture)-d);
    let term = select((d-r)+aperture,(aperture-r)+d,d < aperture);
    let x = clamp(0.5*(gap/r)*(term/d),0.0,2.0);
    return (r/aperture)*atan2(sqrt(x*(2.0-x)),1.0-x);
}

fn lens_light_ring(d: f32, inner: f32, outer: f32, aperture: f32) -> f32 {
    if (d-inner <= -aperture || d-outer >= aperture) { return 0.0; }
    if (d-inner >= aperture && outer-d >= aperture) { return 1.0; }
    let width = outer-inner;
    let bound = min(1.0,(width/aperture)*((outer+inner)/aperture));
    if (width >= 0.001*min(outer,aperture)) {
        return clamp(lens_light_disk(d,outer,aperture)-lens_light_disk(d,inner,aperture),0.0,bound);
    }
    // Near cancellation, evaluate the same disk difference in radial form.
    // Integrate the fully covered radii exactly and the partial arc on its
    // clipped interval; thin rings never depend on a tap hitting the stroke.
    let full = max(inner,min(outer,aperture-d));
    var area = ((full-inner)/aperture)*((full+inner)/aperture);
    let lo = max(inner,abs(aperture-d));
    let hi = min(outer,aperture+d);
    if (hi > lo && d > 0.0) {
        let mid = lo+0.5*(hi-lo);
        let step = 0.387298335*(hi-lo);
        let arc = (5.0*(lens_light_ring_arc(mid-step,d,aperture)+lens_light_ring_arc(mid+step,d,aperture))
            +8.0*lens_light_ring_arc(mid,d,aperture))/18.0;
        area += 2.0*((hi-lo)/aperture)*arc/LENS_LIGHT_PI;
    }
    return clamp(area,0.0,bound);
}

fn lens_light_perp(v: vec2f) -> vec2f { return vec2f(-v.y,v.x); }

// Green's theorem for disk/polygon intersection. In an edge-aligned frame,
// integrate the straight chord where inside the unit disk and the signed
// circular sectors for the portions outside. Scale before calling.
fn lens_light_edge(a: vec2f, b: vec2f) -> f32 {
    let edge = b-a;
    let span = length(edge);
    if (span <= 1.0e-8) { return 0.0; }
    let axis = edge/span;
    let y = dot(a,lens_light_perp(axis));
    let x0 = dot(a,axis);
    let x1 = dot(b,axis);
    let half_chord = sqrt(max(0.0,(1.0-abs(y))*(1.0+abs(y))));
    let lo = max(-half_chord,x0);
    let hi = min(half_chord,x1);
    if (hi <= lo) { return atan2(-y*(x1-x0),x0*x1+y*y); }
    var twice_area = -y*(hi-lo);
    if (lo > x0) { twice_area += atan2(-y*(lo-x0),x0*lo+y*y); }
    if (x1 > hi) { twice_area += atan2(-y*(x1-hi),hi*x1+y*y); }
    return twice_area;
}

fn lens_light_rect_coverage(d: vec2f, a: vec2f, b: vec2f, aperture: f32) -> f32 {
    if (any(abs(d) >= abs(a)+abs(b)+aperture)) { return 0.0; }
    let p0 = (-a-b-d)/aperture;
    let p1 = ( a-b-d)/aperture;
    let p2 = ( a+b-d)/aperture;
    let p3 = (-a+b-d)/aperture;
    let area = lens_light_edge(p0,p1)+lens_light_edge(p1,p2)+lens_light_edge(p2,p3)+lens_light_edge(p3,p0);
    return clamp(area/(2.0*LENS_LIGHT_PI),0.0,1.0);
}

// Mean of clamp(y,0,1) on a straight edge between these two heights.
// Integrate the ramp and saturated portion separately, without subtracting
// two large triangular areas when an edge is steep.
fn lens_film_clamped_mean(y: vec2f) -> f32 {
    let lo = min(y.x,y.y);
    let hi = max(y.x,y.y);
    if (hi <= 0.0) { return 0.0; }
    if (lo >= 1.0) { return 1.0; }
    if (lo >= 0.0 && hi <= 1.0) { return (lo+hi)*0.5; }
    let u = max(lo,0.0);
    let v = min(hi,1.0);
    return ((v-u)*(v+u)*0.5+max(hi-1.0,0.0))/(hi-lo);
}

fn lens_film_square_coverage(light: UiLight, spot: vec2f, pixel: f32) -> f32 {
    // Intersect X first; integrate the retained vertical chord exactly.
    // Both boundaries are affine over this interval, even at a tip.
    let x = light.position.xz-spot.x;
    let cut = clamp(x,vec2f(-0.5*pixel),vec2f(0.5*pixel));
    if (cut.y <= cut.x) { return 0.0; }
    let t = (cut-x.x)/(x.y-x.x);
    let bottom = (light.position.yw-spot.y)/pixel+0.5;
    let top = (light.shape.yz-spot.y)/pixel+0.5;
    let lo = mix(vec2f(bottom.x),vec2f(bottom.y),t);
    let hi = mix(vec2f(top.x),vec2f(top.y),t);
    return clamp(((cut.y-cut.x)/pixel)*(lens_film_clamped_mean(hi)-lens_film_clamped_mean(lo)),0.0,1.0);
}

fn lens_film_delta_coverage(p: array<vec2f,4>, spot: vec2f, dist: f32, aperture: f32) -> f32 {
    if (dist >= aperture) { return 0.0; }
    if (dist <= -aperture) { return 1.0; }
    let a = (p[0]-spot)/aperture;
    let b = (p[1]-spot)/aperture;
    let c = (p[2]-spot)/aperture;
    let d = (p[3]-spot)/aperture;
    return clamp((lens_light_edge(a,b)+lens_light_edge(b,c)+lens_light_edge(c,d)+lens_light_edge(d,a)) /
        (2.0*LENS_LIGHT_PI),0.0,1.0);
}

fn lens_trapezoid_coverage(light: UiLight, shape: UiTrapezoid, d: vec2f, dist: f32, aperture: f32) -> f32 {
    if (dist >= aperture) { return 0.0; }
    if (dist <= -aperture) { return 1.0; }
    let p = ui_trapezoid_vertices(light);
    let p0 = (p[0]-d)/aperture;
    let p1 = (p[1]-d)/aperture;
    let p2 = (p[2]-d)/aperture;
    let p3 = (p[3]-d)/aperture;
    var area = lens_light_edge(p0,p1)+lens_light_edge(p1,p2)+lens_light_edge(p2,p3)+lens_light_edge(p3,p0);
    if (shape.radius > 0.0) {
        // Each rounded corner replaces a small part of the sharp polygon.
        // Along the long edges no cut can overlap the aperture, so retain
        // the four-edge integration above without traversing any arc chords.
        let r = shape.radius/aperture;
        for (var i = 0u; i < 4u; i++) {
            var fillet = ui_trapezoid_fillet(light,shape,i);
            fillet.vertex = (fillet.vertex-d)/aperture;
            let center = (fillet.center-d)/aperture;
            let a = center+r*fillet.normal_in;
            let b = center+r*fillet.normal_out;
            let gap = ui_trapezoid_fillet_box_distance(fillet.vertex,a,b);
            if (dot(gap,gap) >= 1.0) { continue; }
            let step = ui_trapezoid_fillet_step(fillet);
            var normal = fillet.normal_in;
            var prev = a;
            area += lens_light_edge(b,fillet.vertex)+lens_light_edge(fillet.vertex,a);
            for (var j = 1u; j <= fillet.chords; j++) {
                normal = step.x*normal+step.y*lens_light_perp(normal);
                let next = select(center+r*normal,b,j == fillet.chords);
                area += lens_light_edge(prev,next);
                prev = next;
            }
        }
    }
    return clamp(area/(2.0*LENS_LIGHT_PI),0.0,1.0);
}

fn lens_light_capsule(d: vec2f, edge: vec2f, radial: vec2f, r: f32, aperture: f32) -> f32 {
    let dist = length(radial);
    if (dist-r >= aperture || r <= 0.0) { return 0.0; }
    // The 12-segment semicircles below retain at least cos(pi/24) of r.
    if (0.99144486*r-dist >= aperture) { return 1.0; }
    let span = length(edge);
    if (span <= 1.0e-10) { return lens_light_disk(length(d),r,aperture); }
    let axis = edge/span;
    let along = dot(d,axis);
    // Exact away from the joins: either a circular cap or the straight strip.
    if (along <= -aperture) { return lens_light_disk(length(d),r,aperture); }
    if (along-span >= aperture) { return lens_light_disk(length(d-edge),r,aperture); }
    if (r-dist >= aperture && along >= aperture && span-along >= aperture) { return 1.0; }
    let side = lens_light_perp(axis);
    let lo = -r-dot(d,side);
    let hi =  r-dot(d,side);
    if (along >= aperture && span-along >= aperture) {
        return clamp(1.0-lens_light_cap(aperture-hi,aperture,aperture)
                         -lens_light_cap(aperture+lo,aperture,aperture),0.0,1.0);
    }
    // Integrate an inscribed polygon only near the joins (cap radial error
    // below 0.9%). Blend toward the exact disks to avoid a branch seam.
    let side_r = side*r;
    let axis_r = axis*r;
    var area = lens_light_edge((-side_r-d)/aperture,(edge-side_r-d)/aperture)
             + lens_light_edge((edge+side_r-d)/aperture,(side_r-d)/aperture);
    var p = -side_r;
    var angle = vec2f(1.0,0.0);
    // Rotate by pi/12 per edge; share the vertices between both end caps.
    for (var i = 1u; i <= 12u; i++) {
        angle = 0.965925826*angle+0.258819045*lens_light_perp(angle);
        let q = select(angle.y*axis_r-angle.x*side_r,side_r,i == 12u);
        area += lens_light_edge((edge+p-d)/aperture,(edge+q-d)/aperture)
              + lens_light_edge((-p-d)/aperture,(-q-d)/aperture);
        p = q;
    }
    let polygon = clamp(area/(2.0*LENS_LIGHT_PI),0.0,1.0);
    // Near a join the clamp to the end disk is approached continuously.
    if (along < 0.0) {
        return mix(polygon,lens_light_disk(length(d),r,aperture),smoothstep(0.0,aperture,-along));
    }
    if (along > span) {
        return mix(polygon,lens_light_disk(length(d-edge),r,aperture),smoothstep(0.0,aperture,along-span));
    }
    return polygon;
}

fn lens_light_count() -> u32 {
    // This is the stable slot span, including unpowered entries.
    return min(ui_material.indices.w,arrayLength(&ui_lights));
}

fn lens_light_enabled(light: UiLight) -> bool {
    return light.color.w > 0.0 && any(light.color.rgb > vec3f(0.0));
}

fn lens_light_rgb(light: UiLight) -> vec3f {
    return min(light.color.rgb*min(light.color.w,1.0e4),vec3f(1.0e4));
}

fn lens_light_aabb(light: UiLight, p: vec2f, margin: f32) -> bool {
    return all(p >= light.params.xy-margin) && all(p <= light.params.zw+margin);
}

fn lens_graded_profile(light: UiLight, t: f32) -> f32 {
    let low = select(light.shape.y,0.0,light.shape.y == 2.0);
    return low+(1.0-low)*smoothstep(0.0,1.0,1.0-t);
}

// One source-plane radiance profile for both front cores and reflections.
fn lens_profile(light: UiLight, source_xy: vec2f) -> f32 {
    if (light.shape.x != 2.0 || light.shape.y == 0.0) { return 1.0; }
    let edge = light.position.zw-light.position.xy;
    let span = max(abs(edge.x),abs(edge.y));
    if (!(span > 0.0)) { return 0.0; }
    let axis = edge/span;
    let t = (dot(source_xy-light.position.xy,axis)/dot(axis,axis))/span;
    if (light.shape.y == 1.0) {
        // ID250: full at the attached end, smooth over the last 60%.
        return 1.0-smoothstep(0.4,1.0,t);
    }
    return lens_graded_profile(light,t);
}

struct LensRegularArea {
    d: vec2f, edge: vec2f, radial: vec2f, r: f32, inner: f32, outer: f32,
    // Distances to any bounds that actually cut the underlying shape.
    clip: vec4f,
}

fn lens_regular_area(light: UiLight, spot: vec2f) -> LensRegularArea {
    let d = spot-light.position.xy;
    let clip = select(vec4f(1.0e30),vec4f(spot-light.params.xy,light.params.zw-spot),ui_light_clip_planes(light));
    var shape = LensRegularArea(d,vec2f(0.0),d,0.0,0.0,light.shape.y,clip);
    if (light.shape.x == 1.0) {
        let half_width = 0.5*light.shape.z;
        shape.inner = max(0.0,shape.outer-half_width);
        shape.outer += half_width;
    } else if (light.shape.x == 2.0) {
        shape.edge = light.position.zw-light.position.xy;
        shape.radial = ui_segment_offset(d,shape.edge);
        shape.outer = 0.5*light.shape.z;
    }
    shape.r = length(shape.radial);
    return shape;
}

fn lens_regular_coverage(kind: f32, shape: LensRegularArea, aperture: f32) -> f32 {
    // GPUI applies the content mask at the pixel center. Do the same for
    // the lamp core, without moving the source or rounding a new endpoint.
    if (any(shape.clip < vec4f(0.0))) { return 0.0; }
    if (kind == 1.0) { return lens_light_ring(shape.r,shape.inner,shape.outer,aperture); }
    if (kind == 2.0) { return lens_light_capsule(shape.d,shape.edge,shape.radial,shape.outer,aperture); }
    return lens_light_disk(shape.r,shape.outer,aperture);
}

// Horizontal chords for source-plane clipping. Swap XY to get vertical chords.
fn lens_clip_chord(center: vec2f, radius: f32, y: f32) -> vec2f {
    let dy = abs(y-center.y);
    if (dy > radius) { return vec2f(1.0e30,-1.0e30); }
    let dx = sqrt((radius-dy)*(radius+dy));
    return center.x+vec2f(-dx,dx);
}

fn lens_clip_capsule_chord(edge: vec2f, r: f32, y: f32) -> vec2f {
    let cap0 = lens_clip_chord(vec2f(0.0),r,y);
    let cap1 = lens_clip_chord(edge,r,y);
    var lo = min(cap0.x,cap1.x);
    var hi = max(cap0.y,cap1.y);
    // Intersect the rectangular portion with this scanline. The capsule is
    // convex, so its two caps and this strip give one contiguous interval.
    let span = length(edge);
    if (span > 0.0) {
        let side = lens_light_perp(edge)*(r/span);
        let p = array<vec2f,4>(side,-side,edge-side,edge+side);
        for (var i = 0u; i < 4u; i++) {
            let a = p[i];
            let b = p[(i+1u)%4u];
            if (y >= min(a.y,b.y) && y <= max(a.y,b.y)) {
                if (a.y == b.y) {
                    lo = min(lo,min(a.x,b.x));
                    hi = max(hi,max(a.x,b.x));
                } else {
                    let x = mix(a.x,b.x,(y-a.y)/(b.y-a.y));
                    lo = min(lo,x);
                    hi = max(hi,x);
                }
            }
        }
    }
    return vec2f(lo,hi);
}

// Two positive intervals for an annulus, one for a disc/capsule. Avoid
// subtracting the nearly equal flux of two discs for a thin clipped ring.
fn lens_clip_intervals(edge: vec2f, radii: vec2f, y: f32, x: vec2f) -> vec4f {
    var outer = lens_clip_chord(vec2f(0.0),radii.y,y);
    if (any(edge != vec2f(0.0))) { outer = lens_clip_capsule_chord(edge,radii.y,y); }
    let lo = max(x.x,outer.x);
    let hi = min(x.y,outer.y);
    if (radii.x > 0.0 && abs(y) < radii.x) {
        let hole = lens_clip_chord(vec2f(0.0),radii.x,y);
        return vec4f(lo,min(hi,hole.x),max(lo,hole.y),hi);
    }
    return vec4f(lo,hi,1.0,-1.0);
}

fn lens_clip_pick(best: vec3f, d: vec2f, point: vec2f) -> vec3f {
    let delta = point-d;
    let d2 = dot(delta,delta);
    return select(best,vec3f(point,d2),d2 < best.z);
}

// The unconstrained projection and the projections onto the retained
// intervals of the clip edges exhaust the nearest-point candidates. If the
// query is in the annulus hole, the inner arc is the radial candidate.
// Coordinates are source-local; z is squared distance (sentinel on a miss).
fn lens_clip_contact(shape: LensRegularArea, bounds: vec4f) -> vec3f {
    let d = shape.d;
    var best = vec3f(0.0,0.0,1.0e30);
    if (any(bounds.xy >= bounds.zw)) { return best; }
    var radial_axis = vec2f(1.0,0.0);
    if (shape.r > 0.0) { radial_axis = shape.radial/shape.r; }
    var point = d;
    if (shape.r < shape.inner || shape.r > shape.outer) {
        point = (d-shape.radial)+radial_axis*clamp(shape.r,shape.inner,shape.outer);
    }
    if (all(point >= bounds.xy) && all(point <= bounds.zw)) {
        return lens_clip_pick(best,d,point);
    }
    for (var axis = 0u; axis < 2u; axis++) {
        let swap = axis == 1u;
        let b = select(bounds,bounds.yxwz,swap);
        let q = select(d,d.yx,swap);
        let edge = select(shape.edge,shape.edge.yx,swap);
        for (var side = 0u; side < 2u; side++) {
            let y = b[1u+2u*side];
            let row = lens_clip_intervals(edge,vec2f(shape.inner,shape.outer),y,b.xz);
            for (var i = 0u; i < 4u; i += 2u) {
                if (row[i] > row[i+1u]) { continue; }
                let hit = vec2f(clamp(q.x,row[i],row[i+1u]),y);
                best = lens_clip_pick(best,d,select(hit,hit.yx,swap));
            }
        }
    }
    return best;
}

fn lens_clip_ggx_chord(chord: vec2f, spot_x: f32, h: f32) -> f32 {
    if (chord.y <= chord.x) { return 0.0; }
    // Integral of cos² between the two atan slopes. Measure the angle span
    // directly, and use its small-span expansion on a distant thin stroke.
    let x = (chord-spot_x)/h;
    let s = (chord.y-chord.x)/h;
    let span = atan2(s,1.0+x.x*x.y);
    if (span >= 0.1 || x.x*x.y <= 0.0) {
        let angles = atan(x);
        return (span+cos(angles.x+angles.y)*sin(span))/LENS_LIGHT_PI;
    }
    let complement = atan2(1.0,abs(x.x))+atan2(1.0,abs(x.y));
    let c = sin(0.5*complement);
    let residual = span*span*span*(1.0/6.0-span*span/120.0);
    return (residual+2.0*c*c*sin(span))/LENS_LIGHT_PI;
}

// Same cos² primitive as lens_clip_ggx_chord, with the endpoint angles
// eliminated. Let p = x0*x1, s = x1-x0 and q = hypot(1+p,s). Then
// sin(span) = s/q and cos(theta0+theta1) = (1-p)/q. When p >= 0,
// rationalize q+1-p = 2+s²/(q+1+p) to preserve a very distant tail.
fn lens_graded_ggx_chord(x: vec2f, s: f32) -> f32 {
    let p = x.x*x.y;
    let c = 1.0+p;
    let q = length(vec2f(c,s));
    let v = s/q;
    let theta = atan2(s,c);
    if (p <= 0.0) {
        return (theta+((1.0-p)/q)*v)/LENS_LIGHT_PI;
    }
    let t2 = theta*theta;
    // theta - sin(theta) has severe cancellation near zero. Two terms
    // suffice below 0.1 rad (relative error < 3e-7 in the residual).
    let residual = select(theta-v,theta*t2*(1.0/6.0-t2/120.0),theta < 0.1);
    return (residual+(2.0/q+v*(s/(q+c)))*v)/LENS_LIGHT_PI;
}

// (Cosine-map node, full weight) at (i+1/2)*pi/6, i=0..5.
const LENS_GRADED_TAPS = array<vec2f,6>(
    vec2f(0.0170370869,0.0338793337793), vec2f(0.1464466094,0.0925600612116),
    vec2f(0.3705904774,0.126439394991), vec2f(0.6294095226,0.126439394991),
    vec2f(0.8535533906,0.0925600612116), vec2f(0.9829629131,0.0338793337793),
);

// Only source geometry is reusable between receiver quadrature nodes.
struct LensGradedSource {
    along: vec2f, side: vec2f, cuts: array<f32,12>,
    span: f32, y0: f32, end: f32, count: u32,
    inv_side: vec2f, clip_bound_x: vec2f, clip_bound_y: vec2f,
    inv_span: f32, flags: u32,
}

fn lens_graded_source(light: UiLight, edge: vec2f, r: f32, bounds: vec4f, clipped: bool) -> LensGradedSource {
    let span = length(edge);
    var along = vec2f(0.0);
    if (span > 0.0) { along = edge/span; }
    let side = lens_light_perp(along);
    var cuts: array<f32,12>;
    cuts[0] = 0.0;
    cuts[1] = span;
    var count = 2u;
    var y0 = -r;
    var end = span+r;
    if (clipped) {
        // Band endpoints include every crossing with a crop face and every
        // retained crop corner. A short visible tip gets its own integration
        // interval even when the GGX peak is in the hidden part of the lamp.
        y0 = max(y0,dot(select(bounds.zw,bounds.xy,along >= vec2f(0.0)),along));
        end = min(end,dot(select(bounds.xy,bounds.zw,along >= vec2f(0.0)),along));
        let planes = ui_light_clip_planes(light);
        for (var face = 0u; face < 4u; face++) {
            if (!planes[face]) { continue; }
            let swap = face % 2u == 0u;
            let b = select(bounds,bounds.yxwz,swap);
            let e = select(edge,edge.yx,swap);
            let v = select(along,along.yx,swap);
            let fixed = bounds[face];
            let chord = lens_clip_capsule_chord(e,r,fixed);
            let lo = max(chord.x,b.x);
            let hi = min(chord.y,b.z);
            if (lo > hi) { continue; }
            cuts[count] = dot(vec2f(lo,fixed),v);
            cuts[count+1u] = dot(vec2f(hi,fixed),v);
            count += 2u;
        }
    }
    // Sort source-only endpoints with the same f32 ordering used by band scans.
    for (var i = 1u; i < count; i++) {
        let value = cuts[i];
        var j = i;
        while (j > 0u) {
            if (!(cuts[j-1u] > value)) { break; }
            cuts[j] = cuts[j-1u];
            j--;
        }
        cuts[j] = value;
    }
    var unique = 1u;
    for (var i = 1u; i < count; i++) {
        if (cuts[i] > cuts[unique-1u]) {
            cuts[unique] = cuts[i];
            unique++;
        }
    }
    let fast_side = abs(side) >= vec2f(1.0e-19);
    let flags = select(0u,1u,clipped && side.x != 0.0) |
        select(0u,2u,clipped && side.y != 0.0) |
        select(0u,4u,fast_side.x) | select(0u,8u,fast_side.y);
    return LensGradedSource(along,side,cuts,span,y0,end,unique,
        1.0/select(vec2f(1.0),side,fast_side),
        select(bounds.xz,bounds.zx,side.x < 0.0),
        select(bounds.yw,bounds.wy,side.y < 0.0),1.0/span,flags);
}

// Scan perpendicular to the graded capsule axis. Each retained chord has
// constant emission, so only the axial direction needs profile quadrature.
fn lens_graded_ggx(light: UiLight, shape: LensRegularArea, bounds: vec4f, a: f32,
                   contact: vec3f, axis: vec2f, stretch: f32) -> f32 {
    let clipped = any(shape.clip < vec4f(1.0e30));
    let src = lens_graded_source(light,shape.edge,shape.outer,bounds,clipped);
    return lens_graded_ggx_source(light,shape,bounds,a,contact,axis,stretch,src,clipped);
}

fn lens_graded_ggx_source(light: UiLight, shape: LensRegularArea, bounds: vec4f, a: f32,
                   contact: vec3f, axis: vec2f, stretch: f32, src: LensGradedSource, clipped: bool) -> f32 {
    let span = src.span;
    if (!(span > 0.0 && a > 0.0)) { return 0.0; }
    let along = src.along;
    let side = src.side;
    let r = shape.outer;
    let d = vec2f(dot(shape.d,side),dot(shape.d,along));
    let contact_cut = dot(contact.xy,along);
    let count = src.count;
    var cursor = 0u;
    var y0 = src.y0;
    let end = src.end;
    // Clip rows in capsule coordinates. Keep the subtraction before
    // applying the reciprocal, so a nearly parallel crop keeps its sliver.
    // Exactly parallel faces already constrain y0/end above.
    let clip_x = (src.flags & 1u) != 0u;
    let clip_y = (src.flags & 2u) != 0u;
    let fast_side = vec2<bool>((src.flags & 4u) != 0u,(src.flags & 8u) != 0u);
    let inv_side = src.inv_side;
    let clip_bound_x = src.clip_bound_x;
    let clip_bound_y = src.clip_bound_y;
    let local_axis = vec2f(dot(axis,side),dot(axis,along));
    let k = stretch*stretch-1.0;
    let sx = sqrt(max(stretch*stretch,1.0+k*local_axis.x*local_axis.x));
    let shift = (k*local_axis.x*local_axis.y)/(sx*sx);
    let sy = stretch/sx;
    let h = length(vec2f(a,stretch*sqrt(contact.z)))/sy;
    let h2 = h*h;
    let a2 = a*a;
    let axial_scale = sy*a2/h;
    let sy2 = sy*sy;
    let inv_span = src.inv_span;
    var sum = 0.0;
    // At most 13 bands × 6 positive taps; unclipped uses at most five bands.
    for (var band = 0u; band <= count+2u && y0 < end; band++) {
        var y1 = end;
        while (cursor < count) {
            if (src.cuts[cursor] > y0) {
                y1 = min(y1,src.cuts[cursor]);
                break;
            }
            cursor++;
        }
        if (d.y > y0) { y1 = min(y1,d.y); }
        if (contact_cut > y0) { y1 = min(y1,contact_cut); }
        if (y0 >= span && light.shape.y == 2.0) { break; } // Zero-emission end cap.
        let dy0 = y0-d.y;
        let dy1 = y1-d.y;
        let theta0 = atan2(dy0,h);
        let angle_span = atan2(h*(y1-y0),h2+dy0*dy1);
        let strip = y0 >= 0.0 && y1 <= span;
        let scale = axial_scale*angle_span;
        for (var i = 0u; i < 6u; i++) {
            let tap = LENS_GRADED_TAPS[i];
            let dy = clamp(h*tan(theta0+tap.x*angle_span),dy0,dy1);
            let y = clamp(d.y+dy,y0,y1);
            let emission = lens_graded_profile(light,y*inv_span);
            if (!(emission > 0.0)) { continue; }
            var half_width = r;
            if (!strip) {
                let cap = abs(y-clamp(y,0.0,span));
                half_width = sqrt(max(0.0,(r-cap)*(r+cap)));
            }
            var row = vec2f(-half_width,half_width);
            if (clip_x) {
                let b = clip_bound_x-y*along.x;
                var extent = b*inv_side.x;
                if (!fast_side.x) { extent = b/side.x; }
                row = vec2f(max(row.x,extent.x),min(row.y,extent.y));
            }
            if (clip_y) {
                let b = clip_bound_y-y*along.y;
                var extent = b*inv_side.y;
                if (!fast_side.y) { extent = b/side.y; }
                row = vec2f(max(row.x,extent.x),min(row.y,extent.y));
            }
            if (row.x >= row.y) { continue; }
            let dy2 = dy*dy;
            let row_metric = a2+sy2*dy2;
            let inv_row_h = inverseSqrt(row_metric);
            let x = d.x-shift*dy;
            let norm = sx*inv_row_h;
            let mass = lens_graded_ggx_chord((row-x)*norm,(row.y-row.x)*norm);
            sum += tap.y*scale*((h2+dy2)/row_metric)*inv_row_h*mass*emission;
        }
        y0 = y1;
    }
    return clamp(sum,0.0,1.0);
}

fn lens_clipped_ggx(light: UiLight, shape: LensRegularArea, bounds: vec4f, a: f32, contact: vec3f) -> f32 {
    return lens_ellipse_ggx(light,shape,bounds,a,contact,vec2f(1.0,0.0),1.0);
}

fn lens_ellipse_ggx(light: UiLight, shape: LensRegularArea, bounds: vec4f, a: f32,
                    contact: vec3f, axis: vec2f, stretch: f32) -> f32 {
    if (contact.z >= 1.0e30 || !(a > 0.0)) { return 0.0; }
    let segment = light.shape.x == 2.0;
    let edge = shape.edge;
    let radii = vec2f(shape.inner,shape.outer);
    // Partition at clip intersections and radial/cap extrema. In particular
    // a tiny visible cap or annulus tip has its own interval and gets sampled.
    var cuts: array<f32,14>;
    cuts[0] = contact.y;
    cuts[1] = shape.d.y;
    var count = 2u;
    if (segment) {
        // Capsule: the strip/cap joins and crossings of the vertical crop.
        // The two outer cap extrema are already in the packed AABB.
        let side = lens_light_perp(edge)*(shape.outer/max(length(edge),1.0e-20));
        let left = lens_clip_capsule_chord(edge.yx,shape.outer,bounds.x);
        let right = lens_clip_capsule_chord(edge.yx,shape.outer,bounds.z);
        cuts[2] = side.y;
        cuts[3] = -side.y;
        cuts[4] = edge.y+side.y;
        cuts[5] = edge.y-side.y;
        cuts[6] = left.x;
        cuts[7] = left.y;
        cuts[8] = right.x;
        cuts[9] = right.y;
        count = 10u;
    } else {
        for (var i = 0u; i < 2u; i++) {
            let r = radii[i];
            if (!(r > 0.0)) { continue; }
            cuts[count] = -r;
            cuts[count+1u] = r;
            count += 2u;
            for (var side = 0u; side < 2u; side++) {
                let chord = lens_clip_chord(vec2f(0.0),r,bounds[2u*side]);
                cuts[count] = chord.x;
                cuts[count+1u] = chord.y;
                count += 2u;
            }
        }
    }
    // Complete the metric's square in X: |M d|² = (sx*dx+shear*dy)²+(sy*dy)².
    // A horizontal source chord stays a horizontal chord. Its GGX mass
    // remains analytic, even when the clipped emitter is subpixel-thin.
    let k = stretch*stretch-1.0;
    let sx = sqrt(max(stretch*stretch,1.0+k*axis.x*axis.x));
    let shear = k*axis.x*axis.y/sx;
    let sy = stretch/sx;
    let h = length(vec2f(a,stretch*sqrt(contact.z)))/sy;
    var y0 = bounds.y;
    var sum = 0.0;
    for (var band = 0u; band <= count && y0 < bounds.w; band++) {
        var y1 = bounds.w;
        for (var i = 0u; i < count; i++) {
            if (cuts[i] > y0) { y1 = min(y1,cuts[i]); }
        }
        // Transform by the projected lobe width even for a very narrow peak.
        // The cosine map clusters nodes near both ends of each angular band
        // to resolve the square-root variation at a circle tangent.
        let dy0 = y0-shape.d.y;
        let dy1 = y1-shape.d.y;
        let theta0 = atan2(dy0,h);
        let span = atan2(h*(y1-y0),h*h+dy0*dy1);
        for (var i = 0u; i < 12u; i++) {
            let angle = LENS_LIGHT_PI*(f32(i)+0.5)/12.0;
            let theta = theta0+(0.5-0.5*cos(angle))*span;
            let dy = clamp(h*tan(theta),dy0,dy1);
            let y = clamp(shape.d.y+dy,y0,y1);
            let row = lens_clip_intervals(edge,radii,y,bounds.xz);
            if (row.x >= row.y && row.z >= row.w) { continue; }
            let row_h = length(vec2f(a,sy*dy));
            let x = shape.d.x-(shear/sx)*dy;
            var mass = lens_clip_ggx_chord(sx*(row.xy-x),0.0,row_h)+lens_clip_ggx_chord(sx*(row.zw-x),0.0,row_h);
            if (segment && light.shape.y == 1.0 && row.x < row.y) {
                // Exact across a row for a vertical rail; use the nearest X
                // in the metric for the oblique capsule's emission profile.
                mass *= lens_profile(light,light.position.xy+vec2f(clamp(x,row.x,row.y),y));
            }
            // dy/dtheta = (h²+dy²)/h, applied to sy*a²/(2*row_h³).
            let metric = length(vec2f(h,dy))/row_h;
            sum += (LENS_LIGHT_PI/48.0)*sin(angle)*span*(a/row_h)*(a/row_h)*(sy*row_h/h)*metric*metric*mass;
        }
        y0 = y1;
    }
    return clamp(sum,0.0,1.0);
}

struct LensCrossArea {
    a: vec2f, b: vec2f, rot: vec2f, scale: vec2f, ext: vec2f,
    det: f32, short_arm: f32, long_arm: f32,
}

fn lens_cross_rgb(material: UiMaterial) -> vec3f {
    if (!(material.shape.w > 0.0) || !ui_cross_geometry_valid(material)) { return vec3f(0.0); }
    return max(ui_style.emission_color.rgb,vec3f(0.0))*min(material.shape.w,1.0e4);
}

fn lens_cross_area(material: UiMaterial) -> LensCrossArea {
    let scale = bitcast<vec2f>(material.indices.yz);
    let rot = normalize(material.shape.xy);
    let a = rot*scale;
    let b = lens_light_perp(rot)*scale;
    let short_arm = min(material.position.w,material.shape.z);
    let long_arm = max(material.position.w,material.shape.z);
    let ext = max(abs(a)*long_arm+abs(b)*short_arm,abs(a)*short_arm+abs(b)*long_arm);
    return LensCrossArea(a,b,rot,scale,ext,scale.x*scale.y,short_arm,long_arm);
}

fn lens_cross_coverage(shape: LensCrossArea, d: vec2f, q: vec2f, aperture: f32) -> f32 {
    let h = vec2f(shape.long_arm,shape.short_arm)-q;
    let v = vec2f(shape.short_arm,shape.long_arm)-q;
    // Perpendicular distances to the parallel edge pairs of each arm.
    let metric = shape.det/vec2f(length(shape.b),length(shape.a));
    if (all(h*metric >= vec2f(aperture)) || all(v*metric >= vec2f(aperture))) { return 1.0; }
    let a_short = shape.a*shape.short_arm;
    let b_short = shape.b*shape.short_arm;
    let a_long = shape.a*shape.long_arm;
    let b_long = shape.b*shape.long_arm;
    let hit_h = all(h*metric > vec2f(-aperture));
    let hit_v = all(v*metric > vec2f(-aperture));
    if (!hit_h && !hit_v) { return 0.0; }
    if (!hit_h) { return lens_light_rect_coverage(d,a_short,b_long,aperture); }
    let u0 = lens_light_rect_coverage(d,a_long,b_short,aperture);
    if (!hit_v || shape.long_arm == shape.short_arm) { return u0; }
    let u1 = lens_light_rect_coverage(d,a_short,b_long,aperture);
    let overlap = lens_light_rect_coverage(d,a_short,b_short,aperture);
    return clamp(u0+u1-overlap,0.0,1.0);
}
