// Linear dot-background radiance only, before frost/optics and output conversion.
struct Parameters { gain: f32, width: f32, height: f32, padding: f32 }
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> parameters: Parameters;

@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4(p[index], 0.0, 1.0);
}

@fragment fn downsample(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let base = vec2<i32>(position.xy) * 4;
    let extent = vec2<i32>(textureDimensions(source));
    var sum = vec3(0.0);
    var count = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let p = base + vec2(x, y);
            if (all(p < extent)) {
                let rgb = max(textureLoad(source, p, 0).rgb, vec3(0.0));
                let luminance = dot(rgb, vec3(0.2126, 0.7152, 0.0722));
                // Extract actual bright core samples before averaging: thin dots retain energy.
                sum += rgb * (max(luminance - 0.7, 0.0) / max(luminance, 0.0001));
                count += 1.0;
            }
        }
    }
    return vec4(sum / max(count, 1.0), 0.0);
}

fn gaussian(position: vec2<i32>, axis: vec2<i32>) -> vec4<f32> {
    let edge = vec2<i32>(textureDimensions(source)) - vec2(1);
    var sum = vec3(0.0);
    var weights = 0.0;
    // Compact radius two quarter-resolution pixels, sigma 0.65 (2.6 full-resolution pixels).
    // Positive normalized weights preserve extracted energy without broad inter-dot haze.
    for (var offset = -2; offset <= 2; offset++) {
        let d = f32(offset);
        let weight = exp(-0.5 * d * d / 0.4225);
        let p = clamp(position + axis * offset, vec2(0), edge);
        sum += textureLoad(source, p, 0).rgb * weight;
        weights += weight;
    }
    return vec4(sum / weights, 0.0);
}
@fragment fn horizontal(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return gaussian(vec2<i32>(position.xy), vec2(1, 0));
}
@fragment fn vertical(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return gaussian(vec2<i32>(position.xy), vec2(0, 1));
}
@fragment fn compose(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = position.xy / vec2(parameters.width, parameters.height);
    return vec4(textureSampleLevel(source, linear_sampler, uv, 0.0).rgb * parameters.gain, 0.0);
}
