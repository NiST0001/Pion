// SPDX-License-Identifier: MIT
// Finite emitter geometry and one-pixel direct-light area coverage for resolve.
// The aperture is supplied in world units by the calling raster.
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

// The source-plane radiance profile for the directly visible core.
fn lens_profile(light: UiLight, source_xy: vec2f) -> f32 {
    if (ui_light_kind(light) != 2.0 || light.shape.y <= 0.0) { return 1.0; }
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
    if (ui_light_kind(light) == 1.0) {
        let half_width = 0.5*light.shape.z;
        shape.inner = max(0.0,shape.outer-half_width);
        shape.outer += half_width;
    } else if (ui_light_kind(light) == 2.0) {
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

fn lens_clip_strip_edge(chord: vec2f, a: vec2f, b: vec2f, y: f32) -> vec2f {
    if (!(y >= min(a.y,b.y) && y <= max(a.y,b.y))) { return chord; }
    if (a.y == b.y) {
        return vec2f(min(chord.x,min(a.x,b.x)),max(chord.y,max(a.x,b.x)));
    }
    let x = mix(a.x,b.x,(y-a.y)/(b.y-a.y));
    return vec2f(min(chord.x,x),max(chord.y,x));
}

fn lens_clip_capsule_prepared(edge: vec2f, side: vec2f, r: f32, y: f32) -> vec2f {
    let cap0 = lens_clip_chord(vec2f(0.0),r,y);
    let cap1 = lens_clip_chord(edge,r,y);
    var chord = vec2f(min(cap0.x,cap1.x),max(cap0.y,cap1.y));
    // Visit the same four strip edges in the original order.
    chord = lens_clip_strip_edge(chord,side,-side,y);
    chord = lens_clip_strip_edge(chord,-side,edge-side,y);
    chord = lens_clip_strip_edge(chord,edge-side,edge+side,y);
    chord = lens_clip_strip_edge(chord,edge+side,side,y);
    return chord;
}

fn lens_clip_capsule_chord(edge: vec2f, r: f32, y: f32) -> vec2f {
    let span = length(edge);
    if (!(span > 0.0)) {
        let cap0 = lens_clip_chord(vec2f(0.0),r,y);
        let cap1 = lens_clip_chord(edge,r,y);
        return vec2f(min(cap0.x,cap1.x),max(cap0.y,cap1.y));
    }
    return lens_clip_capsule_prepared(edge,lens_light_perp(edge)*(r/span),r,y);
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
