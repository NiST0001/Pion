// SPDX-License-Identifier: MIT
// Blur the transmitted background while retaining original Fresnel reflection.
struct Uniforms { viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, temporal: vec4u, reuse: vec4f, quality: vec4f, glass: vec4f, post: vec4f, fog_min: vec4f, fog_size: vec4f }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var dest: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var reflection: texture_2d<f32>;
@group(0) @binding(4) var guide: texture_2d<f32>;
@group(0) @binding(5) var background_blur: texture_2d<f32>;

fn display_color(c: vec3f) -> vec4f {
    return vec4f(clamp(c,vec3f(0.0),vec3f(65504.0)),1.0);
}
fn load_source(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(source));
    return textureLoad(source,clamp(p,vec2i(0),size-vec2i(1)),0).xyz;
}
fn bilinear_source(coord: vec2f) -> vec3f {
    let base = vec2i(floor(coord)); let f = fract(coord);
    return mix(mix(load_source(base),load_source(base+vec2i(1,0)),f.x),
        mix(load_source(base+vec2i(0,1)),load_source(base+vec2i(1,1)),f.x),f.y);
}
@compute @workgroup_size(8,8,1)
fn background_downsample(@builtin(global_invocation_id) gid: vec3u) {
    if (any(gid.xy >= textureDimensions(dest))) { return; }
    // Match normalized reconstruction centers for odd and even dimensions.
    let scale = vec2f(textureDimensions(source))/vec2f(textureDimensions(dest));
    let center = (vec2f(gid.xy)+vec2f(0.5))*scale-vec2f(0.5);
    let offset = scale*0.25;
    let c = (bilinear_source(center-offset)+bilinear_source(center+vec2f(offset.x,-offset.y))+
        bilinear_source(center+vec2f(-offset.x,offset.y))+bilinear_source(center+offset))*0.25;
    textureStore(dest,vec2i(gid.xy),display_color(c));
}
fn blur(p: vec2i, axis: vec2i) -> vec3f {
    let sigma = clamp(u.post.x*0.5,0.0,16.0);
    if (sigma < 0.001) { return load_source(p); }
    let radius = i32(ceil(3.0*sigma));
    let inv_variance = 1.0/(sigma*sigma);
    let ratio_base = exp(-inv_variance);
    var ratio = exp(-0.5*inv_variance);
    var w = 1.0;
    var sum = load_source(p);
    var weight = 1.0;
    for (var i = 1; i <= radius; i++) {
        w *= ratio;
        ratio *= ratio_base;
        let offset = axis*i;
        sum += (load_source(p-offset)+load_source(p+offset))*w;
        weight += 2.0*w;
    }
    return sum/weight;
}
@compute @workgroup_size(8,8,1)
fn background_blur_h(@builtin(global_invocation_id) gid: vec3u) {
    if (any(gid.xy >= textureDimensions(dest))) { return; }
    textureStore(dest,vec2i(gid.xy),display_color(blur(vec2i(gid.xy),vec2i(1,0))));
}
@compute @workgroup_size(8,8,1)
fn background_blur_v(@builtin(global_invocation_id) gid: vec3u) {
    if (any(gid.xy >= textureDimensions(dest))) { return; }
    textureStore(dest,vec2i(gid.xy),display_color(blur(vec2i(gid.xy),vec2i(0,1))));
}
fn load_blur(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(background_blur));
    return textureLoad(background_blur,clamp(p,vec2i(0),size-vec2i(1)),0).xyz;
}
fn bilinear_blur(p: vec2i) -> vec3f {
    let full_size = vec2f(textureDimensions(source));
    let half_size = vec2f(textureDimensions(background_blur));
    let coord = (vec2f(p)+vec2f(0.5))*half_size/full_size-vec2f(0.5);
    let base = vec2i(floor(coord));
    let f = fract(coord);
    let a = mix(load_blur(base),load_blur(base+vec2i(1,0)),f.x);
    let b = mix(load_blur(base+vec2i(0,1)),load_blur(base+vec2i(1,1)),f.x);
    return mix(a,b,f.y);
}
@compute @workgroup_size(8,8,1)
fn composite(@builtin(global_invocation_id) gid: vec3u) {
    if (any(gid.xy >= textureDimensions(dest))) { return; }
    let p = vec2i(gid.xy);
    let base = textureLoad(source,p,0).xyz;
    let reflected = max(textureLoad(reflection,p,0).xyz,vec3f(0.0));
    // Both components already carry the original path probabilities.
    var color = base+reflected;
    // The center guide is the sole mask; no encoded coverage is assumed.
    if (textureLoad(guide,p,0).w == 3000.0) {
        var background = base;
        // Blend the half-resolution footprint smoothly near zero radius.
        if (u.post.x > 0.0) { background = mix(base,bilinear_blur(p),clamp(u.post.x*u.post.x,0.0,1.0)); }
        color = background+reflected;
    }
    textureStore(dest,p,display_color(color));
}
