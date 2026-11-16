struct FlowUniform {
    domain_min: vec4f,
    domain_size: vec4f,
    timing: vec4f,
    dimensions: vec4u,
}
@group(0) @binding(0) var<uniform> u: FlowUniform;
@group(0) @binding(1) var source: texture_3d<f32>;
@group(0) @binding(2) var density: texture_3d<f32>;
@group(0) @binding(3) var linear_sampler: sampler;
@group(0) @binding(4) var flow_output: texture_storage_3d<rgba16float, write>;

// Analytic curl of a small vector potential. Every temporal harmonic wraps
// after 240 seconds; derivatives are evaluated directly, with no noise stencil.
fn velocity(p: vec3f, phase: f32) -> vec3f {
    let t = phase * (6.28318530718 / 240.0);
    let x = 4.0 * p.x + t;
    let y = 4.0 * p.y - t;
    let fine = 9.0 * p.x + 7.0 * p.y + 2.0 * t;
    // Az = .006 sin(x) sin(y) + .00055 sin(fine)
    var v = vec3f(0.024 * sin(x) * cos(y) + 0.00385 * cos(fine),
                 -0.024 * cos(x) * sin(y) - 0.00495 * cos(fine), 0.0);
    // Ax = .00035 sin(5y + 3z - t): adds a gentle 3D curl.
    let c = cos(5.0 * p.y + 3.0 * p.z - t);
    v += vec3f(0.0, 0.00105 * c, -0.00175 * c);
    return v;
}

@compute @workgroup_size(8, 8, 4)
fn advect(@builtin(global_invocation_id) id: vec3u) {
    if (any(id >= u.dimensions.xyz)) { return; }
    let base = textureLoad(source, vec3i(id), 0).a;
    // On reset the previous texture is deliberately never sampled.
    if (u.timing.z > 0.5) {
        textureStore(flow_output, vec3i(id), vec4f(0.0, 0.0, 0.0, base));
        return;
    }
    let uv = (vec3f(id) + vec3f(0.5)) / vec3f(u.dimensions.xyz);
    let p = u.domain_min.xyz + uv * u.domain_size.xyz;
    let dt = u.timing.x;
    let back = (p - velocity(p, u.timing.y) * dt - u.domain_min.xyz) / u.domain_size.xyz;
    var previous = 0.0;
    if (all(back >= vec3f(0.0)) && all(back <= vec3f(1.0))) {
        // Half-voxel fade supplies a zero exterior even with a clamp sampler.
        let cells = back * vec3f(u.dimensions.xyz);
        let edge = min(cells, vec3f(u.dimensions.xyz) - cells);
        let fade = smoothstep(0.0, 0.5, min(edge.x, min(edge.y, edge.z)));
        previous = max(textureSampleLevel(density, linear_sampler, back, 0.0).a, 0.0) * fade;
    }
    // Exact exponential relaxation is stable for every accepted dt; the
    // independent loss prevents accumulation and the base field supplies fog.
    let supply = 0.12;
    let loss = 0.025;
    let decay = exp(-(supply + loss) * dt);
    let value = clamp(previous * decay + max(base, 0.0) * (supply / (supply + loss)) * (1.0 - decay), 0.0, 65504.0);
    textureStore(flow_output, vec3i(id), vec4f(0.0, 0.0, 0.0, value));
}

@compute @workgroup_size(8, 8, 4)
fn compose(@builtin(global_invocation_id) id: vec3u) {
    if (any(id >= u.dimensions.xyz)) { return; }
    let light = textureLoad(source, vec3i(id), 0).rgb;
    let fog = textureLoad(density, vec3i(id), 0).a;
    textureStore(flow_output, vec3i(id), vec4f(light, fog));
}
