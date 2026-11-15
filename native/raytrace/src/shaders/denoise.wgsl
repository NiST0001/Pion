// SPDX-License-Identifier: MIT
struct Uniforms { viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, temporal: vec4u, reuse: vec4f, quality: vec4f, glass: vec4f, post: vec4f, fog_min: vec4f, fog_size: vec4f }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var guide: texture_2d<f32>;
@group(0) @binding(3) var output: texture_storage_2d<rgba16float, write>;
// Pure display input/output; alpha is always one and never a history weight.

fn normal(g: vec4f) -> vec3f {
    return vec3f(g.xy,sqrt(max(0.0,1.0-dot(g.xy,g.xy))));
}
fn filter_pixel(p: vec2i, step: i32) {
    let center = textureLoad(source,p,0);
    let g = textureLoad(guide,p,0);
    if (g.w != 3000.0) {
        textureStore(output,p,vec4f(center.xyz,1.0));
        return;
    }
    let size = vec2i(textureDimensions(source));
    var sum = vec3f(0.0);
    var total = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = clamp(p+vec2i(x,y)*step,vec2i(0),size-vec2i(1));
            let neighbor = textureLoad(guide,q,0);
            if (neighbor.w != g.w) { continue; }
            let depth_delta = abs(neighbor.z-g.z);
            let tolerance = u.reuse.y*max(1.0,g.z);
            let nd = max(0.0,dot(normal(g),normal(neighbor)));
            if (depth_delta > tolerance || nd < u.reuse.z) { continue; }
            let kernel = select(1.0,2.0,x == 0)*select(1.0,2.0,y == 0);
            let w = kernel*pow(nd,64.0);
            sum += textureLoad(source,q,0).xyz*w;
            total += w;
        }
    }
    textureStore(output,p,vec4f(clamp(sum/max(total,1.0e-20),vec3f(0.0),vec3f(65504.0)),1.0));
}
@compute @workgroup_size(8,8,1)
fn filter_small(@builtin(global_invocation_id) gid: vec3u) {
    if (any(gid.xy >= textureDimensions(output))) { return; }
    filter_pixel(vec2i(gid.xy),1);
}
@compute @workgroup_size(8,8,1)
fn filter_wide(@builtin(global_invocation_id) gid: vec3u) {
    if (any(gid.xy >= textureDimensions(output))) { return; }
    filter_pixel(vec2i(gid.xy),2);
}
