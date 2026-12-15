// SPDX-License-Identifier: MIT
// Finite light geometry used by the deterministic lens.
struct UiMaterial { position: vec4f, shape: vec4f, indices: vec4u }
// shape.y is radius for discs/rings. Capsules: 0 uniform; negative = uniform
// 3000 bracket with a maximum Z rise; 2.5 and 2.75 store negated actual plane Z.
// Message strips keep the same mounted capsule but have a coloured surface.
const UI_LIGHT_MESSAGE_STRIP: f32 = 2.75;
// 1 legacy fade, (0,1) graded ratio, 2 graded to zero.
// Kinds 3 and 4 (sharp/rounded trapezoid): position.z is the bottom
// half-width, shape.y the top half-width, shape.z the half-height. +Y is top.
// position.w is the sharp lamp's stand-off or the rounded lamp's signed
// fillet radius (positive if mounted). All sizes are in world units.
// shape.w is the reciprocal logical viewport height; params is the world AABB.
const UI_LIGHT_TRAPEZOID: f32 = 3.0;
const UI_LIGHT_ROUNDED_TRAPEZOID: f32 = 4.0;
// Kind 5: the two bottom vertices are position.xy/zw; shape.yz are the top Ys.
// params is the AABB of the already clipped polygon, not extra clip planes.
const UI_LIGHT_FILM_BAND: f32 = 5.0;
struct UiLight { position: vec4f, shape: vec4f, color: vec4f, params: vec4f }

// A quarter-kind tags a bottom-edge source without consuming geometry/profile lanes.
fn ui_light_kind(light: UiLight) -> f32 { return floor(light.shape.x); }
fn ui_light_emits_toward(light: UiLight, receiver_xy: vec2f) -> bool {
    if (fract(light.shape.x) != 0.25) { return true; }
    var bottom = light.position.y-light.shape.z;
    if (ui_light_kind(light) == 2.0) {
        bottom = min(light.position.y,light.position.w)-0.5*light.shape.z;
    }
    // Logical Y decreases upward; world Y increases. The boundary has zero emission.
    return receiver_xy.y > bottom;
}
fn ui_is_trapezoid(light: UiLight) -> bool {
    return ui_light_kind(light) == UI_LIGHT_TRAPEZOID || ui_light_kind(light) == UI_LIGHT_ROUNDED_TRAPEZOID;
}

fn ui_is_graded_segment(light: UiLight) -> bool {
    return ui_light_kind(light) == 2.0 && light.shape.y > 0.0 && light.shape.y != 1.0;
}

fn ui_segment_offset(q: vec2f, edge: vec2f) -> vec2f {
    // Scale the projection to avoid squaring a very small or large edge.
    let m = max(abs(edge.x),abs(edge.y));
    if (m == 0.0) { return q; }
    let axis = edge/m;
    let projected = dot(q,axis)/dot(axis,axis);
    return q-(clamp(projected,0.0,m)*axis);
}
fn ui_trapezoid_vertices(light: UiLight) -> array<vec2f, 4> {
    let b = light.position.z;
    let t = light.shape.y;
    let h = light.shape.z;
    // Local world coordinates, CCW, starting at the lower left.
    return array(vec2f(-b,-h), vec2f(b,-h), vec2f(t,h), vec2f(-t,h));
}

struct UiTrapezoid {
    lower: vec2f, upper: vec2f, // Right-hand vertices of the eroded trapezoid.
    normal: vec2f,             // Outward unit normal of the right sloping edge.
    radius: f32,
}
fn ui_trapezoid(light: UiLight) -> UiTrapezoid {
    let b = light.position.z;
    let t = light.shape.y;
    let h = light.shape.z;
    if (ui_light_kind(light) != UI_LIGHT_ROUNDED_TRAPEZOID) {
        return UiTrapezoid(vec2f(b,-h),vec2f(t,h),vec2f(0.0),0.0);
    }
    let r = abs(light.position.w);
    let rise_run = vec2f(2.0*h,b-t);
    let n = normalize(rise_run/max(rise_run.x,rise_run.y));
    let inv_k = n.x/(1.0+n.y);
    return UiTrapezoid(vec2f(b-r/inv_k,-h+r),vec2f(t-r*inv_k,h-r),n,r);
}

struct UiTrapezoidContact {
    offset: vec2f, // From the nearest point on the filled source to the query.
    distance: f32, // Signed; negative inside.
}
fn ui_trapezoid_contact(shape: UiTrapezoid, q: vec2f) -> UiTrapezoidContact {
    // The rounded source is the Minkowski sum of the inset trapezoid and
    // a radius-r disk. Its distance is the inset polygon's distance minus r.
    let d = vec2f(abs(q.x),q.y);
    let lower = d-vec2f(min(d.x,shape.lower.x),shape.lower.y);
    let upper = d-vec2f(min(d.x,shape.upper.x),shape.upper.y);
    let side = shape.upper-shape.lower;
    let slant = ui_segment_offset(d-shape.lower,side);
    let h = select(lower,upper,dot(upper,upper) < dot(lower,lower));
    let nearest = select(h,slant,dot(slant,slant) < dot(h,h));
    let inside = d.y >= shape.lower.y && d.y <= shape.upper.y &&
        dot(d-shape.lower,vec2f(-side.y,side.x)) >= 0.0;
    let dist = length(nearest);
    let signed_dist = select(dist,-dist,inside)-shape.radius;
    if (signed_dist <= 0.0) { return UiTrapezoidContact(vec2f(0.0),signed_dist); }
    var offset = vec2f(select(-nearest.x,nearest.x,q.x >= 0.0),nearest.y);
    if (shape.radius > 0.0) { offset *= signed_dist/dist; }
    return UiTrapezoidContact(offset,signed_dist);
}

struct UiTrapezoidFillet {
    vertex: vec2f, center: vec2f, normal_in: vec2f, normal_out: vec2f, chords: u32,
}
fn ui_trapezoid_fillet(light: UiLight, shape: UiTrapezoid, i: u32) -> UiTrapezoidFillet {
    // Iterate from lower left, CCW. Reflection reverses the normal interval.
    let upper = i >= 2u;
    let left = i == 0u || i == 3u;
    let mirror = vec2f(select(1.0,-1.0,left),1.0);
    let base = vec2f(0.0,select(-1.0,1.0,upper));
    let base_first = upper == left;
    let vertex = vec2f(select(light.position.z,light.shape.y,upper),base.y*light.shape.z)*mirror;
    return UiTrapezoidFillet(vertex,select(shape.lower,shape.upper,upper)*mirror,
        select(shape.normal,base,base_first)*mirror,select(base,shape.normal,base_first)*mirror,
        select(8u,4u,upper));
}

fn ui_trapezoid_fillet_step(fillet: UiTrapezoidFillet) -> vec2f {
    // Equal-angle inscribed chords; at most pi/8 apart (top arc <= pi/2,
    // bottom arc < pi). Radial error <= r*(1-cos(pi/16)) < 0.016 logical px
    // for the selected tab. Half-angle arithmetic avoids geometry trig.
    let c = clamp(dot(fillet.normal_in,fillet.normal_out),-1.0,1.0);
    let s = fillet.normal_in.x*fillet.normal_out.y-fillet.normal_in.y*fillet.normal_out.x;
    var half_cos = sqrt(0.5*(1.0+c));
    var half_sin = sqrt(0.5*(1.0-c));
    if (c < 0.0) { half_cos = s/(2.0*half_sin); }
    else { half_sin = s/(2.0*half_cos); }
    var cos_step = sqrt(0.5*(1.0+half_cos));
    var sin_step = half_sin/(2.0*cos_step);
    if (fillet.chords == 8u) {
        cos_step = sqrt(0.5*(1.0+cos_step));
        sin_step /= 2.0*cos_step;
    }
    return vec2f(cos_step,sin_step);
}

fn ui_trapezoid_fillet_box_distance(vertex: vec2f, a: vec2f, b: vec2f) -> vec2f {
    // The removed cap lies in the triangle of the two tangencies and the
    // supporting vertex. a, b and vertex are all relative to the query.
    return max(vec2f(0.0),max(min(vertex,min(a,b)),-max(vertex,max(a,b))));
}

fn ui_film_vertices(light: UiLight) -> array<vec2f,4> {
    // CCW in world XY. Repeated vertices represent a triangular tip.
    return array(light.position.xy,light.position.zw,
        vec2f(light.position.z,light.shape.z),vec2f(light.position.x,light.shape.y));
}

struct UiFilmContact {
    offset: vec2f, // From the nearest point on the filled face to the query.
    distance: f32, // Signed distance to the boundary.
}
fn ui_film_contact(p: array<vec2f,4>, q: vec2f) -> UiFilmContact {
    var nearest = vec2f(0.0);
    var best = 3.402823e38;
    var inside = true;
    for (var i = 0u; i < 4u; i++) {
        let e = p[(i+1u)%4u]-p[i];
        if (all(e == vec2f(0.0))) { continue; }
        let d = q-p[i];
        inside = inside && e.x*d.y-e.y*d.x >= 0.0;
        let offset = ui_segment_offset(d,e);
        let d2 = dot(offset,offset);
        if (d2 < best) {
            best = d2;
            nearest = offset;
        }
    }
    let dist = sqrt(best);
    return UiFilmContact(select(nearest,vec2f(0.0),inside),select(dist,-dist,inside));
}

fn ui_light_distance(light: UiLight, xyworld: vec2f) -> f32 {
    if (ui_light_kind(light) == UI_LIGHT_FILM_BAND) {
        return ui_film_contact(ui_film_vertices(light),xyworld).distance;
    }
    let q = xyworld-light.position.xy;
    if (ui_light_kind(light) == 1.0) {
        return abs(length(q)-light.shape.y)-light.shape.z*0.5;
    }
    if (ui_light_kind(light) == 2.0) {
        return length(ui_segment_offset(q,light.position.zw-light.position.xy))-light.shape.z*0.5;
    }
    if (ui_is_trapezoid(light)) {
        return ui_trapezoid_contact(ui_trapezoid(light),q).distance;
    }
    return length(q)-light.shape.y;
}
fn ui_cross_geometry_valid(material: UiMaterial) -> bool {
    let p = material.position; let s = material.shape;
    let scale = bitcast<vec2f>(material.indices.yz);
    return all(scale > vec2f(0.0)) && all(scale < vec2f(1.0e20)) &&
        all(abs(p) < vec4f(1.0e20)) && all(abs(s) < vec4f(1.0e20)) &&
        p.w > 0.0 && s.z > 0.0 && length(s.xy) >= 1.0e-6;
}
fn ui_cross_local(d: vec2f, rot: vec2f, scale: vec2f) -> vec2f {
    let q = d/scale;
    return vec2f(dot(q,rot),dot(q,vec2f(-rot.y,rot.x)));
}
fn ui_parallelogram_edge_distance_squared(d: vec2f, a: vec2f, b: vec2f) -> f32 {
    // Vertices are ±a ±b. Evaluate all four world-space edge projections.
    let a0 = ui_segment_offset(d+a+b,2.0*a);
    let a1 = ui_segment_offset(d+a-b,2.0*a);
    let b0 = ui_segment_offset(d+a+b,2.0*b);
    let b1 = ui_segment_offset(d-a+b,2.0*b);
    return min(min(dot(a0,a0),dot(a1,a1)),min(dot(b0,b0),dot(b1,b1)));
}
fn ui_cross_distance(material: UiMaterial, receiver_xy: vec2f) -> f32 {
    let p = material.position; let s = material.shape;
    let rot = normalize(s.xy);
    let scale = bitcast<vec2f>(material.indices.yz);
    let d = receiver_xy-p.xy;
    let q = abs(ui_cross_local(d,rot,scale));
    if (all(q <= vec2f(p.w,s.z)) || all(q <= vec2f(s.z,p.w))) { return 0.0; }
    // Inverse-transforming the query handles membership only. For exterior
    // distance, project onto the actual rotated, anisotropically scaled edges.
    let a = rot*scale;
    let b = vec2f(-rot.y,rot.x)*scale;
    return sqrt(min(ui_parallelogram_edge_distance_squared(d,a*p.w,b*s.z),
                    ui_parallelogram_edge_distance_squared(d,a*s.z,b*p.w)));
}
fn ui_support_window(distance: f32, inv_height: f32) -> f32 {
    let inner = 224.0*inv_height;
    let outer = 256.0*inv_height;
    if (!(distance < outer && inner > 0.0 && outer < 1.0e30)) { return 0.0; }
    return 1.0-smoothstep(inner,outer,distance);
}
// For rail sources params is the intersection of the primitive AABB and
// GPUI's actual content mask. The stored shape/endpoints remain untrimmed.
fn ui_light_clip_planes(light: UiLight) -> vec4<bool> {
    if (ui_is_trapezoid(light) || ui_light_kind(light) == UI_LIGHT_FILM_BAND) { return vec4<bool>(false); }
    let segment = ui_light_kind(light) == 2.0;
    let end = select(light.position.xy,light.position.zw,segment);
    let radius = select(light.shape.y,0.0,segment)+0.5*light.shape.z;
    let lo = min(light.position.xy,end)-radius;
    let hi = max(light.position.xy,end)+radius;
    return vec4<bool>(light.params.xy > lo,light.params.zw < hi);
}
fn ui_regular_support(light: UiLight, receiver_xy: vec2f) -> f32 {
    if (!(light.color.w > 0.0)) { return 0.0; }
    if (ui_light_kind(light) == UI_LIGHT_ROUNDED_TRAPEZOID && length(receiver_xy-light.position.xy) <= 224.0*light.shape.w) {
        // The source center is inside; no exact contact needed on the plateau.
        return 1.0;
    }
    let clip_distance = length(max(vec2f(0.0),max(light.params.xy-receiver_xy,receiver_xy-light.params.zw)));
    return ui_support_window(max(clip_distance,ui_light_distance(light,receiver_xy)),light.shape.w);
}
fn ui_cross_support(material: UiMaterial, inv_height: f32, receiver_xy: vec2f) -> f32 {
    if (!(material.shape.w > 0.0 && all(abs(receiver_xy) < vec2f(1.0e20))) ||
        !ui_cross_geometry_valid(material)) { return 0.0; }
    return ui_support_window(ui_cross_distance(material,receiver_xy),inv_height);
}
