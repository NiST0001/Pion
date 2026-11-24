// SPDX-License-Identifier: MIT
struct Uniforms {
    viewport: vec4u,
    look: vec4f,
    background: vec4f,
    counts: vec4u,
    reserved0: array<vec4u,2>,
    quality: vec4f,
    reserved1: vec4u,
    post: vec4f,
    fog_min: vec4f,
    fog_size: vec4f,
}
@group(0) @binding(0) var<uniform> u: Uniforms;
// Glass-only inputs: T+R with an optics key in alpha, unchanged surface guide, and R.
// 0 = protected bevel/mixed footprint, 1 = exterior, 2..5 = flat structural owner.
// 6..69 = flat chat owners; 3100..3163 are their frame-local guide IDs.
// Negative keys are also protected: [-2,-1] = joined rail coverage, -3 = veto.
@group(0) @binding(1) var hdr: texture_2d<f32>;
@group(0) @binding(2) var guide: texture_2d<f32>;
@group(0) @binding(3) var reflection: texture_2d<f32>;
struct VertexOut { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let p = vec2f(f32((index << 1u) & 2u),f32(index & 2u));
    var out: VertexOut;
    out.position = vec4f(p.x*2.0-1.0,1.0-p.y*2.0,0.0,1.0);
    out.uv = p; return out;
}
fn hdr_load(p: vec2i, last: vec2i) -> vec4f {
    return textureLoad(hdr,clamp(p,vec2i(0),last),0);
}
struct Bilinear {
    lo: vec2i,
    hi: vec2i,
    f: vec2f,
}
fn bilinear_at(p: vec2f, last: vec2i) -> Bilinear {
    // Clamp in texel-center space. At zero weight, collapse the unused donor
    // onto its contributing counterpart before comparing metadata.
    let q = clamp(p,vec2f(0.0),vec2f(last));
    return Bilinear(vec2i(floor(q)),vec2i(ceil(q)),fract(q));
}
fn bilinear_rgb(a: vec3f, b: vec3f, c: vec3f, d: vec3f, f: vec2f) -> vec3f {
    return mix(mix(a,b,f.x),mix(c,d,f.x),f.y);
}
fn hdr_sample(p: vec2f, last: vec2i) -> vec4f {
    let tap = bilinear_at(p,last);
    let a = textureLoad(hdr,tap.lo,0);
    let b = textureLoad(hdr,vec2i(tap.hi.x,tap.lo.y),0);
    let c = textureLoad(hdr,vec2i(tap.lo.x,tap.hi.y),0);
    let d = textureLoad(hdr,tap.hi,0);
    let key = select(0.0,a.w,all(vec3f(b.w,c.w,d.w) == vec3f(a.w)));
    // Base scale reconstruction mixes RGB normally; the key remains categorical.
    return vec4f(bilinear_rgb(a.xyz,b.xyz,c.xyz,d.xyz,tap.f),key);
}
fn srgb(x: vec3f) -> vec3f {
    return select(1.055*pow(x,vec3f(1.0/2.4))-vec3f(0.055),12.92*x,x <= vec3f(0.0031308));
}
fn tone_exposed(exposed: vec3f) -> vec3f {
    let c = clamp(exposed,vec3f(0.0),vec3f(1.0e6));
    // SDR media is already display-referred. Its decoded linear radiance,
    // including glass and emitter light, shares this transform.
    if ((u.counts.w & 2u) != 0u) { return min(c,vec3f(1.0)); }
    return clamp((c*(2.51*c+vec3f(0.03)))/(c*(2.43*c+vec3f(0.59))+vec3f(0.14)),vec3f(0.0),vec3f(1.0));
}
fn tone(c_in: vec3f) -> vec3f { return tone_exposed(c_in*max(u.look.x,0.0)); }

fn filtered_glass_exposed(exposed: vec3f, center: vec3f, filtered: vec3f) -> vec3f {
    // Lift only the glass filter's changed channels to exposed linear light.
    // Unchanged channels retain their original radiance, including clipped HDR.
    if (all(center == filtered)) { return exposed; }
    var recovered = filtered;
    if ((u.counts.w & 2u) == 0u) {
        // Positive root of the rational tone curve; rationalize near black.
        let a = 2.51-2.43*filtered;
        let b = 0.03-0.59*filtered;
        let k = 0.14*filtered;
        let root = sqrt(b*b+4.0*a*k);
        recovered = select((root-b)/(2.0*a),2.0*k/max(root+b,vec3f(1.0e-7)),b >= vec3f(0.0));
    }
    return select(recovered,exposed,center == filtered);
}
fn compatible_color(sampled: vec4f, key: f32, center: vec3f) -> vec3f {
    // Drop the entire tap on mismatch: even a fractional donor must agree.
    // Substitute the original center to retain the filter's weight budget.
    if (sampled.w != key) { return center; }
    return tone(sampled.xyz);
}
fn display_color(p: vec2f, last: vec2i, key: f32, center: vec3f) -> vec3f {
    return compatible_color(hdr_sample(p,last),key,center);
}
fn luma(c: vec3f) -> f32 { return dot(c,vec3f(0.2126,0.7152,0.0722)); }
fn sharpened(center: vec3f, original: vec3f, n: vec3f, s: vec3f, e: vec3f, w: vec3f) -> vec3f {
    let amount = clamp(u.quality.z,0.0,10.0);
    if (!(amount > 0.0)) { return center; }
    let light = luma(center);
    if (!(light > 1.0e-7)) { return center; }
    // Detail is the original tone-mapped center minus its raw cardinal mean;
    // output starts at the AA center. Noise is detail too, not denoised here.
    let source_light = luma(original);
    let ln = luma(n); let ls = luma(s); let le = luma(e); let lw = luma(w);
    let detail = source_light-(ln+ls+le+lw)*0.25;
    let local_range = max(source_light,max(max(ln,ls),max(le,lw)))-min(source_light,min(min(ln,ls),min(le,lw)));
    let peak = max(center.r,max(center.g,center.b));
    // One RGB scale retains hue. Brightening is limited by both channel
    // headroom and local contrast; darkening is limited to 20% of light.
    let bright_room = min(light*max(1.0-peak,0.0)/max(peak,1.0e-7),0.5*local_range);
    let room = select(light*0.2,bright_room,detail > 0.0);
    if (!(room > 0.0) || !(abs(detail) > 0.0)) { return center; }
    let magnitude = amount*abs(detail);
    let change = sign(detail)*room*magnitude/(room+magnitude);
    return clamp(center*(1.0+change/light),vec3f(0.0),vec3f(1.0));
}
fn antialias(p: vec2f, last: vec2i, key: f32, center: vec3f, n: vec3f, s: vec3f, e: vec3f, w: vec3f) -> vec3f {
    let strength = clamp(u.quality.w,0.0,1.0);
    if (u.post.w < 0.5 || strength <= 0.0) { return center; }
    let lc = luma(center); let ln = luma(n); let ls = luma(s); let le = luma(e); let lw = luma(w);
    let range = max(lc,max(max(ln,ls),max(le,lw)))-min(lc,min(min(ln,ls),min(le,lw)));
    if (range < clamp(u.post.y,0.01,0.25)) { return center; }
    // Estimate the normal from opposite luminances; filter along its perpendicular.
    let normal = vec2f(le-lw,ls-ln);
    let magnitude = length(normal);
    if (magnitude < 1.0e-5) {
        // Symmetric one-pixel features have contrast but no stable direction.
        return clamp(mix(center,(n+s+e+w)*0.25,strength*0.125),vec3f(0.0),vec3f(1.0));
    }
    let tangent = vec2f(-normal.y,normal.x)/magnitude;
    let offset = tangent*clamp(u.post.z,0.5,2.0)*0.5;
    let filtered = (display_color(p-offset,last,key,center)+display_color(p+offset,last,key,center))*0.5;
    return clamp(mix(center,filtered,strength),vec3f(0.0),vec3f(1.0));
}
fn mask_load(p: vec2i, id: f32) -> f32 {
    let q = clamp(p,vec2i(0),vec2i(textureDimensions(guide))-vec2i(1));
    return select(0.0,1.0,textureLoad(guide,q,0).w == id);
}
fn mask_bilinear(uv: vec2f, id: f32) -> f32 {
    let p = uv*vec2f(textureDimensions(guide))-vec2f(0.5); let b = vec2i(floor(p)); let f = fract(p);
    return mix(mix(mask_load(b,id),mask_load(b+vec2i(1,0),id),f.x),mix(mask_load(b+vec2i(0,1),id),mask_load(b+vec2i(1,1),id),f.x),f.y);
}
fn glass_mask(uv: vec2f, id: f32) -> f32 {
    if (u.post.w < 0.5 || u.quality.w <= 0.0) {
        return mask_load(vec2i(uv*vec2f(textureDimensions(guide))),id);
    }
    // Screen-space guide approximation, restricted to this material's ID.
    let d = 0.5/vec2f(textureDimensions(guide));
    let coverage = (mask_bilinear(uv+vec2f(-d.x,-d.y),id)+mask_bilinear(uv+vec2f(d.x,-d.y),id)+
                    mask_bilinear(uv+vec2f(-d.x,d.y),id)+mask_bilinear(uv+d,id))*0.25;
    let nearest = mask_load(vec2i(uv*vec2f(textureDimensions(guide))),id);
    return mix(nearest,coverage,clamp(u.quality.w,0.0,1.0));
}
fn reflected_color(p: vec2f, last: vec2i, native_pixel: bool) -> vec3f {
    if (native_pixel) { return textureLoad(reflection,vec2i(p),0).xyz; }
    // R shares the optics extent and must use the same reconstruction as T+R.
    let tap = bilinear_at(p,last);
    let a = textureLoad(reflection,tap.lo,0).xyz;
    let b = textureLoad(reflection,vec2i(tap.hi.x,tap.lo.y),0).xyz;
    let c = textureLoad(reflection,vec2i(tap.lo.x,tap.hi.y),0).xyz;
    let d = textureLoad(reflection,tap.hi,0).xyz;
    return bilinear_rgb(a,b,c,d,tap.f);
}
fn is_coat_seam(key: f32) -> bool { return key <= -1.0 && key >= -2.0; }
fn coat_donor(q: vec2i, key: f32) -> f32 {
    if (key == -3.0) { return -1.0; }
    if (is_coat_seam(key)) { return -1.0-key; }
    let id = textureLoad(guide,q,0).w;
    if (id == 3002.0) { return 1.0; }
    if (id == 3003.0) { return 0.0; }
    return -1.0;
}
fn seam_rail_weight(p: vec2f, last: vec2i, key: f32, native_pixel: bool) -> f32 {
    // -1: no join in this footprint; -2: an incompatible donor vetoed it.
    if (native_pixel) {
        if (is_coat_seam(key)) { return -1.0-key; }
        return select(-1.0,-2.0,key == -3.0);
    }
    if (key > 0.0) { return -1.0; }
    let tap = bilinear_at(p,last);
    let bq = vec2i(tap.hi.x,tap.lo.y);
    let cq = vec2i(tap.lo.x,tap.hi.y);
    let a = textureLoad(hdr,tap.lo,0).w;
    let b = textureLoad(hdr,bq,0).w;
    let c = textureLoad(hdr,cq,0).w;
    let d = textureLoad(hdr,tap.hi,0).w;
    if (any(vec4f(a,b,c,d) == vec4f(-3.0))) { return -2.0; }
    if (!(is_coat_seam(a) || is_coat_seam(b) || is_coat_seam(c) || is_coat_seam(d))) { return -1.0; }
    let weights = vec4f(coat_donor(tap.lo,a),coat_donor(bq,b),coat_donor(cq,c),coat_donor(tap.hi,d));
    if (any(weights < vec4f(0.0))) { return -2.0; }
    return mix(mix(weights.x,weights.y,tap.f.x),mix(weights.z,weights.w,tap.f.x),tap.f.y);
}
struct DisplayCore {
    dark: vec3f,
    lit: vec3f,
    exposed: vec3f,
    tab: vec3f,
    coverage: f32,
}
fn compose_coating(front: DisplayCore, reflected: vec3f, tint: vec3f, alpha: f32) -> vec3f {
    let incident = reflected*max(u.look.x,0.0)+front.exposed;
    let dark = clamp(mix(front.dark,tone_exposed(incident)+tint,alpha),vec3f(0.0),vec3f(1.0));
    if (front.coverage <= 0.0) { return dark; }
    let lit = clamp(mix(front.lit,tone_exposed(incident+front.tab)+tint,alpha),vec3f(0.0),vec3f(1.0));
    return mix(dark,lit,front.coverage);
}
fn coat(front: DisplayCore, uv: vec2f, p: vec2f, last: vec2i, key: f32, native_pixel: bool) -> vec3f {
    let mapped = mix(front.dark,front.lit,front.coverage);
    let guide_p = clamp(vec2i(uv*vec2f(textureDimensions(guide))),vec2i(0),vec2i(textureDimensions(guide))-vec2i(1));
    let id = textureLoad(guide,guide_p,0).w;
    if (id >= 3100.0 && id < 3164.0) {
        let coating = bitcast<vec4f>(u.reserved0[0]);
        let opacity = clamp(coating.a,0.0,1.0);
        if (opacity <= 0.0) { return mapped; }
        let alpha = opacity*opacity*glass_mask(uv,id);
        let tint = clamp(coating.rgb,vec3f(0.0),vec3f(1.0))*0.08;
        let reflected = max(reflected_color(p,last,native_pixel),vec3f(0.0));
        return compose_coating(front,reflected,tint,alpha);
    }
    if (id != 3000.0 && id != 3001.0 && id != 3002.0 && id != 3003.0) { return mapped; }
    let appearance = ui_style.appearances[u32(id)-3000u];
    let opacity = clamp(appearance.coating.a,0.0,1.0);
    if (appearance.optical.w <= 0.0) { return mapped; }
    var rail_weight = -2.0;
    if (id >= 3002.0) {
        let peer = ui_style.appearances[select(2u,3u,id == 3002.0)];
        if (peer.optical.w > 0.0 && (opacity > 0.0 || peer.coating.a > 0.0)) {
            rail_weight = seam_rail_weight(p,last,key,native_pixel);
        }
    }
    let soft = u.post.w >= 0.5 && u.quality.w > 0.0;
    var alpha: f32;
    var tint: vec3f;
    if (rail_weight >= 0.0) {
        let rail = ui_style.appearances[2].coating;
        let bar = ui_style.appearances[3].coating;
        let op = clamp(vec2f(rail.a,bar.a),vec2f(0.0),vec2f(1.0));
        let weights = vec2f(rail_weight,1.0-rail_weight)*op*op;
        let total = weights.x+weights.y;
        if (total <= 0.0) { return mapped; }
        tint = mix(clamp(rail.rgb,vec3f(0.0),vec3f(1.0)),clamp(bar.rgb,vec3f(0.0),vec3f(1.0)),weights.y/total)*0.08;
        // The internal boundary divides material weights, never glass vs air.
        // Keep ordinary screen-space softness at the pair's outer contour.
        alpha = total;
        if (soft) { alpha *= min(1.0,glass_mask(uv,3002.0)+glass_mask(uv,3003.0)); }
    } else {
        if (opacity <= 0.0) { return mapped; }
        var mask = glass_mask(uv,id);
        if (soft && rail_weight == -1.0 && mask < 1.0 &&
            (is_coat_seam(hdr_load(guide_p-vec2i(1,0),last).w) || is_coat_seam(hdr_load(guide_p+vec2i(1,0),last).w))) {
            // Next to the seam, the screen mask may straddle its center IDs
            // even when this reconstruction footprint has only a pure coat.
            mask = min(1.0,mask+glass_mask(uv,select(3002.0,3003.0,id == 3002.0)));
        }
        alpha = opacity*opacity*mask;
        tint = clamp(appearance.coating.rgb,vec3f(0.0),vec3f(1.0))*0.08;
    }
    if (alpha <= 0.0) { return mapped; }
    let reflected = max(reflected_color(p,last,native_pixel),vec3f(0.0));
    // Coat only transmission. Preserve R and direct light in both endpoints.
    return compose_coating(front,reflected,tint,alpha);
}
@fragment fn fs_main(in: VertexOut) -> @location(0) vec4f {
    // Fullscreen UV spans the measured target, including fractional-DPI and
    // scaled optics frames. Position/UV recovers its integer dimensions
    // without magnifying cancellation in the difference of adjacent UVs.
    let uv_step = abs(vec2f(dpdx(in.uv.x),dpdy(in.uv.y)));
    let pixel_step = abs(dpdy(in.position.y));
    let target_extent = vec2u(max(round(in.position.xy/max(in.uv,max(0.25*uv_step,vec2f(1.0e-8)))),vec2f(1.0)));
    let target_size = vec2f(target_extent);
    let inv_height = 1.0/target_size.y;
    let pixel_width = pixel_step*inv_height;
    let aperture = lens_light_aperture(pixel_width);
    let spot = vec2f(0.8+(in.position.x-target_size.x)*inv_height,0.5-in.position.y*inv_height);

    // Compare extents, then use a single texel-center mapping for all optics.
    let hdr_extent = textureDimensions(hdr);
    let last = vec2i(hdr_extent)-vec2i(1);
    let native_pixel = all(target_extent == hdr_extent);
    let pixel = vec2i(in.position.xy);
    var p = vec2f(pixel);
    var base: vec4f;
    if (native_pixel) { base = textureLoad(hdr,pixel,0); }
    else {
        p = in.position.xy*(vec2f(hdr_extent)/target_size)-vec2f(0.5);
        base = hdr_sample(p,last);
    }
    let base_hdr = base.xyz;
    let key = base.w;
    let center = tone(base_hdr);
    var mapped = center;
    if (key > 0.0 && (u.quality.z > 0.0 || (u.post.w >= 0.5 && u.quality.w > 0.0))) {
        var n: vec3f; var s: vec3f; var e: vec3f; var w: vec3f;
        if (native_pixel) {
            n = compatible_color(hdr_load(pixel+vec2i(0,-1),last),key,center);
            s = compatible_color(hdr_load(pixel+vec2i(0,1),last),key,center);
            e = compatible_color(hdr_load(pixel+vec2i(1,0),last),key,center);
            w = compatible_color(hdr_load(pixel+vec2i(-1,0),last),key,center);
        } else {
            n = display_color(p+vec2f(0.0,-1.0),last,key,center);
            s = display_color(p+vec2f(0.0,1.0),last,key,center);
            e = display_color(p+vec2f(1.0,0.0),last,key,center);
            w = display_color(p+vec2f(-1.0,0.0),last,key,center);
        }
        let aa_center = antialias(p,last,key,center,n,s,e,w);
        mapped = sharpened(aa_center,center,n,s,e,w);
    }
    // Direct finite coverage is composed after the spatial glass filter.
    let exposure = max(u.look.x,0.0);
    let core = lens_core(spot,pixel_width,aperture);
    let exposed_front = core.solid*exposure;
    let exposed_tab = core.tab*exposure;
    let coverage = select(0.0,core.coverage,any(exposed_tab > vec3f(0.0)));
    var lit = mapped;
    let full = any(exposed_front > vec3f(0.0));
    if (full || coverage > 0.0) {
        let glass = filtered_glass_exposed(base_hdr*exposure,center,mapped);
        if (full) { mapped = tone_exposed(glass+exposed_front); }
        lit = mapped;
        if (coverage > 0.0) { lit = tone_exposed(glass+exposed_front+exposed_tab); }
    }
    // Resolve the covered and uncovered endpoints to bounded display-linear
    // colors before area mixing. Clipping a coverage-scaled hot lamp would
    // prematurely saturate partial pixels. Encode the result only once.
    let front = DisplayCore(mapped,lit,exposed_front,exposed_tab,coverage);
    mapped = coat(front,(p+vec2f(0.5))/vec2f(hdr_extent),p,last,key,native_pixel);
    if ((u.counts.w & 1u) != 0u) { mapped = srgb(mapped); }
    return vec4f(mapped,1.0);
}
