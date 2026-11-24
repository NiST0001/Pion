// Linear HDR background, premultiplied compositing over camera fog.
struct Uniforms { viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, reserved0: array<vec4u,2>, quality: vec4f, reserved1: vec4u, post: vec4f, fog_min: vec4f, fog_size: vec4f }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var prefix: texture_3d<f32>;
@group(0) @binding(2) var prefix_sampler: sampler;
struct VertexOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) local: vec2f,
    @location(2) emission: vec4f,
    @location(3) @interpolate(flat) shape: u32,
    @location(4) @interpolate(flat) radius: f32,
}
fn fog_at(pos: vec3f) -> vec4f {
    if (any(u.fog_size.xyz <= vec3f(0.0))) { return vec4f(0.0,0.0,0.0,1.0); }
    let xy = (pos.xy - u.fog_min.xy) / u.fog_size.xy;
    if (any(xy < vec2f(0.0)) || any(xy > vec2f(1.0))) { return vec4f(0.0,0.0,0.0,1.0); }
    let depth = clamp((u.fog_min.z + u.fog_size.z - pos.z) / u.fog_size.z, 0.0, 1.0);
    return textureSampleLevel(prefix, prefix_sampler, vec3f(xy, (depth * 12.0 + 0.5) / 13.0), 0.0);
}
@vertex fn sky_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = array<vec2f,3>(vec2f(-1.0,-1.0), vec2f(3.0,-1.0), vec2f(-1.0,3.0));
    return vec4f(p[i],0.0,1.0);
}
@fragment fn sky_fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let uv = p.xy / vec2f(u.viewport.xy);
    let aspect = f32(u.viewport.x) / max(f32(u.viewport.y),1.0);
    let world = vec3f((uv.x-1.0)*aspect+0.8, 0.5-uv.y, u.fog_min.z);
    let f = fog_at(world);
    return vec4f(f.xyz + f.w * max(u.background.xyz,vec3f(0.0)) * 0.85, 1.0);
}
@vertex fn mesh_vs(@location(0) pos: vec4f, @location(1) local: vec2f, @location(2) emission: vec4f, @location(3) shape: u32, @location(4) extrusion: vec4f) -> VertexOut {
    let height = max(f32(u.viewport.y),1.0);
    let aspect = f32(u.viewport.x) / height;
    let pixel = 1.0 / height;
    let expanded = pos.xy + extrusion.xy * pixel;
    let uv = vec2f((expanded.x-0.8)/aspect+1.0, 0.5-expanded.y);
    var out: VertexOut;
    out.clip = vec4f(uv.x*2.0-1.0, 1.0-uv.y*2.0, 0.0, 1.0);
    out.world = vec3f(expanded, pos.z); out.local = local + extrusion.zw * pixel; out.emission = emission; out.shape = shape; out.radius = pos.w;
    return out;
}
@fragment fn mesh_fs(in: VertexOut) -> @location(0) vec4f {
    let distance = select(abs(in.local.y), length(in.local), in.shape != 0u);
    let edge_width = max(fwidth(distance), 1e-8);
    let pixel = 1.0 / max(f32(u.viewport.y), 1.0);
    // Cap the center coverage of subpixel features by their projected diameter.
    let aa = min(clamp((in.radius-distance)/edge_width+0.5,0.0,1.0), min(2.0*in.radius/pixel,1.0));
    let coverage = select(select(0.0,1.0,distance <= in.radius), aa, u.post.w >= 0.5);
    let alpha = clamp(in.emission.w,0.0,1.0)*coverage;
    var pos = in.world;
    if (in.shape == 1u) { pos.z += sqrt(max(in.radius*in.radius-dot(in.local,in.local),0.0)); }
    let f = fog_at(pos);
    return vec4f(alpha * (max(in.emission.xyz,vec3f(0.0))*f.w + f.xyz), alpha);
}
