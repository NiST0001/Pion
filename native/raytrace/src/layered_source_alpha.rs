//! Alpha-only normalization for the shared HDR paint attachment. Composite
//! alpha carries optical filter metadata; ordinary GPUI paint receives opaque alpha.
pub(super) fn pipeline(device: &wgpu::Device) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label:Some("opaque composed paint source"),source:wgpu::ShaderSource::Wgsl(r#"
@vertex fn vs(@builtin(vertex_index) i:u32)->@builtin(position) vec4f {
    let p=vec2f(f32((i<<1u)&2u),f32(i&2u));
    return vec4f(p*2.0-1.0,0.0,1.0);
}
@fragment fn fs()->@location(0) vec4f { return vec4f(0.0,0.0,0.0,1.0); }
"#.into()) });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label:Some("opaque composed paint source"),layout:None,
        vertex:wgpu::VertexState {module:&module,entry_point:Some("vs"),compilation_options:Default::default(),buffers:&[]},
        fragment:Some(wgpu::FragmentState {module:&module,entry_point:Some("fs"),compilation_options:Default::default(),
            targets:&[Some(wgpu::ColorTargetState {format:wgpu::TextureFormat::Rgba16Float,blend:None,write_mask:wgpu::ColorWrites::ALPHA})]}),
        primitive:Default::default(),depth_stencil:None,multisample:Default::default(),multiview_mask:None,cache:None,
    })
}
