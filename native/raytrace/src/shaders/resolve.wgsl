// SPDX-License-Identifier: MIT
override LAYERED_RESOLVE_MODE: u32 = 0u;
struct Uniforms {
    viewport: vec4u,
    look: vec4f,
    background: vec4f,
    counts: vec4u,
    reserved0: array<vec4u,2>,
    quality: vec4f,
    reserved1: vec4u,
    post: vec4f,
    glass_optics: vec4f, reserved2: vec4f,
    chat_patches: array<ChatPatch, CHAT_CAPACITY>,
    chat_poses: array<vec4u, 64>,
}
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(4) var<storage, read> primitives: array<Primitive>;
@group(0) @binding(5) var<storage, read> materials: array<Material>;
@group(0) @binding(14) var<uniform> lens_source: LensInput;
// Glass-only inputs: T+R with an optics key in alpha, surface guide, and R.
// 0 = protected bevel/mixed footprint, 1 = exterior, 2..5 = flat structural owner.
// 6..261 = flat chat owners; 3100..3355 are their frame-local guide IDs.
// Negative keys are also protected: [-2,-1] = joined rail, -3 = veto.
// [-5,-4] carries mixed Oneiron composer coverage; reflection alpha has transient coat coverage.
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
struct CardinalHdr {
    n: vec4f,
    s: vec4f,
    e: vec4f,
    w: vec4f,
}
fn native_tangent_color(p: vec2f, last: vec2i, pixel: vec2i, base: vec4f, raw: CardinalHdr, center: vec3f) -> vec3f {
    let tap = bilinear_at(p,last);
    // Reuse only the original center/cardinals on a proven 3x3 footprint.
    // Keep the original floor/ceil and fractions, including at clamps.
    if (any(tap.lo < pixel-vec2i(1)) || any(tap.hi > pixel+vec2i(1)) ||
        any(tap.lo > pixel) || any(tap.hi < pixel)) {
        return display_color(p,last,base.w,center);
    }
    let lower = tap.lo < pixel;
    let varies = tap.lo != tap.hi;
    let x = select(base,select(raw.e,raw.w,lower.x),varies.x);
    let y = select(base,select(raw.s,raw.n,lower.y),varies.y);
    if (x.w != base.w || y.w != base.w) { return center; }
    var xy = select(y.xyz,x.xyz,varies.x);
    if (all(varies)) {
        let diagonal = textureLoad(hdr,select(tap.hi,tap.lo,lower),0);
        if (diagonal.w != base.w) { return center; }
        xy = diagonal.xyz;
    }
    // Restore the original horizontal, then vertical interpolation order.
    let row = mix(select(base.xyz,x.xyz,lower.x),select(x.xyz,base.xyz,lower.x),tap.f.x);
    let peer = mix(select(y.xyz,xy,lower.x),select(xy,y.xyz,lower.x),tap.f.x);
    return tone(mix(select(row,peer,lower.y),select(peer,row,lower.y),tap.f.y));
}
fn antialias(p: vec2f, last: vec2i, base: vec4f, raw: CardinalHdr, reuse: bool,
             center: vec3f, n: vec3f, s: vec3f, e: vec3f, w: vec3f) -> vec3f {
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
    var filtered: vec3f;
    if (reuse) {
        let pixel = vec2i(p);
        filtered = (native_tangent_color(p-offset,last,pixel,base,raw,center)+
                    native_tangent_color(p+offset,last,pixel,base,raw,center))*0.5;
    } else {
        filtered = (display_color(p-offset,last,base.w,center)+display_color(p+offset,last,base.w,center))*0.5;
    }
    return clamp(mix(center,filtered,strength),vec3f(0.0),vec3f(1.0));
}
fn guide_material_id(p: vec2i) -> f32 {
    // The fraction packs independent Lower / Topbar / Foreground coverage digits.
    return floor(textureLoad(guide,p,0).w);
}
fn guide_hit(p: vec2i, id: f32) -> f32 {
    return select(0.0,1.0,guide_material_id(p) == id);
}
fn mask_load(p: vec2i, id: f32) -> f32 {
    let q = clamp(p,vec2i(0),vec2i(textureDimensions(guide))-vec2i(1));
    return guide_hit(q,id);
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
fn single_coat_mask(uv: vec2f, id: f32, pixel: vec2i, extent: vec2u, reuse: bool) -> f32 {
    if (!reuse) { return glass_mask(uv,id); }
    // id was read at the same nearest texel. With AA, share that center
    // and the cardinals across the four original bilinear footprints.
    if (u.post.w < 0.5 || u.quality.w <= 0.0) { return 1.0; }
    if (any(pixel <= vec2i(0)) || any(pixel >= vec2i(extent)-vec2i(1))) { return glass_mask(uv,id); }
    let size = vec2f(extent);
    let d = 0.5/size;
    let lo = (uv-d)*size-vec2f(0.5);
    let hi = (uv+d)*size-vec2f(0.5);
    let p = vec2f(pixel);
    // UV normalization can round even at native size (e.g. odd extents).
    // Prove the original floors and keep their actual, unrounded fractions.
    if (!all(lo >= p-vec2f(1.0)) || !all(lo < p) || !all(hi >= p) || !all(hi < p+vec2f(1.0))) {
        return glass_mask(uv,id);
    }
    let a = fract(lo);
    let b = fract(hi);
    let nw = guide_hit(pixel+vec2i(-1,-1),id);
    let n  = guide_hit(pixel+vec2i( 0,-1),id);
    let ne = guide_hit(pixel+vec2i( 1,-1),id);
    let w  = guide_hit(pixel+vec2i(-1, 0),id);
    let e  = guide_hit(pixel+vec2i( 1, 0),id);
    let sw = guide_hit(pixel+vec2i(-1, 1),id);
    let s  = guide_hit(pixel+vec2i( 0, 1),id);
    let se = guide_hit(pixel+vec2i( 1, 1),id);
    let ml = mix(w,1.0,a.x);
    let mr = mix(1.0,e,b.x);
    let tl = mix(mix(nw,n,a.x),ml,a.y);
    let tr = mix(mix(n,ne,b.x),mr,a.y);
    let bl = mix(ml,mix(sw,s,a.x),b.y);
    let br = mix(mr,mix(s,se,b.x),b.y);
    return mix(1.0,(tl+tr+bl+br)*0.25,clamp(u.quality.w,0.0,1.0));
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
    let id = guide_material_id(q);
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
fn composer_coat_donor(q: vec2i, key: f32) -> vec3f {
    if (key <= COMPOSER_MIX) {
        return vec3f(COMPOSER_MIX - key, textureLoad(reflection,q,0).a, 1.0);
    }
    let id = guide_material_id(q);
    if (id == 3000.0) { return vec3f(1.0,0.0,1.0); }
    if (id >= f32(CHAT_GUIDE_BASE) && id < f32(CHAT_GUIDE_BASE + CHAT_CAPACITY)) {
        let material = f32(chat_packed_pose(u32(id) - CHAT_GUIDE_BASE) >> 24u);
        return vec3f(0.0, select(1.0, 0.0, chat_neutral_frost(material)), 0.0);
    }
    if (id >= 3001.0 && id <= 3003.0) { return vec3f(0.0,0.0,-1.0); }
    return vec3f(0.0);
}
fn composer_coat_weights(p: vec2f, last: vec2i, key: f32, native_pixel: bool, native_alpha: f32) -> vec2f {
    if (native_pixel) {
        if (key <= COMPOSER_MIX) { return vec2f(COMPOSER_MIX-key,native_alpha); }
        return vec2f(-1.0);
    }
    if (key > 0.0 || ui_style.appearances[0].extra.z != 1.0 || ui_style.appearances[0].optical.w <= 0.0) {
        return vec2f(-1.0);
    }
    let tap = bilinear_at(p,last);
    let bq = vec2i(tap.hi.x,tap.lo.y);
    let cq = vec2i(tap.lo.x,tap.hi.y);
    let a = composer_coat_donor(tap.lo,textureLoad(hdr,tap.lo,0).w);
    let b = composer_coat_donor(bq,textureLoad(hdr,bq,0).w);
    let c = composer_coat_donor(cq,textureLoad(hdr,cq,0).w);
    let d = composer_coat_donor(tap.hi,textureLoad(hdr,tap.hi,0).w);
    let donor = vec4f(a.z,b.z,c.z,d.z);
    if (any(donor < vec4f(0.0)) || !any(donor > vec4f(0.0))) { return vec2f(-1.0); }
    return mix(mix(a.xy,b.xy,tap.f.x),mix(c.xy,d.xy,tap.f.x),tap.f.y);
}
fn coat(front: DisplayCore, uv: vec2f, p: vec2f, last: vec2i, key: f32, native_pixel: bool, reuse: bool) -> vec3f {
    let mapped = mix(front.dark,front.lit,front.coverage);
    let guide_extent = textureDimensions(guide);
    let guide_p = clamp(vec2i(uv*vec2f(guide_extent)),vec2i(0),vec2i(guide_extent)-vec2i(1));
    let id = guide_material_id(guide_p);
    var mixed_reflection = vec4f(0.0);
    if (native_pixel && key <= COMPOSER_MIX) {
        // R is allocated at the HDR extent; both native uses address vec2i(p).
        mixed_reflection = textureLoad(reflection,vec2i(p),0);
    }
    let visible = composer_coat_weights(p,last,key,native_pixel,mixed_reflection.a);
    if (visible.x >= 0.0) {
        // The center guide still reports picking depth/normal, but its ID
        // cannot stretch a bubble or front menu tint over other owners' taps.
        let composer = ui_style.appearances[0].coating;
        let chat = bitcast<vec4f>(u.reserved0[0]);
        let op = clamp(vec2f(composer.a,chat.a),vec2f(0.0),vec2f(1.0));
        let weights = visible*op*op;
        let total = weights.x+weights.y;
        if (total <= 0.0) { return mapped; }
        let tint = (weights.x*composer.rgb+weights.y*chat.rgb)*(0.08/total);
        var reflected = mixed_reflection.xyz;
        if (!native_pixel) { reflected = reflected_color(p,last,native_pixel); }
        return compose_coating(front,max(reflected,vec3f(0.0)),tint,min(1.0,total));
    }
    let reuse_center = reuse && key > 1.0 && all(guide_extent == vec2u(last+vec2i(1))) && all(vec2f(guide_p) == p);
    if (id >= f32(CHAT_GUIDE_BASE) && id < f32(CHAT_GUIDE_BASE + CHAT_CAPACITY)) {
        if ((chat_packed_pose(u32(id) - CHAT_GUIDE_BASE) >> 24u) != 0u) { return mapped; }
        let coating = bitcast<vec4f>(u.reserved0[0]);
        let opacity = clamp(coating.a,0.0,1.0);
        if (opacity <= 0.0) { return mapped; }
        let alpha = opacity*opacity*single_coat_mask(uv,id,guide_p,guide_extent,reuse_center);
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
        var mask = single_coat_mask(uv,id,guide_p,guide_extent,reuse_center);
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
// Resolve the mounted tab's covered endpoint independently of transmitted
// ink. Peak scaling keeps hot RGB hue; the same peak fades its coverage
// continuously to exact zero without changing the measured source footprint.
fn compose_light_surface(base: vec3f, core: LensCore, exposure: f32) -> vec3f {
    let rgb = core.surface*exposure;
    let peak = max(rgb.r,max(rgb.g,rgb.b));
    if (!(core.surface_coverage > 0.0) || !(peak > 0.0)) { return base; }
    return mix(base,rgb/peak,core.surface_coverage*min(peak,1.0));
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
    let reuse = native_pixel && all(in.position.xy == vec2f(pixel)+vec2f(0.5)) &&
        all(pixel >= vec2i(0)) && all(pixel <= last);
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
    if (LAYERED_RESOLVE_MODE == 1u) {
        // Intermediate captures stay exposure-before-linear. Each glass tap
        // already received its own geometric coating in Screen.
        if (lens_source.base.y != 6u) { return vec4f(base_hdr, base.w); }
        let direct = lens_core(spot,pixel_width,aperture);
        if (!any(direct.solid > vec3f(0.0)) && !(direct.coverage > 0.0) && !(direct.surface_coverage > 0.0)) { return base; }
        let exposure = max(u.look.x,1.0e-7);
        let dark = tone_exposed((base_hdr+direct.solid)*exposure);
        let lit = tone_exposed((base_hdr+direct.solid+direct.tab)*exposure);
        let mapped_direct = mix(dark,lit,direct.coverage);
        let filtered = filtered_glass_exposed(base_hdr*exposure,center,mapped_direct);
        return vec4f(compose_light_surface(filtered,direct,exposure)/exposure,base.w);
    }
    var mapped = center;
    // Key 1 is the uncovered backdrop. At native size, keep Dawn's snapped
    // faces exact while retaining the spatial filter on glass and other modes.
    let hard_pixels = native_pixel && key == 1.0 && (u.counts.w & 4u) != 0u;
    if (!hard_pixels && key > 0.0 && (u.quality.z > 0.0 || (u.post.w >= 0.5 && u.quality.w > 0.0))) {
        var n: vec3f; var s: vec3f; var e: vec3f; var w: vec3f;
        var raw: CardinalHdr;
        if (native_pixel) {
            raw = CardinalHdr(hdr_load(pixel+vec2i(0,-1),last),hdr_load(pixel+vec2i(0,1),last),
                              hdr_load(pixel+vec2i(1,0),last),hdr_load(pixel+vec2i(-1,0),last));
            n = compatible_color(raw.n,key,center);
            s = compatible_color(raw.s,key,center);
            e = compatible_color(raw.e,key,center);
            w = compatible_color(raw.w,key,center);
        } else {
            n = display_color(p+vec2f(0.0,-1.0),last,key,center);
            s = display_color(p+vec2f(0.0,1.0),last,key,center);
            e = display_color(p+vec2f(1.0,0.0),last,key,center);
            w = display_color(p+vec2f(-1.0,0.0),last,key,center);
        }
        let aa_center = antialias(p,last,base,raw,reuse,center,n,s,e,w);
        mapped = sharpened(aa_center,center,n,s,e,w);
    }
    // Direct finite coverage is composed after the spatial glass filter.
    let exposure = max(u.look.x,0.0);
    var core: LensCore;
    if (LAYERED_RESOLVE_MODE == 0u) { core = lens_core(spot,pixel_width,aperture); }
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
    if (LAYERED_RESOLVE_MODE == 0u) {
        mapped = coat(front,(p+vec2f(0.5))/vec2f(hdr_extent),p,last,key,native_pixel,reuse);
        mapped = compose_light_surface(mapped,core,exposure);
    }
    if ((u.counts.w & 1u) != 0u) { mapped = srgb(mapped); }
    return vec4f(mapped,1.0);
}
