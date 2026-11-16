// SPDX-License-Identifier: MIT
struct Uniforms { viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, temporal: vec4u, reuse: vec4f, quality: vec4f, glass: vec4f, post: vec4f, fog_min: vec4f, fog_size: vec4f }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var hdr: texture_2d<f32>;
@group(0) @binding(2) var bloom: texture_2d<f32>;
@group(0) @binding(3) var guide: texture_2d<f32>;
@group(0) @binding(4) var reflection: texture_2d<f32>;
struct VertexOut { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@vertex fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let p = vec2f(f32((index << 1u) & 2u),f32(index & 2u));
    var out: VertexOut;
    out.position = vec4f(p.x*2.0-1.0,1.0-p.y*2.0,0.0,1.0);
    out.uv = p; return out;
}
fn hdr_load(p: vec2i) -> vec3f {
    return textureLoad(hdr,clamp(p,vec2i(0),vec2i(textureDimensions(hdr))-vec2i(1)),0).xyz;
}
fn bloom_load(p: vec2i) -> vec3f {
    return textureLoad(bloom,clamp(p,vec2i(0),vec2i(textureDimensions(bloom))-vec2i(1)),0).xyz;
}
fn hdr_sample(uv: vec2f) -> vec3f {
    let p = uv*vec2f(textureDimensions(hdr))-vec2f(0.5); let b = vec2i(floor(p)); let f = fract(p);
    return mix(mix(hdr_load(b),hdr_load(b+vec2i(1,0)),f.x),mix(hdr_load(b+vec2i(0,1)),hdr_load(b+vec2i(1,1)),f.x),f.y);
}
fn bloom_sample(uv: vec2f) -> vec3f {
    let p = uv*vec2f(textureDimensions(bloom))-vec2f(0.5); let b = vec2i(floor(p)); let f = fract(p);
    return mix(mix(bloom_load(b),bloom_load(b+vec2i(1,0)),f.x),mix(bloom_load(b+vec2i(0,1)),bloom_load(b+vec2i(1,1)),f.x),f.y);
}
fn srgb(x: vec3f) -> vec3f {
    return select(1.055*pow(x,vec3f(1.0/2.4))-vec3f(0.055),12.92*x,x <= vec3f(0.0031308));
}
fn tone(c_in: vec3f) -> vec3f {
    let c = clamp(c_in*max(u.look.x,0.0),vec3f(0.0),vec3f(1.0e6));
    // SDR media is already display-referred. Its decoded linear radiance,
    // including glass reflection/transmission and bloom, shares this transform.
    if ((u.counts.w & 2u) != 0u) { return min(c,vec3f(1.0)); }
    return clamp((c*(2.51*c+vec3f(0.03)))/(c*(2.43*c+vec3f(0.59))+vec3f(0.14)),vec3f(0.0),vec3f(1.0));
}
fn display_color(uv: vec2f) -> vec3f {
    return tone(hdr_sample(uv)+bloom_sample(uv)*max(u.look.y,0.0));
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
fn antialias(uv: vec2f, center: vec3f, n: vec3f, s: vec3f, e: vec3f, w: vec3f) -> vec3f {
    let strength = clamp(u.quality.w,0.0,1.0);
    if (u.post.w < 0.5 || strength <= 0.0) { return center; }
    let texel = vec2f(1.0)/vec2f(textureDimensions(hdr));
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
    let offset = tangent*texel*clamp(u.post.z,0.5,2.0)*0.5;
    let filtered = (display_color(uv-offset)+display_color(uv+offset))*0.5;
    return clamp(mix(center,filtered,strength),vec3f(0.0),vec3f(1.0));
}
fn mask_load(p: vec2i) -> f32 {
    let q = clamp(p,vec2i(0),vec2i(textureDimensions(guide))-vec2i(1));
    return select(0.0,1.0,textureLoad(guide,q,0).w == 3000.0);
}
fn mask_bilinear(uv: vec2f) -> f32 {
    let p = uv*vec2f(textureDimensions(guide))-vec2f(0.5); let b = vec2i(floor(p)); let f = fract(p);
    return mix(mix(mask_load(b),mask_load(b+vec2i(1,0)),f.x),mix(mask_load(b+vec2i(0,1)),mask_load(b+vec2i(1,1)),f.x),f.y);
}
fn glass_mask(uv: vec2f) -> f32 {
    if (u.post.w < 0.5 || u.quality.w <= 0.0) {
        return mask_load(vec2i(uv*vec2f(textureDimensions(guide))));
    }
    // Screen-space guide approximation, not path-sampled geometric coverage.
    let d = 0.5/vec2f(textureDimensions(guide));
    let coverage = (mask_bilinear(uv+vec2f(-d.x,-d.y))+mask_bilinear(uv+vec2f(d.x,-d.y))+
                    mask_bilinear(uv+vec2f(-d.x,d.y))+mask_bilinear(uv+d))*0.25;
    let nearest = mask_load(vec2i(uv*vec2f(textureDimensions(guide))));
    return mix(nearest,coverage,clamp(u.quality.w,0.0,1.0));
}
fn coat(mapped: vec3f, uv: vec2f) -> vec3f {
    let opacity = clamp(u.glass.a,0.0,1.0);
    if (opacity <= 0.0) { return mapped; }
    let alpha = opacity*opacity*glass_mask(uv);
    if (alpha <= 0.0) { return mapped; }
    let p = clamp(vec2i(uv*vec2f(textureDimensions(reflection))),vec2i(0),vec2i(textureDimensions(reflection))-vec2i(1));
    let reflected = tone(max(textureLoad(reflection,p,0).xyz,vec3f(0.0)));
    // Protect the actual reflection; coating is display-referred and never enters HDR or Bloom.
    let preserved_reflection = min(reflected,mapped);
    let base = max(mapped-preserved_reflection,vec3f(0.0));
    let tint = clamp(u.glass.rgb,vec3f(0.0),vec3f(1.0))*0.08;
    return clamp(mix(base,tint,alpha)+preserved_reflection,vec3f(0.0),vec3f(1.0));
}
@fragment fn fs_main(in: VertexOut) -> @location(0) vec4f {
    let center = display_color(in.uv);
    var mapped = center;
    if (u.quality.z > 0.0 || (u.post.w >= 0.5 && u.quality.w > 0.0)) {
        let texel = vec2f(1.0)/vec2f(textureDimensions(hdr));
        let n = display_color(in.uv+vec2f(0.0,-texel.y));
        let s = display_color(in.uv+vec2f(0.0,texel.y));
        let e = display_color(in.uv+vec2f(texel.x,0.0));
        let w = display_color(in.uv+vec2f(-texel.x,0.0));
        let aa_center = antialias(in.uv,center,n,s,e,w);
        mapped = sharpened(aa_center,center,n,s,e,w);
    }
    mapped = coat(mapped,in.uv);
    if ((u.counts.w & 1u) != 0u) { mapped = srgb(mapped); }
    return vec4f(mapped,1.0);
}
