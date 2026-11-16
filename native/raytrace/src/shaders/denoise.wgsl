// SPDX-License-Identifier: MIT
// Optical control-variate reconstruction: filter stochastic residuals, not the
// transmitted image. The deterministic reference follows actual delta paths.
struct Uniforms { viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, temporal: vec4u, reuse: vec4f, quality: vec4f, glass: vec4f, post: vec4f, fog_min: vec4f, fog_size: vec4f }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var guide: texture_2d<f32>;
@group(0) @binding(3) var output: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var reference: texture_2d<f32>;
@group(0) @binding(5) var history: texture_2d<f32>;
// Scratch alpha carries spatial residual variance, never a history weight.
fn normal(g: vec4f) -> vec3f { return vec3f(g.xy,sqrt(max(0.0,1.0-dot(g.xy,g.xy)))); }
fn glass(g: vec4f) -> bool { return g.w == 3000.0 || g.w == 3001.0; }
fn luminance(c: vec3f) -> f32 { return dot(c,vec3f(0.2126,0.7152,0.0722)); }
fn feature(c: vec3f) -> vec3f { return log(vec3f(1.0)+max(c,vec3f(0.0))); }
fn filter_pixel(p: vec2i, step: i32) {
    let center = textureLoad(source,p,0);
    let g = textureLoad(guide,p,0);
    if (!glass(g)) { textureStore(output,p,vec4f(center.xyz,1.0)); return; }
    let baseline = textureLoad(reference,p,0).xyz;
    let ref_feature = feature(baseline);
    var residual = center.xyz;
    if (step == 1) { residual -= baseline; }
    let size = vec2i(textureDimensions(source));
    var sum = vec3f(0.0); var second = 0.0; var total = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = clamp(p+vec2i(x,y)*step,vec2i(0),size-vec2i(1));
            let neighbor = textureLoad(guide,q,0);
            if (neighbor.w != g.w || abs(neighbor.z-g.z) > u.reuse.y*max(1.0,g.z)) { continue; }
            let nd = max(0.0,dot(normal(g),normal(neighbor)));
            if (nd < u.reuse.z) { continue; }
            let nr = textureLoad(reference,q,0).xyz;
            let delta = feature(nr)-ref_feature;
            // Noise-free transmitted/reflected edges guide both wavelet scales.
            let edge = exp(-dot(delta,delta)/(2.0*0.08*0.08));
            let sample = textureLoad(source,q,0);
            var r = sample.xyz;
            if (step == 1) { r -= nr; }
            var w = select(1.0,2.0,x == 0)*select(1.0,2.0,y == 0)*pow(nd,64.0)*edge;
            if (step != 1) {
                let sigma = 4.0*sqrt(max(center.a+sample.a,0.0))+0.02;
                w *= exp(-abs(luminance(r-residual))/sigma);
            }
            sum += r*w; second += luminance(r)*luminance(r)*w; total += w;
        }
    }
    let mean = sum/max(total,1.0e-20);
    let variance = max(0.0,second/max(total,1.0e-20)-luminance(mean)*luminance(mean));
    // As actual path history converges, retire the spatial reconstruction.
    let count = max(textureLoad(history,p,0).a,1.0);
    let strength = clamp((128.0-count)/120.0,0.0,1.0);
    let filtered = mix(residual,mean,strength);
    if (step == 1) {
        textureStore(output,p,vec4f(clamp(filtered,vec3f(-65504.0),vec3f(65504.0)),min(variance,65504.0)));
    } else {
        textureStore(output,p,vec4f(clamp(baseline+filtered,vec3f(0.0),vec3f(65504.0)),1.0));
    }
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
