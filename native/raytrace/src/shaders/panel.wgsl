struct In { @location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32> };
struct Out { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32> };
@group(0) @binding(0) var atlas: texture_2d<f32>;
@vertex fn vs_main(v: In) -> Out { var o: Out; o.pos = vec4(v.pos, 0.0, 1.0); o.uv = v.uv; o.color = v.color; return o; }
fn encode(c: vec3<f32>) -> vec3<f32> { return select(c * 12.92, 1.055 * pow(max(c, vec3(0.0)), vec3(1.0 / 2.4)) - vec3(0.055), c > vec3(0.0031308)); }
override manual_encode: bool = false;
@fragment fn fs_main(v: Out) -> @location(0) vec4<f32> {
 let t = textureLoad(atlas, vec2<i32>(v.uv), 0);
 var rgb = v.color.rgb; var alpha = v.color.a * t.a;
 if manual_encode { rgb = encode(rgb); }
 return vec4(rgb, alpha);
}
