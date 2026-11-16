// SPDX-License-Identifier: MIT
struct Uniforms { viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, temporal: vec4u, reuse: vec4f, quality: vec4f, glass: vec4f, post: vec4f, fog_min: vec4f, fog_size: vec4f }
struct Primitive { a: vec4f, b: vec4f, data: vec4u }
struct Node { min: vec4f, max: vec4f, links: vec4u }
struct Material { base: vec4f, emission: vec4f, optical: vec4f, absorption: vec4f }
// Sampling record for an existing emissive sphere; links.x identifies its BVH primitive.
struct Light { position_radius: vec4f, emission: vec4f, links: vec4u }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var<storage, read> primitives: array<Primitive>;
@group(0) @binding(2) var<storage, read> nodes: array<Node>;
@group(0) @binding(3) var<storage, read> materials: array<Material>;
@group(0) @binding(4) var<storage, read> lights: array<Light>;
@group(0) @binding(5) var history: texture_2d<f32>;
@group(0) @binding(6) var output: texture_storage_2d<rgba32float, write>;
@group(0) @binding(7) var guide_output: texture_storage_2d<rgba32float, write>;
@group(0) @binding(8) var guide_previous: texture_2d<f32>;
@group(0) @binding(9) var reflection_history: texture_2d<f32>;
@group(0) @binding(10) var reflection_output: texture_storage_2d<rgba32float, write>;
@group(0) @binding(11) var fog_field: texture_3d<f32>;
@group(0) @binding(12) var fog_sampler: sampler;
@group(0) @binding(13) var raster_background: texture_2d<f32>;
@group(0) @binding(14) var<uniform> hybrid: vec4u;
const BVH_STACK_CAPACITY: u32 = 64u;
const GLASS_PATH_LANES: u32 = 64u;
const PI: f32 = 3.14159265359;
const EPS: f32 = 0.0001;
// Sheet ordering stays near the shared surface, rather than spreading a bundle in depth.
const SHEET_EPS: f32 = 0.000001;
const FAR: f32 = 1.0e20;
struct Ray { o: vec3f, d: vec3f }
struct Hit { t: f32, n: vec3f, id: u32 }
struct PathContribution { transmitted: vec3f, reflected: vec3f }
fn safe_normal(v: vec3f, fallback: vec3f) -> vec3f {
    let q = dot(v,v);
    if (q > 1.0e-20 && q < 1.0e30) { return v * inverseSqrt(q); }
    return fallback;
}
fn random(state: ptr<function, u32>) -> f32 {
    *state = *state * 747796405u + 2891336453u;
    var x = ((*state >> ((*state >> 28u) + 4u)) ^ *state) * 277803737u;
    x = (x >> 22u) ^ x;
    return f32(x >> 8u) * (1.0 / 16777216.0);
}
fn frame_dir(n: vec3f, local: vec3f) -> vec3f {
    var axis = vec3f(0.0, 1.0, 0.0);
    if (abs(n.y) > 0.9) { axis = vec3f(1.0, 0.0, 0.0); }
    let t = safe_normal(cross(axis,n), vec3f(1.0,0.0,0.0));
    return safe_normal(t*local.x + cross(n,t)*local.y + n*local.z,n);
}
fn cosine_dir(n: vec3f, state: ptr<function,u32>) -> vec3f {
    let r = sqrt(random(state));
    let a = 2.0 * PI * random(state);
    return frame_dir(n, vec3f(r*cos(a), r*sin(a), sqrt(max(0.0,1.0-r*r))));
}
// Returns the clipped interval; parallel slabs are tested without division.
fn box_interval(ray: Ray, lo: vec3f, hi: vec3f, limit: f32) -> vec2f {
    var near = 0.0;
    var far = limit;
    for (var i = 0u; i < 3u; i++) {
        if (abs(ray.d[i]) < 1.0e-12) {
            if (ray.o[i] < lo[i] || ray.o[i] > hi[i]) { return vec2f(FAR, -FAR); }
        } else {
            let a = (lo[i]-ray.o[i])/ray.d[i];
            let b = (hi[i]-ray.o[i])/ray.d[i];
            near = max(near,min(a,b)); far = min(far,max(a,b));
        }
    }
    return vec2f(near,far);
}
// RGBA contains mean incident radiance and extinction density; no emission term.
// Midpoint integration is exact for a constant field and uses world-space lengths.
fn integrate_fog(ray: Ray, limit: f32) -> vec4f {
    if (any(u.fog_size.xyz <= vec3f(0.0)) || u.fog_min.w <= 0.0) { return vec4f(0.0,0.0,0.0,1.0); }
    let interval = box_interval(ray,u.fog_min.xyz,u.fog_min.xyz+u.fog_size.xyz,limit);
    if (interval.y <= interval.x) { return vec4f(0.0,0.0,0.0,1.0); }
    let length_world = interval.y-interval.x;
    let cells = vec3f(textureDimensions(fog_field,0));
    let traversed = abs(ray.d)*length_world/u.fog_size.xyz*cells;
    let steps = u32(clamp(ceil(max(traversed.x,max(traversed.y,traversed.z))*2.0),1.0,24.0));
    let ds = length_world/f32(steps);
    var light = vec3f(0.0); var transmittance = 1.0;
    for (var i = 0u; i < steps; i++) {
        let pos = ray.o+ray.d*(interval.x+(f32(i)+0.5)*ds);
        let uvw = clamp((pos-u.fog_min.xyz)/u.fog_size.xyz,vec3f(0.0),vec3f(1.0));
        let voxel = textureSampleLevel(fog_field,fog_sampler,uvw,0.0);
        let step_t = exp(-max(voxel.w,0.0)*u.fog_min.w*ds);
        light += transmittance*(1.0-step_t)*clamp(u.fog_size.w,0.0,1.0)*max(voxel.xyz,vec3f(0.0));
        transmittance *= step_t;
    }
    return vec4f(light,transmittance);
}
fn sphere_t(ray: Ray, c: vec3f, radius: f32, limit: f32) -> f32 {
    let oc = ray.o-c;
    let center_t = -dot(oc,ray.d);
    let closest = oc+center_t*ray.d;
    let h = radius*radius-dot(closest,closest);
    if (h < 0.0) { return limit; }
    let s = sqrt(max(h,0.0)); var t = center_t-s;
    if (t <= EPS) { t = center_t+s; }
    if (t > EPS && t < limit) { return t; }
    return limit;
}
fn cap_t(ray: Ray, center: vec3f, radius: f32, a: vec3f, ba: vec3f, baba: f32, upper: bool, limit: f32) -> f32 {
    let oc = ray.o-center;
    let center_t = -dot(oc,ray.d);
    let closest = oc+center_t*ray.d;
    let h = radius*radius-dot(closest,closest);
    if (h < 0.0) { return limit; }
    let root = sqrt(max(h,0.0)); var best = limit;
    for (var i = 0u; i < 2u; i++) {
        let t = center_t + select(-root,root,i == 1u);
        let y = dot(ray.o+t*ray.d-a,ba);
        if (t > EPS && t < best && select(y <= 0.0,y >= baba,upper)) { best = t; }
    }
    return best;
}
// Conservative signed distance bound for an extruded rounded silhouette with
// an L4 front/side roll. The zero set supplies both intersections and normals.
fn box_sdf(p: vec3f, extent: vec3f, corner: f32, edge: f32) -> f32 {
    let rc = clamp(corner,0.0,min(extent.x,extent.y));
    let re = clamp(edge,0.0,min(rc,extent.z));
    let q = abs(p.xy)-(extent.xy-vec2f(rc));
    let outer_xy = length(max(q,vec2f(0.0)))+min(max(q.x,q.y),0.0)-rc;
    let d = vec2f(outer_xy+re,abs(p.z)-(extent.z-re));
    let positive = max(d,vec2f(0.0));
    let scale = max(positive.x,positive.y);
    var l4 = 0.0;
    if (scale > 0.0) {
        let v = positive/scale;
        let v2 = v*v;
        l4 = scale*sqrt(sqrt(dot(v2,v2)));
    }
    return l4+min(max(d.x,d.y),0.0)-re;
}
fn glass_outer_xy(p: vec2f, extent: vec3f, rc: f32) -> f32 {
    let q = abs(p)-(extent.xy-vec2f(rc));
    // Preserve exact straight-side tangencies despite cancellation around rc.
    if (q.x >= 0.0 && q.y <= 0.0) { return abs(p.x)-extent.x; }
    if (q.y >= 0.0 && q.x <= 0.0) { return abs(p.y)-extent.y; }
    return length(max(q,vec2f(0.0)))+min(max(q.x,q.y),0.0)-rc;
}
// Signed implicit level. The factored major term preserves the sign near a
// side/front tangent, where subtracting two fourth powers loses precision.
fn glass_level(p: vec3f, extent: vec3f, rc: f32, re: f32) -> f32 {
    let dxy = glass_outer_xy(p.xy,extent,rc)+re;
    let dz = abs(p.z)-(extent.z-re);
    if (re == 0.0) { return max(dxy,dz); }
    let major = max(max(dxy,0.0),max(dz,0.0));
    let minor = min(max(dxy,0.0),max(dz,0.0));
    let m2 = major*major; let r2 = re*re; let n2 = minor*minor;
    return (m2-r2)*(m2+r2)+n2*n2;
}
fn glass_t(ray: Ray, center: vec3f, extent: vec3f, corner: f32, edge: f32, limit: f32) -> f32 {
    let rc = clamp(corner,0.0,min(extent.x,extent.y));
    let re = clamp(edge,0.0,min(rc,extent.z));
    let origin = ray.o-center;
    if (ray.d.x == 0.0 && ray.d.y == 0.0 && ray.d.z != 0.0) {
        let outer = glass_outer_xy(origin.xy,extent,rc);
        if (outer > 0.0) { return limit; }
        var front = extent.z;
        if (re > 0.0) {
            let x = clamp((outer+re)/re,0.0,1.0);
            front = extent.z-re+re*sqrt(sqrt(max(0.0,(1.0-x)*(1.0+x)*(1.0+x*x))));
        }
        let a = (-front-origin.z)/ray.d.z; let b = (front-origin.z)/ray.d.z;
        var t = min(a,b);
        if (t <= EPS) { t = max(a,b); }
        if (t > EPS && t < limit) { return t; }
        return limit;
    }
    let range = box_interval(ray,center-extent-vec3f(EPS),center+extent+vec3f(EPS),limit);
    let lo = max(range.x,EPS); let hi = range.y;
    if (lo >= hi) { return limit; }
    let level_lo = glass_level(origin+lo*ray.d,extent,rc,re);
    let level_hi = glass_level(origin+hi*ray.d,extent,rc,re);
    var outside = lo; var inside = hi;
    if (level_lo <= 0.0) {
        if (level_hi <= 0.0) { return limit; }
        inside = lo; outside = hi;
    } else {
        let mid = lo+(hi-lo)*0.5;
        if (glass_level(origin+mid*ray.d,extent,rc,re) <= 0.0) { inside = mid; }
        else if (level_hi <= 0.0) { inside = hi; }
        else {
            var left = lo; var right = hi; var found = false;
            for (var i = 0u; i < 24u; i++) {
                let a = left+(right-left)/3.0; let b = right-(right-left)/3.0;
                if (a <= left || b >= right || a >= b) { break; }
                let fa = glass_level(origin+a*ray.d,extent,rc,re);
                let fb = glass_level(origin+b*ray.d,extent,rc,re);
                if (fa <= 0.0) { inside = a; found = true; break; }
                if (fb <= 0.0) { inside = b; found = true; break; }
                if (fa < fb) { right = b; } else { left = a; }
            }
            if (!found) { return limit; }
        }
    }
    // Keep the signed endpoints; terminate by t precision, never field residual.
    for (var i = 0u; i < 32u; i++) {
        let mid = outside+(inside-outside)*0.5;
        if (mid == outside || mid == inside) { break; }
        if (glass_level(origin+mid*ray.d,extent,rc,re) <= 0.0) { inside = mid; }
        else { outside = mid; }
    }
    if (inside > EPS && inside < limit) { return inside; }
    return limit;
}
// A ribbon is intersected once at its common XY plane, including round caps.
fn sheet_t(ray: Ray, p: Primitive, limit: f32) -> f32 {
    if (abs(ray.d.z) < 1.0e-12) { return limit; }
    let t = (p.a.z-ray.o.z)/ray.d.z;
    if (t <= SHEET_EPS*0.25 || t >= limit) { return limit; }
    let ab = p.b.xy-p.a.xy;
    let f = clamp(dot((ray.o+t*ray.d).xy-p.a.xy,ab)/max(dot(ab,ab),1.0e-20),0.0,1.0);
    let delta = (ray.o+t*ray.d).xy-(p.a.xy+f*ab);
    if (dot(delta,delta) <= max(p.a.w,0.0)*max(p.a.w,0.0)) { return t; }
    return limit;
}
fn sheet_origin(pos: vec3f, dir: vec3f, z: f32) -> vec3f {
    // Anchor to the actual plane to avoid cancellation in camera o+t*d.
    return vec3f(pos.xy,z)+dir*SHEET_EPS;
}
fn primitive_hit(ray: Ray, p: Primitive, id: u32, limit: f32) -> Hit {
    var result = Hit(limit, vec3f(0.0), id);
    if (p.data.x == 0u) {
        let t = sphere_t(ray,p.a.xyz,max(p.a.w,0.0),limit);
        if (t < limit) { result = Hit(t,safe_normal(ray.o+t*ray.d-p.a.xyz,-ray.d),id); }
    } else if (p.data.x == 1u) {
        if (p.b.w == 1.0) {
            let t = sheet_t(ray,p,limit);
            if (t < limit) { result = Hit(t,vec3f(0.0,0.0,1.0),id); }
            return result;
        }
        let a = p.a.xyz; let b = p.b.xyz; let r = max(p.a.w,0.0);
        let ba = b-a; let oa = ray.o-a; let baba = dot(ba,ba);
        var best = limit;
        if (baba <= 1.0e-16) { best = sphere_t(ray,a,r,best); }
        else {
            best = cap_t(ray,a,r,a,ba,baba,false,best);
            best = cap_t(ray,b,r,a,ba,baba,true,best);
            let bard = dot(ba,ray.d); let baoa = dot(ba,oa);
            // Closest-approach form preserves subpixel radii at camera distance.
            let rd = ray.d-ba*(bard/baba);
            let od = oa-ba*(baoa/baba);
            let aa = dot(rd,rd);
            let center_t = -dot(od,rd)/max(aa,1.0e-20);
            let closest = od+center_t*rd;
            let h = (r*r-dot(closest,closest))/max(aa,1.0e-20);
            if (aa > 1.0e-12 && h >= 0.0) {
                let root = sqrt(max(h,0.0));
                let t0 = center_t-root; let t1 = center_t+root;
                let y0 = baoa+t0*bard; let y1 = baoa+t1*bard;
                if (t0 > EPS && t0 < best && y0 >= 0.0 && y0 <= baba) { best = t0; }
                if (t1 > EPS && t1 < best && y1 >= 0.0 && y1 <= baba) { best = t1; }
            }
        }
        if (best < limit) {
            let pos = ray.o+best*ray.d;
            let f = select(0.0,clamp(dot(pos-a,ba)/max(baba,1.0e-16),0.0,1.0),baba > 1.0e-16);
            result = Hit(best,safe_normal(pos-(a+f*ba),-ray.d),id);
        }
    } else if (p.data.x == 2u || p.data.x == 3u) {
        var extent = max(p.b.xyz,vec3f(0.0));
        var scale = vec3f(1.0);
        var local_ray = ray;
        if (p.data.x == 3u) {
            let radius = min(extent.x,extent.y);
            scale = vec3f(extent.xy/radius,1.0);
            extent = vec3f(radius,radius,extent.z);
            // Transform both O and D without normalizing: the hit parameter
            // stays in the original ray's units under this affine map.
            local_ray = Ray(p.a.xyz+(ray.o-p.a.xyz)/scale,ray.d/scale);
        }
        let t = glass_t(local_ray,p.a.xyz,extent,p.a.w,p.b.w,limit);
        if (t < limit) {
            let q = (ray.o+t*ray.d-p.a.xyz)/scale;
            let e = vec3f(EPS*2.0,0.0,0.0);
            let n = vec3f(box_sdf(q+e.xyy,extent,p.a.w,p.b.w)-box_sdf(q-e.xyy,extent,p.a.w,p.b.w),box_sdf(q+e.yxy,extent,p.a.w,p.b.w)-box_sdf(q-e.yxy,extent,p.a.w,p.b.w),box_sdf(q+e.yyx,extent,p.a.w,p.b.w)-box_sdf(q-e.yyx,extent,p.a.w,p.b.w));
            result = Hit(t,safe_normal(n/scale,-ray.d),id);
        }
    }
    return result;
}
// Glass volumes have disjoint fixed Z ranges; a single medium is sufficient.
fn primary_glass_hit(ray: Ray, limit: f32) -> Hit {
    var best = Hit(limit,vec3f(0.0),0xffffffffu);
    if (hybrid.x < u.counts.x) {
        let candidate = primitive_hit(ray,primitives[hybrid.x],hybrid.x,limit);
        if (candidate.t < best.t) { best = candidate; }
    }
    let i = ui_material.indices.x;
    if (i < u.counts.x) {
        let p = primitives[i];
        if (p.data.x == 3u && p.data.w == 3001u) {
            let candidate = primitive_hit(ray,p,i,best.t);
            if (candidate.t < best.t) { best = candidate; }
        }
    }
    return best;
}
fn trace_impl(ray: Ray, limit: f32, visible_only: bool) -> Hit {
    var best = Hit(limit,vec3f(0.0),0xffffffffu);
    if (u.counts.y == 0u) { return best; }
    var stack: array<u32,BVH_STACK_CAPACITY>; var count = 1u; stack[0] = 0u;
    loop {
        if (count == 0u) { break; }
        count--; let index = stack[count];
        if (index >= u.counts.y) { continue; }
        let node = nodes[index]; let interval = box_interval(ray,node.min.xyz,node.max.xyz,best.t);
        if (interval.x > interval.y) { continue; }
        if (node.links.w > 0u) {
            if (node.links.z >= u.counts.x) { continue; }
            let end = node.links.z + min(node.links.w,u.counts.x-node.links.z);
            for (var i = node.links.z; i < end; i++) {
                let primitive = primitives[i];
                if (visible_only && primitive.data.x == 1u && primitive.b.w == 1.0 && primitive.data.y < arrayLength(&materials) && materials[primitive.data.y].emission.w <= 0.0) { continue; }
                let candidate = primitive_hit(ray,primitive,i,best.t);
                if (candidate.t < best.t) { best = candidate; }
            }
        } else {
            let l = node.links.x; let r = node.links.y;
            var lt = FAR; var rt = FAR;
            if (l < u.counts.y) { let n = nodes[l]; let x = box_interval(ray,n.min.xyz,n.max.xyz,best.t); if (x.x <= x.y) { lt = x.x; } }
            if (r < u.counts.y) { let n = nodes[r]; let x = box_interval(ray,n.min.xyz,n.max.xyz,best.t); if (x.x <= x.y) { rt = x.x; } }
            if (count + 2u <= BVH_STACK_CAPACITY) {
                if (lt < rt) { if (rt < FAR) { stack[count]=r; count++; } if (lt < FAR) { stack[count]=l; count++; } }
                else { if (lt < FAR) { stack[count]=l; count++; } if (rt < FAR) { stack[count]=r; count++; } }
            }
        }
    }
    return best;
}
fn trace(ray: Ray, limit: f32) -> Hit {
    if (hybrid.w != 0u) {
        return primary_glass_hit(ray,limit);
    }
    return trace_impl(ray,limit,false);
}
fn trace_visible(ray: Ray, limit: f32) -> Hit { return trace_impl(ray,limit,true); }
// Fog and transparent sheets attenuate visibility; other surfaces retain opaque shadows.
fn shadow_transmittance(start: vec3f, dir: vec3f, light_id: u32) -> f32 {
    var ray = Ray(start,dir); var transmittance = 1.0;
    for (var i = 0u; i < 1024u; i++) {
        let hit = trace(ray,FAR);
        if (hit.id == 0xffffffffu) { return 0.0; }
        transmittance *= integrate_fog(ray,hit.t).w;
        if (hit.id == light_id) { return transmittance; }
        let p = primitives[hit.id];
        if (p.data.x != 1u || p.b.w != 1.0 || p.data.y >= arrayLength(&materials)) { return 0.0; }
        transmittance *= 1.0-clamp(materials[p.data.y].emission.w,0.0,1.0);
        if (transmittance <= 0.0) { return 0.0; }
        let pos = ray.o+ray.d*hit.t;
        transmittance *= integrate_fog(Ray(pos,ray.d),SHEET_EPS).w;
        ray.o = sheet_origin(pos,ray.d,p.a.z);
    }
    return 0.0;
}
fn sampleable_sphere(start: vec3f, sphere: vec4f) -> bool {
    let delta = sphere.xyz-start;
    let radius = max(sphere.w,0.0);
    return radius > EPS && dot(delta,delta) > radius*radius;
}
// Uniformly select an existing emissive sphere and sample its solid angle.
fn direct_light(pos: vec3f, n: vec3f, base: vec3f, state: ptr<function,u32>) -> vec3f {
    if (hybrid.w != 0u) { return vec3f(0.0); }
    if (u.counts.z == 0u) { return vec3f(0.0); }
    let index = min(u32(random(state)*f32(u.counts.z)),u.counts.z-1u);
    let start = pos+n*EPS*4.0;
    let light = lights[index]; let delta = light.position_radius.xyz-start;
    let dist2 = dot(delta,delta); let radius = max(light.position_radius.w,0.0);
    if (!sampleable_sphere(start,light.position_radius)) { return vec3f(0.0); }
    let axis = safe_normal(delta,n);
    let sin2_max = clamp(radius*radius/dist2,0.0,1.0);
    let cosmax = sqrt(max(0.0,1.0-sin2_max));
    // Rational form preserves the solid angle of small, distant emitters.
    let cone_width = sin2_max/(1.0+cosmax);
    let one_minus_ct = random(state)*cone_width;
    let ct = 1.0-one_minus_ct;
    let st = sqrt(max(0.0,one_minus_ct*(2.0-one_minus_ct)));
    let phi = 2.0*PI*random(state);
    let dir = frame_dir(axis,vec3f(st*cos(phi),st*sin(phi),ct)); let nl = max(dot(n,dir),0.0);
    if (nl <= 0.0) { return vec3f(0.0); }
    let visibility = shadow_transmittance(start,dir,light.links.x);
    return base * max(light.emission.xyz,vec3f(0.0)) * (visibility * nl * 2.0*cone_width*f32(u.counts.z));
}
// optical.w <= 0 selects the IOR-derived normal-incidence reflectance.
fn glass_fresnel(ior: f32, cosi: f32, reflectance: f32) -> f32 {
    let ratio = (1.0-ior)/(1.0+ior);
    let f0 = select(ratio*ratio,clamp(reflectance,0.0,0.95),reflectance > 0.0);
    return f0+(1.0-f0)*pow(1.0-clamp(cosi,0.0,1.0),5.0);
}
// GGX visible-normal reflection; the macro Fresnel branch remains separate.
fn glass_reflection(dir: vec3f, n: vec3f, roughness: f32, rng: ptr<function,u32>) -> vec4f {
    if (roughness <= 0.0) { return vec4f(reflect(dir,n),1.0); }
    let alpha = roughness*roughness;
    var axis = vec3f(0.0,1.0,0.0);
    if (abs(n.y) > 0.9) { axis = vec3f(1.0,0.0,0.0); }
    let tangent = safe_normal(cross(axis,n),vec3f(1.0,0.0,0.0));
    let bitangent = cross(n,tangent);
    let v = -dir;
    let vh = safe_normal(vec3f(alpha*dot(v,tangent),alpha*dot(v,bitangent),dot(v,n)),vec3f(0.0,0.0,1.0));
    let lensq = vh.x*vh.x+vh.y*vh.y;
    var t1 = vec3f(1.0,0.0,0.0);
    if (lensq > 1.0e-20) { t1 = vec3f(-vh.y,vh.x,0.0)*inverseSqrt(lensq); }
    let t2 = cross(vh,t1);
    let radius = sqrt(random(rng)); let phi = 2.0*PI*random(rng);
    let x = radius*cos(phi);
    let s = 0.5*(1.0+vh.z);
    let y = (1.0-s)*sqrt(max(0.0,1.0-x*x))+s*radius*sin(phi);
    let nh = x*t1+y*t2+sqrt(max(0.0,1.0-x*x-y*y))*vh;
    let ne = safe_normal(vec3f(alpha*nh.x,alpha*nh.y,max(nh.z,0.0)),vec3f(0.0,0.0,1.0));
    let micro = safe_normal(tangent*ne.x+bitangent*ne.y+n*ne.z,n);
    let outgoing = reflect(dir,micro);
    let nl = dot(n,outgoing);
    if (nl <= 0.0) { return vec4f(outgoing,0.0); }
    let alpha2 = alpha*alpha;
    let weight = 2.0*nl/(nl+sqrt(alpha2+(1.0-alpha2)*nl*nl));
    return vec4f(outgoing,clamp(weight,0.0,1.0));
}
fn camera_ray(pixel: vec2u, subpixel: vec2f) -> Ray {
    let uv = (vec2f(pixel)+subpixel)/vec2f(u.viewport.xy);
    let aspect = f32(u.viewport.x)/max(f32(u.viewport.y),1.0);
    return Ray(vec3f((uv.x-1.0)*aspect+0.8,0.5-uv.y,2.5),vec3f(0.0,0.0,-1.0));
}
fn sky_radiance(dir: vec3f) -> vec3f {
    let sky = 0.7 + 0.3*clamp(dir.y*0.5+0.5,0.0,1.0);
    return max(u.background.xyz,vec3f(0.0))*sky;
}
// Pixel centers address texels; clamp each neighbor at the image boundary.
fn raster_sample(pixel: vec2u, subpixel: vec2f) -> vec3f {
    let pos = vec2f(pixel)+subpixel-vec2f(0.5);
    return raster_sample_position(pos);
}
fn raster_sample_position(pos: vec2f) -> vec3f {
    let hi = vec2i(u.viewport.xy)-vec2i(1);
    let bounded = clamp(pos,vec2f(0.0),vec2f(hi));
    let base = vec2i(floor(bounded));
    let f = fract(bounded);
    let a = textureLoad(raster_background,clamp(base,vec2i(0),hi),0).xyz;
    let b = textureLoad(raster_background,clamp(base+vec2i(1,0),vec2i(0),hi),0).xyz;
    let c = textureLoad(raster_background,clamp(base+vec2i(0,1),vec2i(0),hi),0).xyz;
    let d = textureLoad(raster_background,clamp(base+vec2i(1,1),vec2i(0),hi),0).xyz;
    return mix(mix(a,b,f.x),mix(c,d,f.x),f.y);
}
fn background_radiance(ray: Ray) -> vec3f {
    if (hybrid.w != 0u && abs(ray.d.z) > 1.0e-12) {
        let t = -ray.o.z/ray.d.z;
        if (t > EPS) {
            let pos = ray.o+ray.d*t;
            let pixel = vec2f(f32(u.viewport.x)+(pos.x-0.8)*f32(u.viewport.y),
                              (0.5-pos.y)*f32(u.viewport.y));
            if (all(pixel >= vec2f(0.0)) && all(pixel < vec2f(u.viewport.xy))) {
                return raster_sample_position(pixel-vec2f(0.5));
            }
        }
    }
    if (hybrid.w != 0u) { return vec3f(0.0); }
    return sky_radiance(ray.d);
}
// mode 0: original Monte Carlo estimator; 1/2: deterministic delta-transport
// control variates (transmission / first reflection), used only by the display filter.
@group(0) @binding(16) var optical_guide: texture_storage_2d<rgba16float, write>;
fn trace_path(pixel: vec2u, subpixel: vec2f, first_fresnel: f32, rng: ptr<function,u32>, guide_mode: u32) -> PathContribution {
    var ray = camera_ray(pixel,subpixel);
    // Reference scene geometry lies behind glass; pose changes XY only. The
    // actual subpixel ray hits the SDF, with no forced center reflection.
    let primary = primary_glass_hit(ray,FAR);
    // The raster texel already integrates background coverage; reuse that pixel
    // for a glass miss, avoiding a second spatial filter confined to the ROI.
    if (primary.t >= FAR) {
        return PathContribution(raster_sample(pixel,vec2f(0.5))+ui_emission_segment(ray.o,ray.d,FAR),vec3f(0.0));
    }
    var throughput = vec3f(1.0);
    var result = PathContribution(vec3f(0.0),vec3f(0.0));
    var medium = false; var sigma = vec3f(0.0); var previous_diffuse = false;
    var diffuse_origin = ray.o;
    var primary_glass = false; var reflected_segment = false;
    var bounce = 0u; var sheet_steps = 0u;
    loop {
        if (bounce >= min(u.viewport.w,12u)) { break; }
        var hit = primary;
        if (bounce != 0u) { hit = trace(ray,FAR); }
        // Accumulate at the crossing, before attenuation over the rest of this segment.
        let ui_light = ui_emission_segment(ray.o,ray.d,hit.t);
        if (any(ui_light > vec3f(0.0)) && !(guide_mode == 2u && bounce == 0u)) {
            let light_t = (ui_material.position.z-ray.o.z)/ray.d.z;
            var light_throughput = throughput;
            if (medium) { light_throughput *= exp(-sigma*light_t); }
            else if (hybrid.w == 0u) { light_throughput *= integrate_fog(ray,light_t).w; }
            let contribution = light_throughput*ui_light;
            if (reflected_segment) { result.reflected += contribution; }
            else { result.transmitted += contribution; }
        }
        // Glass Beer absorption and participating fog are independent. The fog
        // volume is skipped inside the solid even if a custom bound overlaps it.
        if (!medium && hybrid.w == 0u) {
            let fog = integrate_fog(ray,hit.t);
            let contribution = throughput*fog.xyz*select(1.0,0.0,guide_mode == 2u && bounce == 0u);
            if (reflected_segment) { result.reflected += contribution; }
            else { result.transmitted += contribution; }
            throughput *= fog.w;
        }
        if (hit.id == 0xffffffffu) {
            let contribution = throughput*background_radiance(ray);
            if (reflected_segment) { result.reflected += contribution; }
            else { result.transmitted += contribution; }
            break;
        }
        if (medium) { throughput *= exp(-sigma*min(hit.t,1.0e6)); }
        let p = primitives[hit.id];
        if (p.data.y >= arrayLength(&materials)) { break; }
        let m = materials[p.data.y]; let pos = ray.o+hit.t*ray.d;
        if (p.data.x == 1u && p.b.w == 1.0) {
            if (sheet_steps >= 1024u) { break; }
            let opacity = clamp(m.emission.w,0.0,1.0);
            let contribution = throughput*max(m.emission.xyz,vec3f(0.0))*opacity;
            if (reflected_segment) { result.reflected += contribution; }
            else { result.transmitted += contribution; }
            throughput *= 1.0-opacity;
            if (opacity >= 1.0) { break; }
            sheet_steps++;
            // Integrate the small continuation interval after applying opacity.
            if (medium) { throughput *= exp(-sigma*SHEET_EPS); }
            else if (hybrid.w == 0u) {
                let fog = integrate_fog(Ray(pos,ray.d),SHEET_EPS);
                let skipped = throughput*fog.xyz;
                if (reflected_segment) { result.reflected += skipped; }
                else { result.transmitted += skipped; }
                throughput *= fog.w;
            }
            ray.o = sheet_origin(pos,ray.d,p.a.z);
            continue;
        }
        let ui_glass = (p.data.x == 2u || p.data.x == 3u) && (p.data.w == 3000u || p.data.w == 3001u);
        if (bounce == 0u) { primary_glass = ui_glass; }
        let front = dot(ray.d,hit.n) < 0.0; let n = select(-hit.n,hit.n,front);
        // Suppress only a hit covered by the preceding diffuse bounce's emitter sampler.
        let sampled_hit = previous_diffuse && p.data.z != 0u && sampleable_sphere(diffuse_origin,p.a);
        if (!sampled_hit) {
            let contribution = throughput*max(m.emission.xyz,vec3f(0.0));
            if (reflected_segment) { result.reflected += contribution; }
            else { result.transmitted += contribution; }
        }
        let base = clamp(m.base.xyz,vec3f(0.0),vec3f(1.0));
        let transmission = clamp(m.optical.y,0.0,1.0); let metallic = clamp(m.optical.x,0.0,1.0);
        let choice = random(rng);
        previous_diffuse = false;
        // Emissive sheets/fog above stay exact. Opaque indirect lighting is left
        // in the residual, rather than inventing a noisy auxiliary feature.
        if (guide_mode != 0u && transmission <= 0.0) { break; }
        if (choice < transmission || guide_mode != 0u) {
            if (guide_mode != 0u) { throughput *= transmission; }
            let ior = clamp(m.optical.z,1.001,3.0); let eta = select(ior,1.0/ior,front);
            let cosi = clamp(-dot(ray.d,n),0.0,1.0); let sin2 = eta*eta*(1.0-cosi*cosi);
            let fresnel = glass_fresnel(ior,cosi,m.optical.w);
            if (sin2 >= 1.0) {
                if (guide_mode == 2u && bounce == 0u) { break; }
                if (ui_glass) { reflected_segment = true; }
                ray.d = reflect(ray.d,n); ray.o = pos+n*EPS*4.0;
            } else {
                var fresnel_choice = first_fresnel;
                if (bounce != 0u || !primary_glass) { fresnel_choice = random(rng); }
                if (guide_mode != 0u) {
                    let reflection = guide_mode == 2u && bounce == 0u;
                    throughput *= select(1.0-fresnel,fresnel,reflection);
                    fresnel_choice = select(1.0,-1.0,reflection);
                }
                if (fresnel_choice < fresnel) {
                    if (ui_glass) { reflected_segment = true; }
                    let roughness = select(0.0,clamp(m.base.w,0.0,1.0),guide_mode == 0u);
                    let reflected = glass_reflection(ray.d,n,roughness,rng);
                    if (reflected.w <= 0.0) { break; }
                    ray.d = reflected.xyz; ray.o = pos+n*EPS*4.0; throughput *= reflected.w;
                } else {
                    let snell = safe_normal(eta*ray.d+(eta*cosi-sqrt(max(0.0,1.0-sin2)))*n,-n);
                    ray.d = snell;
                    ray.o = pos-n*EPS*4.0; medium = front;
                    sigma = select(vec3f(0.0),clamp(m.absorption.xyz,vec3f(0.0),vec3f(1.0e4)),front);
                }
            }
        } else if (random(rng) < metallic) {
            // Rough reflection is a direction blend, not a microfacet BRDF.
            let mirror = reflect(ray.d,n); let rough = clamp(m.base.w,0.0,1.0);
            ray.d = safe_normal(mix(mirror,cosine_dir(n,rng),rough*rough),n);
            ray.o = pos+n*EPS*4.0; throughput *= base;
        } else {
            let contribution = throughput*direct_light(pos,n,base,rng);
            if (reflected_segment) { result.reflected += contribution; }
            else { result.transmitted += contribution; }
            ray.d = cosine_dir(n,rng); ray.o = pos+n*EPS*4.0; throughput *= base;
            previous_diffuse = true; diffuse_origin = ray.o;
        }
        // Preserve the expected continuation weight for this finite-bounce estimator.
        if (guide_mode == 0u && u.quality.y > 0.0 && bounce+1u >= u32(u.quality.y) && bounce+1u < min(u.viewport.w,12u)) {
            let w = max(throughput.x,max(throughput.y,throughput.z));
            if (w <= 0.0) { break; }
            let survival = mix(clamp(w,0.05,0.95),1.0,clamp(u.reuse.w,0.0,1.0));
            if (survival < 1.0 && random(rng) >= survival) { break; }
            throughput /= survival;
        }
        bounce++;
    }
    result.transmitted = select(vec3f(0.0),max(result.transmitted,vec3f(0.0)),all(abs(result.transmitted) < vec3f(1.0e30)));
    result.reflected = select(vec3f(0.0),max(result.reflected,vec3f(0.0)),all(abs(result.reflected) < vec3f(1.0e30)));
    return result;
}
fn avalanche(value: u32) -> u32 {
    var x = value;
    x = (x ^ (x >> 16u))*0x7feb352du;
    x = (x ^ (x >> 15u))*0x846ca68bu;
    return x ^ (x >> 16u);
}
// Reuses the second display scratch. No additional image allocation or history
// format change; static denoiser toggles retain their original sample histories.
@compute @workgroup_size(8,8,1)
fn build_optical_guide(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x >= u.viewport.x || gid.y >= u.viewport.y) { return; }
    let pixel = gid.xy;
    let primary = primary_glass_hit(camera_ray(pixel,vec2f(0.5)),FAR);
    var value = raster_sample(pixel,vec2f(0.5));
    if (primary.t < FAR) {
        var seed = 0u;
        let transmitted = trace_path(pixel,vec2f(0.5),1.0,&seed,1u);
        let reflected = trace_path(pixel,vec2f(0.5),0.0,&seed,2u);
        value = transmitted.transmitted+transmitted.reflected+reflected.transmitted+reflected.reflected;
    }
    textureStore(optical_guide,vec2i(pixel),vec4f(clamp(value,vec3f(0.0),vec3f(65504.0)),1.0));
}
fn guide_normal(g: vec4f) -> vec3f {
    return vec3f(g.xy,sqrt(max(0.0,1.0-dot(g.xy,g.xy))));
}
fn guide_matches(a: vec4f, b: vec4f) -> bool {
    if (!all(abs(a) < vec4f(1.0e30)) || !all(abs(b) < vec4f(1.0e30))) { return false; }
    if (a.w == 0.0 && b.w == 0.0) { return true; }
    if (a.w <= 0.0 || a.w != b.w || a.z <= 0.0 || b.z <= 0.0) { return false; }
    return abs(a.z-b.z) <= u.reuse.y*max(1.0,a.z) && dot(guide_normal(a),guide_normal(b)) >= u.reuse.z;
}
fn valid_history(old: vec4f) -> bool {
    return all(abs(old) < vec4f(1.0e30)) && all(old.xyz >= vec3f(0.0)) && old.w > 0.0;
}
fn sample_batch(pixel: vec2u, pixel_budget: u32, lane: u32, seed: u32, phase: f32) -> PathContribution {
    var columns = 1u;
    if (pixel_budget >= 4u) {
        for (var candidate = 2u; candidate*candidate <= pixel_budget; candidate++) {
            if (pixel_budget % candidate == 0u) { columns = candidate; }
        }
    }
    let rows = pixel_budget/columns;
    var sum = PathContribution(vec3f(0.0),vec3f(0.0));
    for (var i = lane; i < pixel_budget; i += GLASS_PATH_LANES) {
        var path_rng = avalanche(seed ^ avalanche(i + 0x9e3779b9u));
        let rng = &path_rng;
        var subpixel = vec2f(random(rng),random(rng));
        if (pixel_budget >= 4u) {
            let cell = vec2f(f32(i % columns),f32(i / columns));
            subpixel = min((cell+subpixel)/vec2f(f32(columns),f32(rows)),vec2f(0.99999994));
        }
        let first_fresnel = fract(phase+f32(i)/f32(pixel_budget));
        let contribution = trace_path(pixel,subpixel,first_fresnel,rng,0u);
        sum.transmitted += contribution.transmitted;
        sum.reflected += contribution.reflected;
    }
    return sum;
}
fn accumulate(sum: vec3f, budget: u32, old: vec4f, compatible: bool, paired_history: bool) -> vec4f {
    let count = f32(budget);
    var average = sum/count;
    var weight = count;
    if (paired_history && u.temporal.y == 1u && u.viewport.z != 0u) {
        average = (old.xyz*old.w+sum)/(old.w+count);
        weight = old.w+count;
    } else if (paired_history && u.temporal.y == 2u && compatible) {
        let oldWeight = min(old.w,f32(u.temporal.z))*clamp(u.reuse.x,0.0,1.0);
        average = (old.xyz*oldWeight+sum)/(oldWeight+count);
        weight = min(oldWeight+count,f32(u.temporal.z));
    }
    return vec4f(average,weight);
}
// Seed the new output pair without touching the previous history or tracing rays.
@compute @workgroup_size(8,8,1)
fn seed_background(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x >= u.viewport.x || gid.y >= u.viewport.y) { return; }
    let pixel = vec2i(gid.xy);
    let ray = camera_ray(gid.xy,vec2f(0.5));
    let emission = ui_emission_segment(ray.o,ray.d,FAR);
    textureStore(output,pixel,vec4f(textureLoad(raster_background,pixel,0).xyz+emission,0.0));
    textureStore(reflection_output,pixel,vec4f(0.0));
    textureStore(guide_output,pixel,vec4f(0.0));
}
var<workgroup> transmitted_lanes: array<vec3f,GLASS_PATH_LANES>;
var<workgroup> reflected_lanes: array<vec3f,GLASS_PATH_LANES>;

@compute @workgroup_size(GLASS_PATH_LANES,1,1)
fn main(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) lane: u32) {
    let pixel = group.xy+hybrid.yz;
    // This exit depends only on workgroup-uniform inputs.
    if (pixel.x >= u.viewport.x || pixel.y >= u.viewport.y || hybrid.x >= u.counts.x) { return; }
    let pixel_budget = u32(clamp(u.quality.x,1.0,512.0));
    let seed = avalanche(pixel.x ^ avalanche(pixel.y ^ avalanche(u.temporal.x)));
    var phase_rng = seed;
    let phase = random(&phase_rng);
    let lane_sum = sample_batch(pixel,pixel_budget,lane,seed,phase);
    transmitted_lanes[lane] = lane_sum.transmitted;
    reflected_lanes[lane] = lane_sum.reflected;
    workgroupBarrier();
    for (var stride = GLASS_PATH_LANES/2u; stride > 0u; stride /= 2u) {
        if (lane < stride) {
            transmitted_lanes[lane] += transmitted_lanes[lane+stride];
            reflected_lanes[lane] += reflected_lanes[lane+stride];
        }
        workgroupBarrier();
    }
    if (lane == 0u) {
        let sum = PathContribution(transmitted_lanes[0],reflected_lanes[0]);
        let ray = camera_ray(pixel,vec2f(0.5));
        let hit = primary_glass_hit(ray,FAR);
        var guide = vec4f(0.0);
        if (hit.t < FAR) {
            let n = select(-hit.n,hit.n,dot(ray.d,hit.n) < 0.0);
            guide = vec4f(n.xy,hit.t,f32(primitives[hit.id].data.w));
        }
        // Keep all N samples at silhouette pixels, including real subpixel hits
        // whose pixel center misses, and misses that contribute the raster texel.
        textureStore(guide_output,vec2i(pixel),guide);
        let base_old = textureLoad(history,vec2i(pixel),0);
        let reflection_old = textureLoad(reflection_history,vec2i(pixel),0);
        // Both components share the same camera samples and must retire together.
        let paired_history = valid_history(base_old) && valid_history(reflection_old) && base_old.w == reflection_old.w;
        var compatible = false;
        if (u.temporal.y == 2u && u.temporal.w != 0u) {
            compatible = guide_matches(guide,textureLoad(guide_previous,vec2i(pixel),0));
        }
        textureStore(output,vec2i(pixel),accumulate(sum.transmitted,pixel_budget,base_old,compatible,paired_history));
        textureStore(reflection_output,vec2i(pixel),accumulate(sum.reflected,pixel_budget,reflection_old,compatible,paired_history));
    }
}
