// SPDX-License-Identifier: MIT
struct Uniforms { viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, temporal: vec4u, reuse: vec4f, quality: vec4f, glass: vec4f, post: vec4f, fog_min: vec4f, fog_size: vec4f }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var dest: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var<storage, read> glow_profile: array<f32, 257>;

// Linear LUT interpolation smooths a Constant ramp's step across at most 1/256.
fn ramp_weight(x: f32) -> f32 {
    let position = clamp(x, 0.0, 1.0)*256.0;
    let lower = u32(floor(position));
    let upper = min(lower + 1u, 256u);
    return clamp(mix(glow_profile[lower], glow_profile[upper], position-f32(lower)), 0.0, 1.0);
}
fn load_clamped(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(source));
    return textureLoad(source,clamp(p,vec2i(0),size-vec2i(1)),0).xyz;
}
@compute @workgroup_size(8,8,1)
fn extract(@builtin(global_invocation_id) gid: vec3u) {
    if (any(gid.xy >= textureDimensions(dest))) { return; }
    let p = vec2i(gid.xy)*2;
    let c = (load_clamped(p)+load_clamped(p+vec2i(1,0))+load_clamped(p+vec2i(0,1))+load_clamped(p+vec2i(1,1)))*0.25;
    let brightness = max(c.x,max(c.y,c.z));
    // Artistic bloom-only shoulder; scale RGB together to preserve hue.
    let excess = max(brightness-max(u.look.z,0.0),0.0);
    let drive = excess/(1.0+excess/12.0);
    let amount = drive/max(brightness,1.0e-6);
    // HDR scene luminance maps bright to the left and black to the right.
    let luminance = dot(max(c,vec3f(0.0)),vec3f(0.2126,0.7152,0.0722));
    let coordinate = 1.0/(1.0+max(luminance,0.0));
    let gain = ramp_weight(coordinate);
    textureStore(dest,vec2i(gid.xy),vec4f(clamp((c*amount)*gain,vec3f(0.0),vec3f(65504.0)),1.0));
}
fn blur(p: vec2i, axis: vec2i) -> vec3f {
    let sigma = clamp(u.look.w*0.5,0.0,128.0);
    if (sigma < 0.001) { return load_clamped(p); }
    let radius = i32(ceil(3.0*sigma));
    let inv_variance = 1.0/(sigma*sigma);
    let ratio_base = exp(-inv_variance);
    var ratio = exp(-0.5*inv_variance);
    var w = 1.0;
    var sum = load_clamped(p);
    var weight = 1.0;
    // Recurrence accumulates f32 rounding; both sides share each weight.
    for (var i = 1; i <= radius; i++) {
        w *= ratio;
        ratio *= ratio_base;
        let offset = axis*i;
        sum += (load_clamped(p-offset)+load_clamped(p+offset))*w;
        weight += 2.0*w;
    }
    return sum/weight;
}
@compute @workgroup_size(8,8,1)
fn blur_h(@builtin(global_invocation_id) gid: vec3u) {
    if (any(gid.xy >= textureDimensions(dest))) { return; }
    textureStore(dest,vec2i(gid.xy),vec4f(blur(vec2i(gid.xy),vec2i(1,0)),1.0));
}
@compute @workgroup_size(8,8,1)
fn blur_v(@builtin(global_invocation_id) gid: vec3u) {
    if (any(gid.xy >= textureDimensions(dest))) { return; }
    textureStore(dest,vec2i(gid.xy),vec4f(blur(vec2i(gid.xy),vec2i(0,1)),1.0));
}
