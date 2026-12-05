// SPDX-License-Identifier: MIT
// Reflected finite UI lamps; requires lens_area.wgsl, LENS_REFLECTION_QUALITY,
// the viewport uniform u and lens_blocked(origin: vec3f, end: vec3f, skip: u32).

// The projected TR/GGX density is a²/(pi*(r²+a²)²), of unit mass on the plane.
// The disk integral is (1+u/q)/2 with u=R²-d²-a², q²=u²+4*a²*R².
fn lens_ggx_disk(d: f32, r: f32, a: f32) -> f32 {
    if (!(r > 0.0)) { return 0.0; }
    let u_disk = (r-d)*(r+d)-a*a;
    let v_disk = 2.0*a*r;
    let q = length(vec2f(u_disk,v_disk));
    let c = u_disk/q;
    if (c >= 0.0) { return 0.5*(1.0+c); }
    // Rationalize against cancellation for a small or distant disk.
    let s = v_disk/q;
    return 0.5*s*s/(1.0-c);
}

fn lens_ggx_ring(d: f32, radius: f32, width: f32, a: f32) -> f32 {
    let h = 0.5*width;
    if (!(h > 0.0)) { return 0.0; }
    if (h >= radius) { return lens_ggx_disk(d,radius+h,a); }
    let lo = radius-h;
    let hi = radius+h;
    let a2 = a*a;
    let base = (radius-d)*(radius+d)-a2;
    let u0 = base-h*(2.0*radius-h);
    let u1 = base+h*(2.0*radius+h);
    let q0 = length(vec2f(u0,2.0*a*lo));
    let q1 = length(vec2f(u1,2.0*a*hi));
    let c0 = u0/q0;
    let c1 = u1/q1;
    if (u0 <= 0.0 && u1 >= 0.0) { return clamp(0.5*(c1-c0),0.0,1.0); }
    // Outer disk minus inner. Rationalize c1-c0 when the signs match.
    // hi²-lo² = 2*radius*width even if the endpoints round together.
    let delta = 2.0*radius*width;
    let term = lo*lo*c1+(d*d+a2)*(u0/q1);
    return clamp(2.0*(a/q0)*(a/q1)*(delta/q0)*term/(c1+c0),0.0,1.0);
}

// Flux of p/(2*pi*(dot(p,p)+a²)) through a CCW polygon's edge.
// In the edge frame the outward numerator is constant (-y); atan2
// evaluates the arctan difference directly, including a crossing of x=0.
// Omit the common 1/(2*pi) until after summing the boundary.
fn lens_ggx_edge(p: vec2f, edge: vec2f, a: f32) -> f32 {
    let span = length(edge);
    if (!(span > 0.0)) { return 0.0; }
    let axis = edge/span;
    let y = dot(p,lens_light_perp(axis));
    let x = dot(p,axis);
    let k2 = y*y+a*a;
    let k = sqrt(k2);
    return (-y/k)*atan2(k*span,k2+x*(x+span));
}

fn lens_ggx_rect(d: vec2f, x: vec2f, y: vec2f, a: f32) -> f32 {
    return lens_ggx_edge(-x-y-d,2.0*x,a)+lens_ggx_edge(x-y-d,2.0*y,a)
         + lens_ggx_edge(x+y-d,-2.0*x,a)+lens_ggx_edge(-x+y-d,-2.0*y,a);
}

// Circular boundary flux (before division by 2*pi) on one outward semicircle.
// With p = center+r*n, its numerator r*(r+center.n) is half of
// |p|²+a² plus (r²-|center|²-a²)/2. The half-angle primitive of the
// reciprocal denominator over this half-turn is 2*atan2(q,b)/q.
fn lens_ggx_semicircle(center: vec2f, outward_r: vec2f, r: f32, a: f32) -> f32 {
    let d = length(center);
    let u_cap = (r-d)*(r+d)-a*a;
    let v = 2.0*a*r;
    let q = length(vec2f(u_cap,v));
    let c = u_cap/q;
    let b = 2.0*dot(center,outward_r);
    let tilt = atan2(b,q); // pi/2 - atan2(q,b), stable in the distant tail.
    var gain = 1.0+c;
    if (c < 0.0) { let s = v/q; gain = s*s/(1.0-c); }
    return tilt + gain*(0.5*LENS_LIGHT_PI-tilt);
}

fn lens_ggx_capsule(d: vec2f, edge: vec2f, span: f32, r: f32, a: f32) -> f32 {
    if (span <= 1.0e-10) { return lens_ggx_disk(length(d),r,a); }
    let axis_r = edge*(r/span);
    let side_r = lens_light_perp(axis_r);
    var flux = lens_ggx_edge(-side_r-d,edge,a)+lens_ggx_edge(edge+side_r-d,-edge,a);
    if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_BALANCED) {
        flux += lens_ggx_semicircle(edge-d,axis_r,r,a)+lens_ggx_semicircle(-d,-axis_r,r,a);
        return clamp(flux/(2.0*LENS_LIGHT_PI),0.0,1.0);
    }
    // Full retains the core's original inscribed cap geometry.
    var p = -side_r;
    var angle = vec2f(1.0,0.0);
    for (var i = 1u; i <= 12u; i++) {
        angle = 0.965925826*angle+0.258819045*lens_light_perp(angle);
        let q = select(angle.y*axis_r-angle.x*side_r,side_r,i == 12u);
        flux += lens_ggx_edge(edge+p-d,q-p,a)+lens_ggx_edge(-p-d,p-q,a);
        p = q;
    }
    return clamp(flux/(2.0*LENS_LIGHT_PI),0.0,1.0);
}

fn lens_light_peak(rgb: vec3f) -> f32 { return max(rgb.x,max(rgb.y,rgb.z)); }

fn lens_ggx_tail(dist: f32, area: f32, a: f32, peak: f32) -> f32 {
    // Area times the maximum density bounds the finite-source integral.
    // Retire a tail only when its bound is negligible in linear RGB, before
    // edge integration/visibility. Fade the bound continuously; no renormalization.
    let inv = 1.0/(dist*dist+a*a);
    let bound = ((area*inv)*(a*a*inv)/LENS_LIGHT_PI)*peak;
    return smoothstep(1.0e-6,4.0e-6,bound);
}

fn lens_light_nearest_rect(d: vec2f, a: vec2f, b: vec2f) -> vec2f {
    // Return the offset FROM the nearest of the four edges to d.
    let p0 = ui_segment_offset(d+a+b,2.0*a);
    let p1 = ui_segment_offset(d+a-b,2.0*a);
    let p2 = ui_segment_offset(d+a+b,2.0*b);
    let p3 = ui_segment_offset(d-a+b,2.0*b);
    let p = select(p1,p0,dot(p0,p0) <= dot(p1,p1));
    let q = select(p3,p2,dot(p2,p2) <= dot(p3,p3));
    return select(q,p,dot(p,p) <= dot(q,q));
}

struct LensLampLobe {
    spot: vec2f, width: f32, rough_mix: f32,
    axis: vec2f, stretch: f32, alpha: f32, k: f32, jacobian: f32,
    plane_z: f32, cross_ratio: f32,
    clear_up: bool, // only this receiver's certified filtered facet
}

fn lens_lamp_blocked(origin: vec3f, end: vec3f, slot: u32, clear_up: bool) -> bool {
    // Use the actual endpoint, including mounts. Ordinary receivers and
    // non-ascending segments always retain the baseline visibility query.
    if (LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE && clear_up && end.z > origin.z) { return false; }
    return lens_blocked(origin,end,slot);
}

fn lens_lamp_metric(lobe: LensLampLobe, d: vec2f) -> vec2f {
    return d + ((lobe.stretch-1.0)*dot(lobe.axis,d))*lobe.axis;
}

fn lens_lamp_gain(origin: vec3f, n: vec3f, point: vec2f, slot: u32,
                  lobe: LensLampLobe, coverage: f32) -> f32 {
    let end = vec3f(point,lobe.plane_z);
    let delta = end-origin;
    let cosine = dot(n,delta);
    if (!(coverage > 0.0 && cosine > 0.0) || lens_lamp_blocked(origin,end,slot,lobe.clear_up)) { return 0.0; }
    return lens_lamp_visible_gain(delta,cosine,n,point,lobe,coverage);
}

fn lens_lamp_visible_gain(delta: vec3f, cosine: f32, n: vec3f, point: vec2f,
                          lobe: LensLampLobe, coverage: f32) -> f32 {
    let distance = length(delta);
    let half_z = distance+delta.z;
    let h = vec3f(delta.xy,half_z);
    let fresnel = lens_fresnel(half_z/length(h));
    if (lobe.rough_mix == 0.0) { return coverage*fresnel; }
    let ni = cosine/distance;
    let alpha2 = lobe.alpha*lobe.alpha;
    // Smith G1(i)*G1(v), with the view cosine cancelled against the
    // reflected BRDF denominator. The remaining factor sqrt(k) comes
    // from normalizing the half-slope density below. On a filtered strip
    // keep masking/shadowing at its meridional roughness (an approximation).
    let g = (2.0*lobe.k/(n.z+lobe.k)) *
            (2.0*ni/(ni+sqrt(alpha2+(1.0-alpha2)*ni*ni)));
    // Correct the affine area estimate at its representative emitter point
    // (same point as visibility). This matters for the broad tail, where
    // the differential at the peak is less accurate. No extra source sample.
    let s = h/half_z;
    let t = cross(n,s);
    let nh = lobe.alpha*dot(n,s);
    var actual = dot(t,t)+nh*nh;
    var stretch0 = lobe.stretch;
    if (lobe.cross_ratio < 1.0) {
        let r2 = lobe.cross_ratio*lobe.cross_ratio;
        let sb = dot(s.xy,lens_light_perp(lobe.axis));
        actual = r2*actual + (1.0-r2)*sb*sb;
        // The affine mass already includes det(M)*width², i.e. r³.
        // Undo only the *original* peak differential in the correction.
        stretch0 /= lobe.cross_ratio;
    }
    let d = lens_lamp_metric(lobe,point-lobe.spot);
    let approx = (dot(d,d)+lobe.width*lobe.width)*lobe.jacobian;
    let jac = (delta.z/distance)/(half_z*half_z);
    let adjust = jac/(lobe.jacobian*stretch0/lobe.k) * (approx/actual)*(approx/actual);
    return fresnel*min(1.0,coverage*mix(1.0,g*adjust,lobe.rough_mix));
}

fn lens_lamp_resident(i: u32) -> bool {
    return lens_lamp_masked && (lens_lamp_bits[i / 32u] & (1u << (i % 32u))) != 0u;
}

fn lens_coarse_capsule(light: UiLight) -> bool {
    // ID250 keeps its reference shoulder sampling, including clipped rows.
    return LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE && light.shape.x == 2.0 && light.shape.y != 1.0;
}

// Integral and first moment of the truncated GGX marginal. Both capsule
// rules retain the whole narrow interval; only the conditional is sampled.
fn lens_coarse_slab(lo: f32, hi: f32, center: f32, a: f32, sy: f32) -> vec2f {
    let z = sy*(vec2f(lo,hi)-center);
    let h = sqrt(vec2f(a*a)+z*z);
    let unit_z = z/h;
    let v = vec2f(a/h.x+a/h.y,unit_z.y-unit_z.x);
    let slab = 0.25*(sy*(hi-lo)/(h.x+h.y))*dot(v,v);
    return vec2f(clamp(mix(lo,hi,h.x/(h.x+h.y)),lo,hi),slab);
}

// Same conditional primitive, with a single atan2 and factored small tail.
fn lens_coarse_chord(row: vec2f, x: f32, h: f32) -> f32 {
    if (!(row.y > row.x)) { return 0.0; }
    let inv = 1.0/h;
    return lens_graded_ggx_chord((row-x)*inv,(row.y-row.x)*inv);
}

fn lens_coarse_mass(shape: LensRegularArea, b: vec4f, lobe: LensLampLobe) -> f32 {
    let edge = shape.edge;
    let d = shape.d;
    let axis = lobe.axis;
    let r = shape.outer;
    let len = length(edge);
    let side = lens_light_perp(edge)*(r/max(len,1.0e-20));

    // Exact projection of capsule ∩ crop onto Y. Its lower envelope in X
    // is convex (upper concave); restricting X moves an excluded extremum
    // to the nearest vertical crop face. Y scroll alone needs neither chord.
    let ends = select(vec2f(0.0,edge.x),vec2f(edge.x,0.0),edge.y < 0.0);
    let face = clamp(ends,vec2f(b.x),vec2f(b.z));
    var lo = min(0.0,edge.y)-r;
    var hi = max(0.0,edge.y)+r;
    if (face.x != ends.x) { lo = lens_clip_capsule_prepared(edge.yx,side.yx,r,face.x).x; }
    if (face.y != ends.y) { hi = lens_clip_capsule_prepared(edge.yx,side.yx,r,face.y).y; }
    lo = max(lo,b.y);
    hi = min(hi,b.w);
    if (!(hi > lo)) { return 0.0; }

    // Complete the ellipse's square along X. Integrate its Y marginal
    // exactly, replacing only the conditional chord by its value at the
    // truncated marginal's mean. For z=sy*(y-d.y), the marginal CDF is
    // (1+z/hypot(a,z))/2. Factor the difference to keep thin distant tails.
    let stretch = lobe.stretch;
    let sx = length(vec2f(stretch*axis.x,axis.y));
    let sy = stretch/sx;
    let a = lobe.width;
    let slab = lens_coarse_slab(lo,hi,d.y,a,sy);
    let y = slab.x;
    let chord = lens_clip_capsule_prepared(edge,side,r,y);
    let row = vec2f(max(b.x,chord.x),min(b.z,chord.y));
    if (!(row.y > row.x)) { return 0.0; }
    let dy = y-d.y;
    let x = d.x-((stretch*stretch-1.0)*axis.x*axis.y/(sx*sx))*dy;
    return slab.y*lens_coarse_chord(row,x,length(vec2f(a,sy*dy))/sx);
}

// Distances cut off the natural AABB. Only use physical crop faces:
// world-to-local subtraction at a nominally coincident face may round.
fn lens_coarse_trim(shape: LensRegularArea, b: vec4f) -> vec4f {
    let low = min(shape.edge,vec2f(0.0))-shape.outer;
    let high = max(shape.edge,vec2f(0.0))+shape.outer;
    return select(vec4f(0.0),max(vec4f(b.xy-low,high-b.zw),vec4f(0.0)),shape.clip < vec4f(1.0e30));
}

fn lens_coarse_circular(light: UiLight, shape: LensRegularArea, a: f32) -> f32 {
    if (light.shape.x == 1.0) { return lens_ggx_ring(shape.r,light.shape.y,light.shape.z,a); }
    if (light.shape.x == 2.0) { return lens_ggx_capsule(shape.d,shape.edge,length(shape.edge),shape.outer,a); }
    return lens_ggx_disk(shape.r,shape.outer,a);
}

fn lens_coarse_trim_mass(light: UiLight, shape: LensRegularArea, b: vec4f, lobe: LensLampLobe, raw: f32) -> f32 {
    if (lobe.stretch <= 0.94) { return raw; }
    let trim = lens_coarse_trim(shape,b);
    let depth = max(max(trim.x,trim.y),max(trim.z,trim.w));
    if (depth >= shape.outer) { return raw; }
    let a = lobe.width;
    var whole = lens_coarse_circular(light,shape,a);
    if (light.shape.x == 2.0 && light.shape.y == 1.0) {
        // Use the same eight-point shoulder as the uncut circular limit.
        var point = lobe.spot;
        if (shape.r > shape.outer) { point = (point-shape.radial)+(shape.radial/shape.r)*shape.outer; }
        whole *= lens_lamp_segment_profile(light,shape,a,point);
    }
    // The missing set is contained in four removed strips. The isotropic
    // marginal peaks at a²/(2*h³) on each, h=hypot(a,nearest distance).
    // This bounds the isotropic loss even for a hidden narrow highlight.
    // For ID250 the eight-point whole is itself an emission approximation.
    let gap = select(vec4f(0.0),max(vec4f(0.0),max(shape.clip,-shape.clip-trim)),trim > vec4f(0.0));
    let h = sqrt(vec4f(a*a)+gap*gap);
    let q = a/h;
    let loss = 0.5*dot(trim/h,q*q);
    let anchored = clamp(raw,max(0.0,whole-loss),whole);
    let circular = mix(anchored,raw,smoothstep(0.0,shape.outer,depth));
    // At zero trim this interpolates the whole source. The same limit on
    // both sides of first clip also holds for a nearly circular ellipse.
    return mix(raw,circular,smoothstep(0.94,1.0,lobe.stretch));
}

fn lens_coarse_graded(light: UiLight, shape: LensRegularArea, lobe: LensLampLobe,
                      src: LensGradedSource, bound: f32) -> f32 {
    let hi = min(src.end,src.span); // The excess has no emitting end cap.
    if (!(hi > src.y0 && src.span > 0.0)) { return 0.0; }
    let axis = vec2f(dot(lobe.axis,src.side),dot(lobe.axis,src.along));
    let d = vec2f(dot(shape.d,src.side),dot(shape.d,src.along));
    let sx = length(vec2f(lobe.stretch*axis.x,axis.y));
    let sy = lobe.stretch/sx;
    let slab = lens_coarse_slab(src.y0,hi,d.y,lobe.width,sy);
    let y = slab.x;
    let cap = max(0.0,-y);
    let r = shape.outer;
    let row = lens_graded_crop_row(y,sqrt(max(0.0,(r-cap)*(r+cap))),src);
    let dy = y-d.y;
    let x = d.x-((lobe.stretch*lobe.stretch-1.0)*axis.x*axis.y/(sx*sx))*dy;
    let mass = slab.y*lens_coarse_chord(row,x,length(vec2f(lobe.width,sy*dy))/sx);
    return min(bound,mass)*smoothstep(0.0,1.0,(src.span-y)*src.inv_span);
}

fn lens_coarse_capsule_mass(i: u32, light: UiLight, shape: LensRegularArea, bounds: vec4f,
                            lobe: LensLampLobe, distance2: f32, area: f32) -> f32 {
    let clipped = any(shape.clip < vec4f(1.0e30));
    let inv = 1.0/(lobe.width*lobe.width+lobe.stretch*lobe.stretch*distance2);
    let bound = min(1.0,(lobe.stretch*area*inv)*(lobe.width*lobe.width*inv)/LENS_LIGHT_PI);
    var floor_ratio = 1.0;
    var graded = 0.0;
    if (light.shape.y > 0.0) {
        // Split radiance into a uniform floor and an excess fading to black.
        // Both limiting powers and an exactly axial rotation use the same rule.
        floor_ratio = select(light.shape.y,0.0,light.shape.y >= 1.0);
        var src: LensGradedSource;
        if (clipped && lens_lamp_resident(i)) { src = lens_lamp_sources[i]; }
        else { src = lens_graded_source(light,shape.edge,shape.outer,bounds,clipped,true); }
        graded = lens_coarse_graded(light,shape,lobe,src,bound);
        if (floor_ratio == 0.0) { return graded; }
    }
    var uniform_mass: f32;
    if (lobe.stretch == 1.0 && !clipped) { uniform_mass = lens_coarse_circular(light,shape,lobe.width); }
    else {
        uniform_mass = min(bound,lens_coarse_mass(shape,bounds,lobe));
        uniform_mass = lens_coarse_trim_mass(light,shape,bounds,lobe,uniform_mass);
    }
    return mix(graded,uniform_mass,floor_ratio);
}

fn lens_lamp_chords(i: u32, light: UiLight, shape: LensRegularArea, bounds: vec4f,
                    lobe: LensLampLobe, contact: vec3f, area: f32) -> f32 {
    if (lens_coarse_capsule(light)) { return lens_coarse_capsule_mass(i,light,shape,bounds,lobe,contact.z,area); }
    let quality = select(LENS_REFLECTION_QUALITY,LENS_QUALITY_MINIMAL,LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE);
    if (ui_is_graded_segment(light)) {
        let clipped = any(shape.clip < vec4f(1.0e30));
        var src: LensGradedSource;
        if (clipped && lens_lamp_resident(i)) { src = lens_lamp_sources[i]; }
        else { src = lens_graded_source(light,shape.edge,shape.outer,bounds,clipped,false); }
        return lens_graded_integral(light,shape,lobe.width,contact,lobe.axis,lobe.stretch,src,quality);
    }
    var source_slot = LENS_SOURCE_MISS;
    if (light.shape.x == 2.0 && lens_lamp_resident(i)) { source_slot = i; }
    let axis = select(lobe.axis,vec2f(1.0,0.0),lobe.stretch == 1.0);
    let mass = lens_ellipse_integral(light,shape,bounds,lobe.width,contact,axis,lobe.stretch,source_slot,quality);
    if (LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE) {
        return lens_coarse_trim_mass(light,shape,bounds,lobe,mass);
    }
    return mass;
}

fn lens_lamp_tail(lobe: LensLampLobe, distance: f32, area: f32, peak: f32) -> f32 {
    return lens_ggx_tail(lobe.stretch*distance,lobe.stretch*area,lobe.width,peak);
}

fn lens_lamp_segment_profile(light: UiLight, shape: LensRegularArea, a: f32, point: vec2f) -> f32 {
    let span = length(shape.edge);
    if (span <= 1.0e-10) { return lens_profile(light,point); }
    let axis = shape.edge/span;
    let along = dot(shape.d,axis);
    // Approximate the axial distribution of the area integral using the
    // GGX slice through its nearest transverse location. Integrate over the
    // truncated source, weighting cap slices by their chord lengths. In
    // angle coordinates x=along+h*tan(theta), the slice density is cos²(theta).
    // Keep the analytic finite capsule mass; this quadrature only averages
    // its emission profile. It also works when the peak is past a fading tip.
    let gap = max(0.0,abs(dot(shape.d,lens_light_perp(axis)))-shape.outer);
    let h = length(vec2f(a,gap));
    let lo = atan2(-shape.outer-along,h);
    let hi = atan2(span+shape.outer-along,h);
    if (hi-lo <= 1.0e-6) { return lens_profile(light,point); }
    var weighted = 0.0;
    var mass = 0.0;
    // Four midpoints can all land on the dark cap; keep Full's eight
    // emission samples on tiers using the reference shoulder rule.
    let taps = 8u;
    for (var i = 0u; i < taps; i++) {
        let theta = mix(lo,hi,(f32(i)+0.5)/f32(taps));
        let x = clamp(along+h*tan(theta),-shape.outer,span+shape.outer);
        let cap = (x-clamp(x,0.0,span))/shape.outer;
        let c = cos(theta);
        let w = c*c*sqrt(max(0.0,1.0-cap*cap));
        weighted += w*lens_profile(light,light.position.xy+axis*x);
        mass += w;
    }
    if (mass <= 0.0) { return lens_profile(light,point); }
    return clamp(weighted/mass,0.0,1.0);
}

fn lens_light_cross(lobe: LensLampLobe, aperture: f32, origin: vec3f, n: vec3f, slot: u32) -> vec3f {
    // The attachment never receives its own Cross; front resolve still draws it.
    if (slot == 1u) { return vec3f(0.0); }
    let material = ui_material;
    let power = lens_cross_rgb(material);
    if (!any(power > vec3f(0.0))) { return vec3f(0.0); }
    let shape = lens_cross_area(material);
    let center = material.position.xy;
    let inv_height = ui_style.emission_color.w;
    let spot = lobe.spot;
    let a_ggx = lobe.width;
    let rough_mix = lobe.rough_mix;
    let d = spot-center;
    let delta_hit = rough_mix < 1.0 && all(abs(d) < shape.ext+aperture);
    if ((!delta_hit && rough_mix == 0.0) || !all(shape.ext < vec2f(1.0e20))) { return vec3f(0.0); }
    if (any(abs(origin.xy-center) >= shape.ext+LENS_LAMP_SUPPORT_PX*inv_height)) { return vec3f(0.0); }
    let support = ui_cross_support(material,inv_height,origin.xy);
    if (!(support > 0.0)) { return vec3f(0.0); }
    var tail = 0.0;
    let short_arm = shape.short_arm;
    let long_arm = shape.long_arm;
    if (rough_mix > 0.0) {
        let area = 4.0*shape.det*short_arm*(2.0*long_arm-short_arm);
        tail = lens_lamp_tail(lobe,length(max(abs(d)-shape.ext,vec2f(0.0))),area,lens_light_peak(power)*support);
    }
    if (!delta_hit && tail == 0.0) { return vec3f(0.0); }
    let q = abs(ui_cross_local(d,shape.rot,shape.scale));
    var coverage = 0.0;
    if (delta_hit) { coverage = (1.0-rough_mix)*lens_cross_coverage(shape,d,q,aperture); }
    if (tail > 0.0) {
        // Include both arms, subtract their shared parallelogram.
        let a = lens_lamp_metric(lobe,shape.a);
        let b = lens_lamp_metric(lobe,shape.b);
        let md = lens_lamp_metric(lobe,d);
        var flux = lens_ggx_rect(md,a*long_arm,b*short_arm,a_ggx);
        if (long_arm > short_arm) {
            flux += lens_ggx_rect(md,a*short_arm,b*long_arm,a_ggx)
                  - lens_ggx_rect(md,a*short_arm,b*short_arm,a_ggx);
        }
        coverage += rough_mix*tail*clamp(flux/(2.0*LENS_LIGHT_PI),0.0,1.0);
    }
    if (coverage <= 0.0) { return vec3f(0.0); }
    var point = spot;
    if (any(q > vec2f(long_arm,short_arm)) && any(q > vec2f(short_arm,long_arm))) {
        let dh = lens_light_nearest_rect(d,shape.a*long_arm,shape.b*short_arm);
        let dv = lens_light_nearest_rect(d,shape.a*short_arm,shape.b*long_arm);
        point -= select(dv,dh,dot(dh,dh) <= dot(dv,dv));
    }
    return power*(support*lens_lamp_gain(origin,n,point,slot,lobe,coverage));
}

fn lens_ggx_trapezoid(light: UiLight, shape: UiTrapezoid, lobe: LensLampLobe, d: vec2f) -> f32 {
    let p = ui_trapezoid_vertices(light);
    let p0 = lens_lamp_metric(lobe,p[0]-d);
    let p1 = lens_lamp_metric(lobe,p[1]-d);
    let p2 = lens_lamp_metric(lobe,p[2]-d);
    let p3 = lens_lamp_metric(lobe,p[3]-d);
    let width = lobe.width;
    var flux = lens_ggx_edge(p0,p1-p0,width)+lens_ggx_edge(p1,p2-p1,width)
             + lens_ggx_edge(p2,p3-p2,width)+lens_ggx_edge(p3,p0-p3,width);
    if (shape.radius > 0.0) {
        for (var i = 0u; i < 4u; i++) {
            let fillet = ui_trapezoid_fillet(light,shape,i);
            let vertex = fillet.vertex-d;
            let center = fillet.center-d;
            let a = center+shape.radius*fillet.normal_in;
            let b = center+shape.radius*fillet.normal_out;
            // Triangle area times maximum projected density bounds the entire
            // removed cut. Avoid chord integration for negligible corrections.
            let gap = min(1.0,lobe.stretch)*ui_trapezoid_fillet_box_distance(vertex,a,b);
            let u_edge = a-vertex;
            let v_edge = b-vertex;
            let area = 0.5*lobe.stretch*abs(u_edge.x*v_edge.y-u_edge.y*v_edge.x);
            let inv = 1.0/(dot(gap,gap)+width*width);
            let bound = (area*inv)*(width*width*inv)/LENS_LIGHT_PI;
            if (bound <= 1.0e-7) { continue; }
            var step = ui_trapezoid_fillet_step(fillet);
            var chords = fillet.chords;
            // A double-angle chord preserves both tangent endpoints. Keep
            // the finer polygon if its removed sliver could resolve the lobe:
            // in the contracted metric the sagitta is at most r*(1-cos(step)).
            if (LENS_REFLECTION_QUALITY >= LENS_QUALITY_BALANCED && shape.radius*(1.0-step.x) <= 0.125*width) {
                step = vec2f(step.x*step.x-step.y*step.y,2.0*step.x*step.y);
                chords /= 2u;
            }
            let first = lens_lamp_metric(lobe,a);
            let last = lens_lamp_metric(lobe,b);
            let corner = lens_lamp_metric(lobe,vertex);
            var cut = lens_ggx_edge(last,corner-last,width)+lens_ggx_edge(corner,first-corner,width);
            var normal = fillet.normal_in;
            var prev = first;
            for (var j = 1u; j <= chords; j++) {
                normal = step.x*normal+step.y*lens_light_perp(normal);
                let next = select(lens_lamp_metric(lobe,center+shape.radius*normal),last,j == chords);
                cut += lens_ggx_edge(prev,next-prev,width);
                prev = next;
            }
            flux += cut*smoothstep(1.0e-7,4.0e-7,bound);
        }
    }
    return clamp(flux/(2.0*LENS_LIGHT_PI),0.0,1.0);
}

fn lens_light_trapezoid(light: UiLight, delta_hit: bool, support: f32,
                        lobe: LensLampLobe, aperture: f32, origin: vec3f, n: vec3f, slot: u32) -> vec3f {
    let d = lobe.spot-light.position.xy;
    let shape = ui_trapezoid(light);
    let contact = ui_trapezoid_contact(shape,d);
    let rgb = lens_light_rgb(light);
    let rough_mix = lobe.rough_mix;
    var coverage = 0.0;
    if (delta_hit) {
        coverage = (1.0-rough_mix)*lens_trapezoid_coverage(light,shape,d,contact.distance,aperture);
    }
    if (rough_mix > 0.0) {
        // Supporting sharp area is a conservative bound for the rounded lamp.
        let area = (light.position.z+light.shape.y)*(2.0*light.shape.z);
        let tail = lens_lamp_tail(lobe,max(0.0,contact.distance),area,lens_light_peak(rgb)*support);
        if (tail > 0.0) { coverage += rough_mix*tail*lens_ggx_trapezoid(light,shape,lobe,d); }
    }
    if (!(coverage > 0.0)) { return vec3f(0.0); }
    return rgb*(support*lens_lamp_gain(origin,n,lobe.spot-contact.offset,slot,lobe,coverage));
}

// The mirror sees a disk aperture on the emitter plane. Keep the front
// core's independent center mask. Only a crop crossing the aperture needs
// any extra work here. Bounds and chord endpoints are all source-local.
fn lens_coarse_delta(kind: f32, shape: LensRegularArea, b: vec4f, ap: f32) -> f32 {
    var uncut = shape;
    uncut.clip = vec4f(1.0e30);
    let whole = lens_regular_coverage(kind,uncut,ap);
    if (!(whole > 0.0) || all(shape.clip >= vec4f(ap))) { return whole; }
    let lo = max(-vec2f(ap),b.xy-shape.d);
    let hi = min(vec2f(ap),b.zw-shape.d);
    if (any(lo >= hi)) { return 0.0; }
    let faces = vec4f(shape.d-b.xy,b.zw-shape.d);
    let crossed = faces < vec4f(ap);
    var box_mass: f32;
    if (dot(select(vec4f(0.0),vec4f(1.0),crossed),vec4f(1.0)) == 1.0) {
        // Ordinary scroll edge: a single circular segment is exact.
        let c = min(min(faces.x,faces.y),min(faces.z,faces.w));
        box_mass = lens_light_cap(max(0.0,ap+c),ap,ap);
    } else {
        let half = 0.5*(hi-lo);
        box_mass = lens_light_rect_coverage(-0.5*(lo+hi),vec2f(half.x,0.0),vec2f(0.0,half.y),ap);
    }
    if (whole == 1.0) { return box_mass; }
    let trim = lens_coarse_trim(shape,b);
    let overlap = clamp(vec4f(ap)-shape.clip,vec4f(0.0),trim);
    let loss = min(1.0-box_mass,2.0*dot(overlap,vec4f(1.0))/(LENS_LIGHT_PI*ap));
    // Positive aperture × emitter intervals, keeping the ring hole. The
    // loss bound pins the first cut to the uncut area; the crop's own disk
    // intersection also forces a vanishing upper bound on the final sliver.
    var area = 0.0;
    for (var j = 0u; j < 3u; j++) {
        let dy = mix(lo.y,hi.y,LENS_AREA_GL3[j].x);
        let w = sqrt(max(0.0,(ap-dy)*(ap+dy)));
        let row = lens_clip_intervals(shape.edge,vec2f(shape.inner,shape.outer),shape.d.y+dy,
            shape.d.x+vec2f(max(lo.x,-w),min(hi.x,w)));
        area += LENS_AREA_GL3[j].y*(max(0.0,row.y-row.x)+max(0.0,row.w-row.z));
    }
    let upper = min(whole,box_mass);
    return clamp(2.0*(hi.y-lo.y)/ap*(area/ap)/LENS_LIGHT_PI,min(upper,max(0.0,whole-loss)),upper);
}

fn lens_light_clipped(i: u32, light: UiLight, shape: LensRegularArea, delta_hit: bool, support: f32,
                      lobe: LensLampLobe, aperture: f32, origin: vec3f, n: vec3f, slot: u32) -> vec3f {
    let bounds = light.params-light.position.xyxy;
    let rgb = lens_light_rgb(light);
    let rough_mix = lobe.rough_mix;
    let graded = ui_is_graded_segment(light);
    let box_contact = graded || lens_coarse_capsule(light);
    let r = shape.outer;
    var area = 0.0;
    var cap = vec2f(0.0);
    if (rough_mix > 0.0) {
        let ext = bounds.zw-bounds.xy;
        area = LENS_LIGHT_PI*r*r+2.0*r*length(shape.edge);
        if (light.shape.x == 1.0) { area = LENS_LIGHT_PI*light.shape.z*(r+shape.inner); }
        area = min(area,ext.x*ext.y);
        if (box_contact && !delta_hit) {
            // The intersection is at least as far as either closed set.
            // Allow f32 rounding headroom; keep the exact contact and
            // original fade whenever the upper bound could reach it.
            cap = clamp(shape.d,bounds.xy,bounds.zw);
            let lower = max(length(shape.d-cap),shape.r-r);
            if (lens_lamp_tail(lobe,0.999*lower,area,lens_light_peak(rgb)*support) == 0.0) {
                return vec3f(0.0);
            }
        }
    }
    var contact = vec3f(0.0,0.0,1.0e30);
    if (box_contact && !delta_hit) {
        // If the box projection lies in the capsule, it is also the
        // nearest point in the intersection. Leave grazing contacts to
        // the original clip-edge search.
        let radial = ui_segment_offset(cap,shape.edge);
        if (dot(radial,radial) < 0.999*r*r) { contact = lens_clip_pick(contact,shape.d,cap); }
    }
    if (contact.z >= 1.0e30) { contact = lens_clip_contact(shape,bounds); }
    if (contact.z >= 1.0e30) { return vec3f(0.0); }
    let point = light.position.xy+contact.xy;
    var coverage = 0.0;
    if (delta_hit && contact.z < aperture*aperture) {
        if (LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE) {
            coverage = (1.0-rough_mix)*lens_coarse_delta(light.shape.x,shape,bounds,aperture)*lens_profile(light,point);
        } else {
            let sample_xy = select(point,lobe.spot,graded);
            coverage = (1.0-rough_mix)*lens_regular_coverage(light.shape.x,shape,aperture)*lens_profile(light,sample_xy);
        }
    }
    var tail = 0.0;
    if (rough_mix > 0.0) {
        tail = lens_lamp_tail(lobe,sqrt(contact.z),area,lens_light_peak(rgb)*support);
    }
    if (coverage <= 0.0 && tail == 0.0) { return vec3f(0.0); }
    // The nearest retained point represents direction and occlusion.
    let end = vec3f(point,lobe.plane_z);
    let delta = end-origin;
    let cosine = dot(n,delta);
    if (!(cosine > 0.0) || lens_lamp_blocked(origin,end,slot,lobe.clear_up)) { return vec3f(0.0); }
    if (tail > 0.0) {
        coverage += rough_mix*tail*lens_lamp_chords(i,light,shape,bounds,lobe,contact,area);
    }
    if (!(coverage > 0.0)) { return vec3f(0.0); }
    return rgb*(support*lens_lamp_visible_gain(delta,cosine,n,point,lobe,coverage));
}

fn lens_film_ggx(p: array<vec2f,4>, lobe: LensLampLobe) -> f32 {
    let a = lens_lamp_metric(lobe,p[0]-lobe.spot);
    let b = lens_lamp_metric(lobe,p[1]-lobe.spot);
    let c = lens_lamp_metric(lobe,p[2]-lobe.spot);
    let d = lens_lamp_metric(lobe,p[3]-lobe.spot);
    let w = lobe.width;
    return clamp((lens_ggx_edge(a,b-a,w)+lens_ggx_edge(b,c-b,w)+
                  lens_ggx_edge(c,d-c,w)+lens_ggx_edge(d,a-d,w))/(2.0*LENS_LIGHT_PI),0.0,1.0);
}

fn lens_light_film(light: UiLight, lobe: LensLampLobe, aperture: f32,
                   origin: vec3f, n: vec3f, slot: u32) -> vec3f {
    let spot = lobe.spot;
    let delta_hit = lobe.rough_mix < 1.0 && lens_light_aabb(light,spot,aperture);
    if (!delta_hit && lobe.rough_mix == 0.0) { return vec3f(0.0); }
    let rgb = lens_light_rgb(light);
    let peak = lens_light_peak(rgb);
    let thickness = light.shape.yz-light.position.yw;
    let area = (light.position.z-light.position.x)*(0.5*thickness.x+0.5*thickness.y);
    if (!delta_hit) {
        // AABB distance and unit support bound the return cheaply, before
        // any edges, closest-point searches, or occlusion rays.
        let gap = max(light.params.xy-spot,spot-light.params.zw);
        let lower = 0.999*max(0.0,max(gap.x,gap.y));
        if (lens_lamp_tail(lobe,lower,area,peak) == 0.0) { return vec3f(0.0); }
    }
    let p = ui_film_vertices(light);
    let hit = ui_film_contact(p,spot);
    var coverage = 0.0;
    if (delta_hit) {
        coverage = (1.0-lobe.rough_mix)*lens_film_delta_coverage(p,spot,hit.distance,aperture);
    }
    // Any actual vertex witnesses the receiver support plateau. Only on
    // its outskirts do we need the exact distance to the filled band.
    let anchor = select(light.position.xy,light.position.zw,
        abs(origin.x-light.position.z) < abs(origin.x-light.position.x));
    var support = 1.0;
    let inner = 224.0*light.shape.w;
    let offset = origin.xy-anchor;
    if (dot(offset,offset) > inner*inner) {
        support = ui_support_window(ui_film_contact(p,origin.xy).distance,light.shape.w);
    }
    if (!(support > 0.0)) { return vec3f(0.0); }
    var tail = 0.0;
    if (lobe.rough_mix > 0.0) {
        tail = lens_lamp_tail(lobe,max(0.0,hit.distance),area,peak*support);
    }
    if (coverage <= 0.0 && tail == 0.0) { return vec3f(0.0); }
    let point = spot-hit.offset;
    let end = vec3f(point,lobe.plane_z);
    let delta = end-origin;
    let cosine = dot(n,delta);
    if (!(cosine > 0.0) || lens_lamp_blocked(origin,end,slot,lobe.clear_up)) { return vec3f(0.0); }
    if (tail > 0.0) { coverage += lobe.rough_mix*tail*lens_film_ggx(p,lobe); }
    if (!(coverage > 0.0)) { return vec3f(0.0); }
    return rgb*(support*lens_lamp_visible_gain(delta,cosine,n,point,lobe,coverage));
}

// One bit per buffer slot, rebuilt in the current optical dispatch.
const LENS_LAMP_MASK_CAPACITY: u32 = 128u;
var<workgroup> lens_lamp_tile_bits: array<atomic<u32>, 4>;
var<private> lens_lamp_bits: vec4u;
var<private> lens_lamp_tile_lo: vec2f;
var<private> lens_lamp_tile_hi: vec2f;
var<private> lens_lamp_masked: bool;
// Populated once per invocation from the registered 3000, before XY overlap culling.
var<private> lens_composer_front_z: f32 = -1.0e30;

fn lens_lamp_tile_test(i: u32, lo: vec2f, hi: vec2f, half_pixel: f32) {
    let light = ui_lights[i];
    // Use the larger of the existing sum and near-pixel margins. The
    // latter adds the fringe before doing the same AABB arithmetic.
    let margin = LENS_LAMP_SUPPORT_PX * light.shape.w + half_pixel;
    if (lens_light_enabled(light) && all(hi >= light.params.xy - margin) &&
            all(lo <= light.params.zw + margin)) {
        if (light.shape.x == 2.0) {
            let edge = light.position.zw-light.position.xy;
            let r = 0.5*light.shape.z;
            let bounds = light.params-light.position.xyxy;
            let coarse = lens_coarse_capsule(light);
            if (ui_is_graded_segment(light)) {
                if (any(ui_light_clip_planes(light))) {
                    lens_lamp_sources[i] = lens_graded_source(light,edge,r,bounds,true,coarse);
                }
            } else if (!coarse) {
                lens_lamp_sources[i] = lens_ellipse_source(edge,r,bounds);
            }
        }
        atomicOr(&lens_lamp_tile_bits[i / 32u], 1u << (i % 32u));
    }
}

struct LensLampIter {
    bits: vec4u,
    index: u32,
    end: u32,
}

fn lens_lamp_iter(xy: vec2f) -> LensLampIter {
    // Check the actual sample, including transformed bevel taps. Even
    // extreme coordinate cancellation gets the original full scan.
    if (lens_lamp_masked && all(xy >= lens_lamp_tile_lo) && all(xy <= lens_lamp_tile_hi)) {
        return LensLampIter(lens_lamp_bits, 0u, 0u);
    }
    return LensLampIter(vec4u(0u), 0u, lens_light_count());
}

fn lens_lamp_next(it: ptr<function, LensLampIter>) -> u32 {
    if ((*it).index < (*it).end) {
        let i = (*it).index;
        (*it).index++;
        return i;
    }
    let bits = (*it).bits;
    if (all(bits == vec4u(0u))) { return 0xffffffffu; }
    var word = select(3u, 2u, bits.z != 0u);
    word = select(word, 1u, bits.y != 0u);
    word = select(word, 0u, bits.x != 0u);
    let live = bits[word];
    (*it).bits[word] = live & (live - 1u);
    return 32u * word + firstTrailingBit(live);
}

// The same ordered sum at every receiver: Cross first, then live buffer slots.
fn lens_light_sum(shared_lobe: LensLampLobe, aperture: f32, origin: vec3f, n: vec3f, slot: u32) -> vec3f {
    var sum = lens_light_cross(shared_lobe,aperture,origin,n,slot);
    var lamps = lens_lamp_iter(origin.xy);
    for (var i = lens_lamp_next(&lamps); i != 0xffffffffu; i = lens_lamp_next(&lamps)) {
        let light = ui_lights[i];
        if (!lens_light_enabled(light)) { continue; }
        if (!lens_light_aabb(light,origin.xy,LENS_LAMP_SUPPORT_PX*light.shape.w)) { continue; }
        if (light.shape.x == UI_LIGHT_FILM_BAND) {
            sum += lens_light_film(light,shared_lobe,aperture,origin,n,slot);
            continue;
        }
        let tab = ui_is_trapezoid(light);
        var lobe = shared_lobe; // preserves receiver-local clear_up across mount reprojection
        let corner = light.shape.x == 2.0 && light.shape.y < 0.0;
        if (corner || (tab && light.position.w > 0.0)) {
            var plane_z: f32;
            if (corner) { plane_z = lens_composer_corner_plane(light); }
            else { plane_z = lens_topbar_plane(light); }
            let gap = plane_z-origin.z;
            if (!(gap > 0.0)) { continue; }
            // Similar horizontal planes share the same half-slope mapping up
            // to a uniform XY scale. Project the shared affine GGX kernel
            // and its area Jacobian onto the actual mounting plane.
            let ratio = gap/(shared_lobe.plane_z-origin.z);
            lobe.plane_z = plane_z;
            lobe.spot = origin.xy+ratio*(shared_lobe.spot-origin.xy);
            lobe.width *= ratio;
            lobe.jacobian /= ratio*ratio;
            lobe.rough_mix = smoothstep(0.25*aperture,aperture,lobe.width/lobe.cross_ratio);
        }
        let rough_mix = lobe.rough_mix;
        let spot = lobe.spot;
        let a_ggx = lobe.width;
        let delta_hit = rough_mix < 1.0 && lens_light_aabb(light,spot,aperture);
        if (!delta_hit && rough_mix == 0.0) { continue; }
        var shape: LensRegularArea;
        var support: f32;
        if (LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE && light.shape.x == 2.0 && all(spot == origin.xy)) {
            // On a flat receiver the mounted mirror spot is still the receiver XY.
            // Its capsule projection serves both the support fade and the finite area.
            shape = lens_regular_area(light,spot);
            let clip_distance = length(max(vec2f(0.0),max(light.params.xy-origin.xy,origin.xy-light.params.zw)));
            support = ui_support_window(max(clip_distance,shape.r-shape.outer),light.shape.w);
            if (!(support > 0.0)) { continue; }
        } else {
            support = ui_regular_support(light,origin.xy);
            if (!(support > 0.0)) { continue; }
            if (tab) {
                sum += lens_light_trapezoid(light,delta_hit,support,lobe,aperture,origin,n,slot);
                continue;
            }
            shape = lens_regular_area(light,spot);
        }
        let outer = shape.outer;
        let inner = shape.inner;
        if (!(outer > 0.0)) { continue; }
        if (any(shape.clip < vec4f(1.0e30))) {
            sum += lens_light_clipped(i,light,shape,delta_hit,support,lobe,aperture,origin,n,slot);
            continue;
        }
        let r = shape.r;
        let rgb = lens_light_rgb(light);
        let fading = light.shape.x == 2.0 && light.shape.y == 1.0;
        let graded = ui_is_graded_segment(light);
        var point = spot;
        if (r > outer || r < inner) {
            var axis = vec2f(1.0,0.0);
            if (r > 0.0) { axis = shape.radial/r; }
            point = (spot-shape.radial)+axis*clamp(r,inner,outer);
        }
        var coverage = 0.0;
        if (delta_hit) {
            coverage = (1.0-rough_mix)*lens_regular_coverage(light.shape.x,shape,aperture);
            if (graded && coverage > 0.0) {
                let sample_xy = select(spot,point,LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE);
                coverage *= lens_profile(light,sample_xy);
            }
            if (fading && coverage > 0.0) { coverage *= lens_profile(light,point); }
        }
        if (rough_mix > 0.0) {
            let ring = light.shape.x == 1.0;
            let segment = light.shape.x == 2.0;
            let span = length(shape.edge);
            var area = LENS_LIGHT_PI*outer*outer;
            if (ring) {
                area = LENS_LIGHT_PI*min(light.shape.z,outer)*(outer+inner);
            } else if (segment) {
                area += 2.0*outer*span;
            }
            let tail = lens_lamp_tail(lobe,max(0.0,max(r-outer,inner-r)),area,lens_light_peak(rgb)*support);
            if (tail > 0.0) {
                var mass = 0.0;
                if (graded || lobe.stretch < 1.0) {
                    let bounds = light.params-light.position.xyxy;
                    let offset = point-light.position.xy;
                    mass = lens_lamp_chords(i,light,shape,bounds,lobe,vec3f(offset,dot(point-spot,point-spot)),area);
                } else if (ring) {
                    mass = lens_ggx_ring(r,light.shape.y,light.shape.z,a_ggx);
                } else if (segment) {
                    mass = lens_ggx_capsule(shape.d,shape.edge,span,outer,a_ggx);
                } else {
                    mass = lens_ggx_disk(r,outer,a_ggx);
                }
                if (fading && mass > 0.0 && lobe.stretch == 1.0) { mass *= lens_lamp_segment_profile(light,shape,a_ggx,point); }
                coverage += rough_mix*tail*mass;
            }
        }
        if (!(coverage > 0.0)) { continue; }
        sum += rgb*(support*lens_lamp_gain(origin,n,point,slot,lobe,coverage));
    }
    return sum;
}

// Conservative pixel-wide reject for the existing receiver locality bounds.
const LENS_LAMP_SUPPORT_PX: f32 = 256.0;

fn lens_lamp_table_empty(xy: vec2f, radius: f32) -> bool {
    let marked = ui_style.indices.w;
    if (marked == 0u || marked - 1u != ui_material.indices.w) { return false; }
    if (!(radius >= 0.0 && radius <= 1.0)) { return false; }
    let bounds = ui_style.light_span_bounds[0];
    return any(xy < bounds.xy-radius) || any(xy > bounds.zw+radius);
}

fn lens_lamp_near_pixel(xy: vec2f, pixel_radius: f32) -> bool {
    let cross = ui_material;
    if (any(lens_cross_rgb(cross) > vec3f(0.0))) {
        let shape = lens_cross_area(cross);
        if (all(abs(xy - cross.position.xy) < shape.ext +
                LENS_LAMP_SUPPORT_PX * ui_style.emission_color.w + pixel_radius)) { return true; }
    }
    if (lens_lamp_table_empty(xy,pixel_radius)) { return false; }
    var lamps = lens_lamp_iter(xy);
    for (var i = lens_lamp_next(&lamps); i != 0xffffffffu; i = lens_lamp_next(&lamps)) {
        let light = ui_lights[i];
        if (lens_light_enabled(light) &&
            lens_light_aabb(light, xy, LENS_LAMP_SUPPORT_PX * light.shape.w + pixel_radius)) { return true; }
    }
    return false;
}

fn lens_lamp_lobe(pos: vec3f, n: vec3f, alpha: f32, plane_z: f32, aperture: f32) -> LensLampLobe {
    let dz = plane_z-pos.z;
    var lobe = LensLampLobe(pos.xy,0.0,0.0,vec2f(1.0,0.0),1.0,alpha,1.0,1.0,plane_z,1.0,false);
    if (alpha == 0.0) {
        let r = reflect(-LENS_VIEW,n);
        if (r.z <= 0.0) {
            lobe.spot = vec2f(1.0e30); // No intersection with the front emitter plane.
            return lobe;
        }
        lobe.spot += (dz/r.z)*r.xy;
        return lobe;
    }
    if (LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE && alpha > 0.0 && dz > 0.0 && all(n == vec3f(0.0,0.0,1.0))) {
        // At normal incidence m=s=qa=0, k=stretch=1 and distance=dz.
        // Keep the general path's reciprocal order at the reconstruction thresholds.
        let jb = 1.0/(dz+dz);
        lobe.jacobian = jb*jb;
        lobe.width = alpha/jb;
    } else {
        // With v=+Z, write s=wi.xy/(1+wi.z) and h=(s,1)/sqrt(1+s²).
        // D_GGX(h) * d(wi)/4 is a single 2D density in s. Its denominator
        // is the square of s_b² + (k*s_t-m)² + alpha²/k², where t follows
        // the tilt, b is perpendicular, k²=n.z²+alpha²*|n.xy|², and
        // m=(1-alpha²)*|n.xy|*n.z/k. This form avoids subtracting cos²
        // from one, and works even when the mirror ray is nearly horizontal.
        let tilt = length(n.xy);
        if (tilt > 0.0) { lobe.axis = n.xy/tilt; }
        let k = length(vec2f(n.z,alpha*tilt));
        let m = (1.0-alpha*alpha)*tilt*n.z/k;
        // Affine-project the slope density onto the real emitter plane.
        // Linearize at its peak if reachable in the viewport, or at the
        // furthest relevant direction otherwise. The resulting extrapolated
        // center stays outside support at grazing; the actual density and
        // differential correct finite-source energy at the contact point.
        let pixel = 1.0/max(f32(u.viewport.y),1.0);
        let reach = length(vec2f(u.viewport.xy))*pixel + LENS_LAMP_SUPPORT_PX*pixel;
        let far = length(vec2f(reach,dz));
        let s = min(m/k,reach/(far+dz));
        let qa = (2.0*dz*s)/(1.0-s*s);
        let distance = length(vec2f(qa,dz));
        let jb = 1.0/(distance+dz);
        let ja = (dz/distance)*jb;
        lobe.k = k;
        let stretch = k*ja/jb;
        // Circular integration is exact at normal incidence; a smooth 1–4%
        // metric approximation keeps its fast path on nearly flat surfaces.
        lobe.stretch = mix(stretch,1.0,smoothstep(0.96,0.99,stretch));
        lobe.jacobian = jb*jb;
        lobe.spot += (qa+(m-k*s)/(k*ja))*lobe.axis;
        lobe.width = alpha/(k*jb);
    }
    // Both estimates share the same peak; cross-fade only subpixel reconstruction.
    lobe.rough_mix = smoothstep(0.25*aperture,aperture,lobe.width);
    return lobe;
}

// One finite source at one Z for *all* receivers, including exposed bubbles
// beside/below the composer. The owner supplies the seat, never the shading tap.
fn lens_composer_corner_plane(light: UiLight) -> f32 {
    return lens_corner_mount_plane(light, lens_composer_front_z);
}

fn lens_lamp_band_radiance(pos: vec3f, n: vec3f, optical: vec2f, slot: u32, cross_ratio: f32, clear_up: bool) -> vec3f {
    let strength = clamp(optical.x,0.0,4.0);
    if (!(strength > 0.0 && n.z > 0.0 && UI_EMITTER_PLANE_Z > pos.z)) { return vec3f(0.0); }
    // Test the actual receiver, including transformed bevel taps. The Cross
    // is independent of the table and can still illuminate other slots.
    if (lens_lamp_table_empty(pos.xy,0.0) &&
        (slot == 1u || !(ui_material.shape.w > 0.0))) { return vec3f(0.0); }
    if (optical.y <= 0.0 && reflect(-LENS_VIEW,n).z <= 0.0) { return vec3f(0.0); }
    let aperture = lens_light_aperture(1.0/max(f32(u.viewport.y),1.0));
    // The strip supplies sqrt(A) after filtering a clamped material width.
    let roughness = select(clamp(optical.y,0.0,1.0),optical.y,cross_ratio < 1.0);
    var lobe = lens_lamp_lobe(pos,n,roughness*roughness,UI_EMITTER_PLANE_Z,aperture);
    lobe.clear_up = clear_up;
    if (cross_ratio < 1.0) {
        // Meridional width = width/stretch stays fixed. Contract the
        // transverse width; the positive determinant normalizes the mass.
        lobe.width *= cross_ratio;
        lobe.stretch *= cross_ratio;
        lobe.cross_ratio = cross_ratio;
    }
    return lens_light_sum(lobe,aperture,pos,n,slot)*(strength/LENS_F0);
}

fn lens_lamp_radiance(pos: vec3f, n: vec3f, optical: vec2f, slot: u32) -> vec3f {
    return lens_lamp_band_radiance(pos,n,optical,slot,1.0,false);
}
