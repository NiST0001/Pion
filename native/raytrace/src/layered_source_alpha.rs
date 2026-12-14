//! Initialize the replay scissor directly from the previous seat. Copy
//! linear RGB and replace its filter metadata with opaque alpha in one draw.
pub(super) fn pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label:Some("opaque composed paint source"),source:wgpu::ShaderSource::Wgsl(r#"
@group(0) @binding(0) var underlay: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4f {
    let p=vec2f(f32((i<<1u)&2u),f32(i&2u));
    return vec4f(p*2.0-1.0,0.0,1.0);
}
@fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return vec4f(textureLoad(underlay, vec2i(p.xy), 0).rgb, 1.0);
}
"#.into()) });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label:Some("opaque composed paint source"),layout:None,
        vertex:wgpu::VertexState {module:&module,entry_point:Some("vs"),compilation_options:Default::default(),buffers:&[]},
        fragment:Some(wgpu::FragmentState {module:&module,entry_point:Some("fs"),compilation_options:Default::default(),
            targets:&[Some(wgpu::ColorTargetState {format:wgpu::TextureFormat::Rgba16Float,blend:None,write_mask:wgpu::ColorWrites::ALL})]}),
        primitive:Default::default(),depth_stencil:None,multisample:Default::default(),multiview_mask:None,cache:None,
    })
}
