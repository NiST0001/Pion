// Camera-space prefix of the existing illuminated fog volume.
struct Uniforms { viewport: vec4u, look: vec4f, background: vec4f, counts: vec4u, reserved0: array<vec4u,2>, quality: vec4f, reserved1: vec4u, post: vec4f, fog_min: vec4f, fog_size: vec4f }
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var field: texture_3d<f32>;
@group(0) @binding(2) var field_sampler: sampler;
@group(0) @binding(3) var prefix: texture_storage_3d<rgba16float, write>;
@compute @workgroup_size(8,8,1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if (id.x >= 80u || id.y >= 50u) { return; }
    var light = vec3f(0.0);
    var trans = 1.0;
    textureStore(prefix, vec3u(id.xy, 0u), vec4f(light, trans));
    let xy = (vec2f(id.xy) + 0.5) / vec2f(80.0, 50.0);
    let ds = max(u.fog_size.z, 0.0) / 24.0;
    for (var layer = 0u; layer < 12u; layer++) {
        for (var sub = 0u; sub < 2u; sub++) {
            let z = 1.0 - (f32(layer * 2u + sub) + 0.5) / 24.0;
            let voxel = textureSampleLevel(field, field_sampler, vec3f(xy, z), 0.0);
            let step_t = exp(-max(voxel.w, 0.0) * max(u.fog_min.w, 0.0) * ds);
            light += trans * (1.0 - step_t) * clamp(u.fog_size.w, 0.0, 1.0) * max(voxel.xyz, vec3f(0.0));
            trans *= step_t;
        }
        textureStore(prefix, vec3u(id.xy, layer + 1u), vec4f(light, trans));
    }
}
