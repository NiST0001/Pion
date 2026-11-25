// SPDX-License-Identifier: MIT
// Reflected finite UI lamps; requires lens_area.wgsl, the viewport uniform u,
// and lens_blocked(origin: vec3f, end: vec3f, skip: u32).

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

fn lens_ggx_capsule(d: vec2f, edge: vec2f, span: f32, r: f32, a: f32) -> f32 {
    if (span <= 1.0e-10) { return lens_ggx_disk(length(d),r,a); }
    let axis_r = edge*(r/span);
    let side_r = lens_light_perp(axis_r);
    var flux = lens_ggx_edge(-side_r-d,edge,a)+lens_ggx_edge(edge+side_r-d,-edge,a);
    // Same inscribed cap geometry as the core's join approximation.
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
    plane_z: f32,
}

fn lens_lamp_metric(lobe: LensLampLobe, d: vec2f) -> vec2f {
    return d + ((lobe.stretch-1.0)*dot(lobe.axis,d))*lobe.axis;
}

fn lens_lamp_gain(origin: vec3f, n: vec3f, point: vec2f, slot: u32,
                  lobe: LensLampLobe, coverage: f32) -> f32 {
    let end = vec3f(point,lobe.plane_z);
    let delta = end-origin;
    let cosine = dot(n,delta);
    if (!(coverage > 0.0 && cosine > 0.0) || lens_blocked(origin,end,slot)) { return 0.0; }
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
    // from normalizing the half-slope density below.
    let g = (2.0*lobe.k/(n.z+lobe.k)) *
            (2.0*ni/(ni+sqrt(alpha2+(1.0-alpha2)*ni*ni)));
    // Correct the affine area estimate at its representative emitter point
    // (same point as visibility). This matters for the broad tail, where
    // the differential at the peak is less accurate. No extra source sample.
    let s = h/half_z;
    let t = cross(n,s);
    let nh = lobe.alpha*dot(n,s);
    let actual = dot(t,t)+nh*nh;
    let d = lens_lamp_metric(lobe,point-lobe.spot);
    let approx = (dot(d,d)+lobe.width*lobe.width)*lobe.jacobian;
    let jac = (delta.z/distance)/(half_z*half_z);
    let adjust = jac/(lobe.jacobian*lobe.stretch/lobe.k) * (approx/actual)*(approx/actual);
    return fresnel*min(1.0,coverage*mix(1.0,g*adjust,lobe.rough_mix));
}

fn lens_lamp_chords(light: UiLight, shape: LensRegularArea, bounds: vec4f,
                    lobe: LensLampLobe, contact: vec3f) -> f32 {
    if (ui_is_graded_segment(light)) {
        return lens_graded_ggx(light,shape,bounds,lobe.width,contact,lobe.axis,lobe.stretch);
    }
    if (lobe.stretch == 1.0) { return lens_clipped_ggx(light,shape,bounds,lobe.width,contact); }
    return lens_ellipse_ggx(light,shape,bounds,lobe.width,contact,lobe.axis,lobe.stretch);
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
    for (var i = 0u; i < 8u; i++) {
        let theta = mix(lo,hi,(f32(i)+0.5)/8.0);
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
            let step = ui_trapezoid_fillet_step(fillet);
            let first = lens_lamp_metric(lobe,a);
            let last = lens_lamp_metric(lobe,b);
            let corner = lens_lamp_metric(lobe,vertex);
            var cut = lens_ggx_edge(last,corner-last,width)+lens_ggx_edge(corner,first-corner,width);
            var normal = fillet.normal_in;
            var prev = first;
            for (var j = 1u; j <= fillet.chords; j++) {
                normal = step.x*normal+step.y*lens_light_perp(normal);
                let next = select(lens_lamp_metric(lobe,center+shape.radius*normal),last,j == fillet.chords);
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

fn lens_light_clipped(i: u32, light: UiLight, shape: LensRegularArea, delta_hit: bool, support: f32,
                      lobe: LensLampLobe, aperture: f32, origin: vec3f, n: vec3f, slot: u32) -> vec3f {
    let bounds = light.params-light.position.xyxy;
    let rgb = lens_light_rgb(light);
    let rough_mix = lobe.rough_mix;
    let graded = ui_is_graded_segment(light);
    let r = shape.outer;
    var area = 0.0;
    var cap = vec2f(0.0);
    if (rough_mix > 0.0) {
        let ext = bounds.zw-bounds.xy;
        area = LENS_LIGHT_PI*r*r+2.0*r*length(shape.edge);
        if (light.shape.x == 1.0) { area = LENS_LIGHT_PI*light.shape.z*(r+shape.inner); }
        area = min(area,ext.x*ext.y);
        if (graded && !delta_hit) {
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
    if (graded && !delta_hit) {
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
    // Share the front core's center mask for the antialiased delta. Check
    // the true nearest point as well: the crop may expose only ring corners.
    if (delta_hit && contact.z < aperture*aperture) {
        let sample_xy = select(point,lobe.spot,graded);
        coverage = (1.0-rough_mix)*lens_regular_coverage(light.shape.x,shape,aperture)*lens_profile(light,sample_xy);
    }
    var tail = 0.0;
    if (rough_mix > 0.0) {
        tail = lens_lamp_tail(lobe,sqrt(contact.z),area,lens_light_peak(rgb)*support);
    }
    if (coverage <= 0.0 && tail == 0.0) { return vec3f(0.0); }
    // The nearest retained point represents direction and occlusion. For
    // graded sources test the same ray before the more expensive quadrature.
    if (graded && tail > 0.0) {
        let end = vec3f(point,lobe.plane_z);
        let delta = end-origin;
        let cosine = dot(n,delta);
        if (!(cosine > 0.0) || lens_blocked(origin,end,slot)) { return vec3f(0.0); }
        var src: LensGradedSource;
        if (lens_lamp_masked && (lens_lamp_bits[i / 32u] & (1u << (i % 32u))) != 0u) {
            src = lens_graded_sources[i];
        } else {
            src = lens_graded_source(light,shape.edge,r,bounds,true);
        }
        coverage += rough_mix*tail*lens_graded_ggx_source(light,shape,bounds,lobe.width,contact,lobe.axis,lobe.stretch,src,true);
        if (!(coverage > 0.0)) { return vec3f(0.0); }
        return rgb*(support*lens_lamp_visible_gain(delta,cosine,n,point,lobe,coverage));
    }
    if (tail > 0.0) {
        coverage += rough_mix*tail*lens_lamp_chords(light,shape,bounds,lobe,contact);
    }
    return rgb*(support*lens_lamp_gain(origin,n,point,slot,lobe,coverage));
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
    if (!(cosine > 0.0) || lens_blocked(origin,end,slot)) { return vec3f(0.0); }
    if (tail > 0.0) { coverage += lobe.rough_mix*tail*lens_film_ggx(p,lobe); }
    if (!(coverage > 0.0)) { return vec3f(0.0); }
    return rgb*(support*lens_lamp_visible_gain(delta,cosine,n,point,lobe,coverage));
}

// One bit per buffer slot, rebuilt in the current optical dispatch.
const LENS_LAMP_MASK_CAPACITY: u32 = 128u;
// 128 × 112 bytes, plus 24 bytes for the existing lamp/chat masks.
var<workgroup> lens_graded_sources: array<LensGradedSource,128>;
var<workgroup> lens_lamp_tile_bits: array<atomic<u32>, 4>;
var<private> lens_lamp_bits: vec4u;
var<private> lens_lamp_tile_lo: vec2f;
var<private> lens_lamp_tile_hi: vec2f;
var<private> lens_lamp_masked: bool;

fn lens_lamp_tile_test(i: u32, lo: vec2f, hi: vec2f, half_pixel: f32) {
    let light = ui_lights[i];
    // Use the larger of the existing sum and near-pixel margins. The
    // latter adds the fringe before doing the same AABB arithmetic.
    let margin = LENS_LAMP_SUPPORT_PX * light.shape.w + half_pixel;
    if (lens_light_enabled(light) && all(hi >= light.params.xy - margin) &&
            all(lo <= light.params.zw + margin)) {
        if (ui_is_graded_segment(light) && any(ui_light_clip_planes(light))) {
            lens_graded_sources[i] = lens_graded_source(light,light.position.zw-light.position.xy,
                0.5*light.shape.z,light.params-light.position.xyxy,true);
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

// Receiver quadrature groups, never source gain. The ordinary rule uses
// every light. On the composer's upper roll only the finite capsules across
// its top edge need the finer rule. The two sums are disjoint, including
// when a producer emits a uniform (equal-power) segment instead of a gradient.
const LENS_ALL: u32 = 0u;
const LENS_EXCEPT_RAILS: u32 = 1u;
const LENS_ONLY_RAILS: u32 = 2u;
fn lens_overhead_rail(light: UiLight, edge: vec3f) -> bool {
    return light.shape.x == 2.0 && light.shape.y != 1.0 && light.params.y >= edge.z &&
        light.params.z > edge.x && light.params.x < edge.y;
}

fn lens_light_sum(shared_lobe: LensLampLobe, aperture: f32, origin: vec3f, n: vec3f, slot: u32,
                  group: u32, edge: vec3f) -> vec3f {
    var sum = vec3f(0.0);
    if (group != LENS_ONLY_RAILS) { sum = lens_light_cross(shared_lobe,aperture,origin,n,slot); }
    var lamps = lens_lamp_iter(origin.xy);
    for (var i = lens_lamp_next(&lamps); i != 0xffffffffu; i = lens_lamp_next(&lamps)) {
        let light = ui_lights[i];
        if (!lens_light_enabled(light)) { continue; }
        if (group != LENS_ALL && lens_overhead_rail(light,edge) != (group == LENS_ONLY_RAILS)) { continue; }
        if (!lens_light_aabb(light,origin.xy,LENS_LAMP_SUPPORT_PX*light.shape.w)) { continue; }
        if (light.shape.x == UI_LIGHT_FILM_BAND) {
            sum += lens_light_film(light,shared_lobe,aperture,origin,n,slot);
            continue;
        }
        let tab = ui_is_trapezoid(light);
        var lobe = shared_lobe;
        if (tab && light.position.w > 0.0) {
            let plane_z = lens_topbar_plane(light);
            let gap = plane_z-origin.z;
            if (!(gap > 0.0)) { continue; }
            // Similar horizontal planes share the same half-slope mapping up
            // to a uniform XY scale. Project the shared affine GGX kernel
            // and its area Jacobian onto the tab's actual mounting plane.
            let ratio = gap/(shared_lobe.plane_z-origin.z);
            lobe.plane_z = plane_z;
            lobe.spot = origin.xy+ratio*(shared_lobe.spot-origin.xy);
            lobe.width *= ratio;
            lobe.jacobian /= ratio*ratio;
            lobe.rough_mix = smoothstep(0.25*aperture,aperture,lobe.width);
        }
        let rough_mix = lobe.rough_mix;
        let spot = lobe.spot;
        let a_ggx = lobe.width;
        let delta_hit = rough_mix < 1.0 && lens_light_aabb(light,spot,aperture);
        if (!delta_hit && rough_mix == 0.0) { continue; }
        let support = ui_regular_support(light,origin.xy);
        if (!(support > 0.0)) { continue; }
        if (tab) {
            sum += lens_light_trapezoid(light,delta_hit,support,lobe,aperture,origin,n,slot);
            continue;
        }
        let shape = lens_regular_area(light,spot);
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
            if (graded && coverage > 0.0) { coverage *= lens_profile(light,spot); }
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
                    mass = lens_lamp_chords(light,shape,bounds,lobe,vec3f(offset,dot(point-spot,point-spot)));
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

fn lens_lamp_near_pixel(xy: vec2f, pixel_radius: f32) -> bool {
    let cross = ui_material;
    if (any(lens_cross_rgb(cross) > vec3f(0.0))) {
        let shape = lens_cross_area(cross);
        if (all(abs(xy - cross.position.xy) < shape.ext +
                LENS_LAMP_SUPPORT_PX * ui_style.emission_color.w + pixel_radius)) { return true; }
    }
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
    var lobe = LensLampLobe(pos.xy,0.0,0.0,vec2f(1.0,0.0),1.0,alpha,1.0,1.0,plane_z);
    let r = reflect(-LENS_VIEW,n);
    if (alpha == 0.0) {
        if (r.z <= 0.0) {
            lobe.spot = vec2f(1.0e30); // No intersection with the front emitter plane.
            return lobe;
        }
        lobe.spot += (dz/r.z)*r.xy;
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
        // Both estimates share the same peak; cross-fade only subpixel
        // reconstruction, never two independently positioned reflections.
        lobe.rough_mix = smoothstep(0.25*aperture,aperture,lobe.width);
    }
    return lobe;
}

fn lens_topbar_plane(light: UiLight) -> f32 {
    let index = ui_style.indices.y;
    if (index >= min(u.counts.x,arrayLength(&primitives))) { return UI_EMITTER_PLANE_Z; }
    let bar = lens_panel(index,3u);
    if (!lens_registered(bar,3u)) { return UI_EMITTER_PLANE_Z; }
    let shape = lens_shape(bar);
    // Start from the highest point of glass under the source in Y, including
    // the joined bar's recessed seat. The mount only changes the source Z.
    let y = clamp(bar.a.y, light.params.y, light.params.w);
    let top = lens_face(vec2f(0.0, light.params.w - bar.a.y), shape);
    let seat = bar.a.z + lens_face(vec2f(0.0, y - bar.a.y), shape).height;
    let bottom = bar.a.y - bar.b.y;
    // The flush lip and tab come from the same layout edge, rounded through
    // different center/extent arithmetic. The tolerance covers that tie only.
    let tie = 4.7683716e-7 * max(1.0, abs(bar.a.y) + bar.b.y);
    if (abs(light.params.y - bottom) <= tie) {
        let lip = bar.a.z + shape.half_size.z - shape.edge;
        // A shallow bracket three tab heights above the lip keeps the
        // emitter near the roll. A deeper shoulder can lift that bracket
        // just enough to clear the highest glass beneath the source.
        let package_depth = 6.0 * light.shape.z;
        let clearance = min(0.125 * light.shape.w, 0.25 * light.shape.z);
        return min(UI_EMITTER_PLANE_Z, max(lip + package_depth, seat + clearance));
    }
    // Preserve the mount for non-flush trapezoid records. Rounded records
    // reuse the stand-off lane for their signed radius.
    let standoff = select(light.position.w, 64.0 * light.shape.w, light.shape.x == UI_LIGHT_ROUNDED_TRAPEZOID);
    let raised = min(seat + standoff, UI_EMITTER_PLANE_Z);
    let ray = reflect(-LENS_VIEW, top.normal);
    if (ray.y >= 0.0) { return raised; }
    let travel = 1.5 * light.shape.z;
    if ((raised - bar.a.z - top.height) * (-ray.y) <= travel * ray.z) { return raised; }
    let overlap_z = bar.a.z + top.height + travel * max(ray.z, 0.0) / (-ray.y);
    return min(raised, max(seat + light.shape.w, overlap_z));
}

fn lens_lamp_group_radiance(pos: vec3f, n: vec3f, optical: vec2f, slot: u32, group: u32, edge: vec3f) -> vec3f {
    let strength = clamp(optical.x,0.0,4.0);
    if (!(strength > 0.0 && n.z > 0.0 && UI_EMITTER_PLANE_Z > pos.z)) { return vec3f(0.0); }
    if (optical.y <= 0.0 && reflect(-LENS_VIEW,n).z <= 0.0) { return vec3f(0.0); }
    let aperture = lens_light_aperture(1.0/max(f32(u.viewport.y),1.0));
    let roughness = clamp(optical.y,0.0,1.0);
    let lobe = lens_lamp_lobe(pos,n,roughness*roughness,UI_EMITTER_PLANE_Z,aperture);
    return lens_light_sum(lobe,aperture,pos,n,slot,group,edge)*(strength/LENS_F0);
}

fn lens_lamp_radiance(pos: vec3f, n: vec3f, optical: vec2f, slot: u32) -> vec3f {
    return lens_lamp_group_radiance(pos,n,optical,slot,LENS_ALL,vec3f(0.0));
}
