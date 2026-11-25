// Fixed dot geometry; scalar radiance fields and palette flow only.
// Bloom is filtered/composited by the separate background GPU pass.
struct Params {
    size: vec2<u32>, time: f32, mode: u32,
    brightness: f32, bloom: f32, direction: f32, color_phase_enabled: f32,
}
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var mask: texture_2d<f32>;

@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let xy = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
}
fn alpha_at(uv: vec2<f32>) -> f32 {
    if any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) { return 0.0; }
    let size = textureDimensions(mask);
    return textureLoad(mask, vec2<i32>(uv * vec2<f32>(size)), 0).r;
}
fn animation(mode: u32, pos: vec2<f32>, t: f32) -> f32 {
    switch mode {
        case 1u: {
            return 0.76 + 0.24 * sin(pos.x * 13.0 + pos.y * 8.0 - t * 1.5707963);
        }
        case 2u: {
            let scan = 0.65 * sin(t * 0.7853982);
            let reveal = smoothstep(pos.x - 0.08, pos.x + 0.08, scan);
            let edge = 1.0 - smoothstep(0.0, 0.13, abs(pos.x - scan));
            return 0.48 + 0.34 * reveal + 0.18 * edge;
        }
        case 3u: {
            let ring = 0.5 + 0.5 * cos(length(pos) * 28.0 - t * 1.5707963);
            return 0.48 + 0.52 * ring;
        }
        case 4u: {
            // The illumination field orbits; cell centers and radius stay fixed.
            let center = vec2<f32>(cos(t * 0.7853982) * 0.34, sin(t * 0.7853982) * 0.25);
            let sweep = 1.0 - smoothstep(0.0, 0.65, length(pos - center));
            return 0.48 + 0.52 * sweep;
        }
        default: { return 1.0; }
    }
}
@fragment fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(p.size);
    let columns = 100.0;
    let spacing = size.x / columns;
    let grid = size / spacing;
    let cell = floor(position.xy / spacing);
    let cell_center = cell + vec2<f32>(0.5);
    let uv = cell_center / grid;
    // Fit the authored alpha canvas in physical pixels, preserving glyph aspect.
    let mask_size = vec2<f32>(textureDimensions(mask));
    let canvas = mask_size * min(size.x / mask_size.x, size.y / mask_size.y);
    let mask_uv = (uv * size - (size - canvas) * 0.5) / canvas;
    let ink = alpha_at(mask_uv);
    // Equal physical distances have equal phase along every selected direction.
    let pos = (cell_center * spacing - size * 0.5) / min(size.x, size.y);
    let t = select(p.time, 0.0, p.mode == 5u);
    var energy_field = animation(p.mode, pos, t);
    if p.mode == 0u {
        let phase = t / 8.0;
        let index = u32(floor(phase)) % 4u;
        let blend = smoothstep(0.75, 1.0, fract(phase));
        energy_field = mix(animation(index + 1u, pos, t), animation((index + 1u) % 4u + 1u, pos, t), blend);
    }
    let local = position.xy / spacing - cell_center;
    let distance = length(local);
    let radius = 0.155;
    let aa = max(0.5 / spacing, 0.012);
    let core = 1.0 - smoothstep(radius - aa, radius + aa, distance);
    // Screen +Y points down: 0 right, 90 down, 180 left, 270 up.
    let direction = vec2<f32>(cos(p.direction), sin(p.direction));
    let palette_phase = dot(pos, direction) * 3.5 - t * 0.19634954 * p.color_phase_enabled;
    let hue = 0.5 + 0.5 * sin(palette_phase);
    let cyan = vec3<f32>(0.035, 0.64, 0.95);
    let white = vec3<f32>(0.88, 0.96, 1.0);
    let gold = vec3<f32>(1.0, 0.53, 0.075);
    let color = mix(mix(cyan, white, smoothstep(0.0, 0.5, hue)), gold, smoothstep(0.5, 1.0, hue));
    let edge = smoothstep(vec2<f32>(0.0), vec2<f32>(0.15), min(uv, vec2<f32>(1.0) - uv));
    let vignette = edge.x * edge.y;
    // Mask coverage modulates energy only, leaving every dot's support identical.
    // Retain the original opaque glyph energy (0.035 + 1.6), dim only the unlit floor.
    let energy = mix(0.001, 1.635, ink) * energy_field * p.brightness * vignette;
    return vec4<f32>(color * energy * core, 1.0);
}
