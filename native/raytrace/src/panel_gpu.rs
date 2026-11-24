//! Bounded, instance-local overlay. Atlas reclamation happens before emitting any frame vertices.
use std::collections::HashMap;
use cosmic_text::{Attrs, Buffer, CacheKey, FontSystem, Metrics, Shaping, SwashCache, SwashContent};
use wgpu::util::DeviceExt;
use crate::panel::{DrawCommand, PanelDraw, Rect};

const ATLAS: u32 = 2048;
const MAX_TEXTS: usize = 512;
const MAX_GLYPHS: usize = 8192;
const MAX_VERTICES: usize = 65536;
const MAX_TEXT_BYTES: usize = 4096;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    pos: [f32; 2], uv: [f32; 2], color: [f32; 4],
    tile: [f32; 4], radius: f32,
}
#[derive(Clone, Copy)]
struct Glyph { key: CacheKey, x: i32, y: i32 }
#[derive(Clone, Copy)]
struct Image { x: u32, y: u32, w: u32, h: u32, left: i32, top: i32 }
#[derive(Debug, PartialEq, Eq)]
struct Batch { scissor: (u32,u32,u32,u32), start: u32, end: u32 }

fn append_batch(batches: &mut Vec<Batch>, scissor: (u32,u32,u32,u32), start: u32, end: u32) {
    if end <= start { return; }
    if let Some(last) = batches.last_mut() {
        if last.scissor == scissor && last.end == start { last.end = end; return; }
    }
    batches.push(Batch { scissor, start, end });
}

pub struct PanelGpu {
    pipeline: wgpu::RenderPipeline, bind: wgpu::BindGroup, atlas: wgpu::Texture,
    vertices: Option<wgpu::Buffer>, batches: Vec<Batch>,
    fonts: FontSystem, swash: SwashCache,
    shapes: HashMap<(String,u32), Vec<Glyph>>, images: HashMap<CacheKey, Option<Image>>,
    x: u32, y: u32, row: u32,
}
fn linear(c: f32) -> f32 { let c = c.clamp(0.0, 1.0); if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } }
fn scissor(r: Rect, s: f32, size: (u32,u32)) -> Option<(u32,u32,u32,u32)> {
    if ![r.x,r.y,r.width,r.height,s].iter().all(|x| x.is_finite()) || r.width <= 0.0 || r.height <= 0.0 || s <= 0.0 { return None; }
    let x = (r.x*s).floor().clamp(0.0,size.0 as f32) as u32;
    let y = (r.y*s).floor().clamp(0.0,size.1 as f32) as u32;
    let right = ((r.x+r.width)*s).ceil().clamp(0.0,size.0 as f32) as u32;
    let bottom = ((r.y+r.height)*s).ceil().clamp(0.0,size.1 as f32) as u32;
    if right <= x || bottom <= y { None } else { Some((x,y,right-x,bottom-y)) }
}
impl PanelGpu {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let atlas = device.create_texture(&wgpu::TextureDescriptor { label: Some("panel atlas"), size: wgpu::Extent3d { width: ATLAS, height: ATLAS, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("panel atlas"), entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let view = atlas.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("panel atlas"), layout: &layout, entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
        ] });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("panel"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("panel"), source: wgpu::ShaderSource::Wgsl(include_str!("shaders/panel.wgsl").into()) });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4, 4 => Float32];
        let constants = [("manual_encode", if format.is_srgb() { 0.0 } else { 1.0 })];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: Some("panel"), layout: Some(&pl), vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[Some(wgpu::VertexBufferLayout { array_stride: std::mem::size_of::<Vertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs })] }, fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs_main"), compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() }, targets: &[Some(wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })] }), primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None });
        Self { pipeline, bind, atlas, vertices: None, batches: Vec::new(), fonts: FontSystem::new(), swash: SwashCache::new(), shapes: HashMap::new(), images: HashMap::new(), x: 2, y: 0, row: 2 }
    }
    fn upload(&self, queue: &wgpu::Queue, x: u32, y: u32, w: u32, h: u32, data: &[u8]) {
        queue.write_texture(wgpu::TexelCopyTextureInfo { texture: &self.atlas, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All }, data, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w*4), rows_per_image: Some(h) }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
    }
    fn reset(&mut self) { self.images.clear(); self.x=2; self.y=0; self.row=2; self.swash = SwashCache::new(); }
    fn shape(&mut self, text: &str, px: f32) -> Result<Vec<Glyph>, String> {
        if text.len() > MAX_TEXT_BYTES || !px.is_finite() || !(1.0..=256.0).contains(&px) { return Err("panel text exceeds bounds".into()); }
        let key = (text.to_owned(), px.to_bits());
        if let Some(v) = self.shapes.get(&key) { return Ok(v.clone()); }
        if self.fonts.db().faces().next().is_none() { return Err("panel: no system fonts available".into()); }
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(px, px*1.25));
        let mut b = buffer.borrow_with(&mut self.fonts);
        b.set_size(None, None); b.set_text(text, &Attrs::new(), Shaping::Advanced, None);
        let mut result = Vec::new();
        for run in b.layout_runs() { for glyph in run.glyphs { let p = glyph.physical((0.0,run.line_y), 1.0); result.push(Glyph { key: p.cache_key, x:p.x, y:p.y }); if result.len() > MAX_GLYPHS { return Err("panel text glyph limit".into()); } } }
        if self.shapes.len() >= MAX_TEXTS { self.shapes.clear(); }
        self.shapes.insert(key, result.clone()); Ok(result)
    }
    // Returns false only for atlas exhaustion. The caller discards the entire frame and retries.
    fn ensure(&mut self, queue: &wgpu::Queue, key: CacheKey) -> Result<bool,String> {
        if self.images.contains_key(&key) { return Ok(true); }
        if self.images.len() >= MAX_GLYPHS { return Ok(false); }
        let Some(image) = self.swash.get_image_uncached(&mut self.fonts,key) else { self.images.insert(key,None); return Ok(true); };
        let w=image.placement.width; let h=image.placement.height;
        if w==0 || h==0 { self.images.insert(key,None); return Ok(true); }
        if w+2>=ATLAS || h+2>=ATLAS { return Err("panel glyph exceeds atlas".into()); }
        if self.x+w+1>ATLAS { self.x=0; self.y+=self.row; self.row=0; }
        if self.y+h+1>ATLAS { return Ok(false); }
        let pixels = (w as usize)*(h as usize); let mut data=vec![0u8;pixels*4];
        match image.content {
            SwashContent::Mask => { if image.data.len()!=pixels { return Err("panel glyph mask size".into()); } for (dst,a) in data.chunks_exact_mut(4).zip(image.data) { dst.copy_from_slice(&[255,255,255,a]); } }
            // Controls use monochrome coverage for every system-font source,
            // avoiding source-dependent premultiplied color conventions.
            SwashContent::Color => { if image.data.len()!=pixels*4 { return Err("panel color glyph size".into()); } monochrome_rgba(&image.data, &mut data); }
            SwashContent::SubpixelMask => { if image.data.len()!=pixels*4 { return Err("panel subpixel glyph size".into()); } for (dst,src) in data.chunks_exact_mut(4).zip(image.data.chunks_exact(4)) { let a=((src[0] as u16+src[1] as u16+src[2] as u16)/3) as u8; dst.copy_from_slice(&[255,255,255,a]); } }
        }
        self.upload(queue,self.x,self.y,w,h,&data);
        self.images.insert(key,Some(Image { x:self.x,y:self.y,w,h,left:image.placement.left,top:image.placement.top })); self.x+=w+1; self.row=self.row.max(h+1); Ok(true)
    }
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, panel: &PanelDraw, size: (u32,u32), scale: f32) -> Result<(),String> {
        self.vertices=None; self.batches.clear();
        if size.0==0 || size.1==0 || !scale.is_finite() || !(0.5..=8.0).contains(&scale) { return Err("panel invalid size or scale".into()); }
        if panel.commands.len()>4096 { return Err("panel command limit".into()); }
        let mut shaped: Vec<Option<Vec<Glyph>>> = Vec::with_capacity(panel.commands.len());
        let mut count=0usize;
        for cmd in &panel.commands { let g=if let DrawCommand::Text { text,font_size,.. }=cmd { let g=self.shape(text,*font_size*scale)?; count+=g.len(); Some(g) } else { None }; shaped.push(g); }
        if count>MAX_GLYPHS { return Err("panel frame glyph limit".into()); }
        let mut ready=false;
        for attempt in 0..2 { let mut full=false; for glyphs in shaped.iter().flatten() { for glyph in glyphs { if !self.ensure(queue,glyph.key)? { full=true; break; } } if full { break; } } if !full { ready=true; break; } if attempt==0 { self.reset(); } }
        if !ready { self.reset(); return Err("panel atlas capacity exceeded".into()); }
        let mut vertices=Vec::new();
        for (cmd,glyphs) in panel.commands.iter().zip(&shaped) {
            let (clip,color)=match cmd { DrawCommand::Rect { clip,color,.. } | DrawCommand::Text { clip,color,.. } => (*clip,*color) };
            let Some(sc)=scissor(clip,scale,size) else { continue; };
            let color=[linear(color[0]),linear(color[1]),linear(color[2]),color[3].clamp(0.0,1.0)];
            let start=vertices.len() as u32;
            match cmd {
                DrawCommand::Rect { bounds,.. } => quad(&mut vertices,[bounds.x*scale,bounds.y*scale,bounds.width*scale,bounds.height*scale],[0.0;4],0.0,color,size),
                DrawCommand::Text { position,.. } => {
                    let baseline = [(position[0]*scale).round(), (position[1]*scale).round()];
                    for glyph in glyphs.as_ref().unwrap() {
                        if let Some(Some(img)) = self.images.get(&glyph.key) {
                            let x = baseline[0] + glyph.x as f32 + img.left as f32;
                            let y = baseline[1] + glyph.y as f32 - img.top as f32;
                            quad(&mut vertices, [x,y,img.w as f32,img.h as f32],
                                [img.x as f32,img.y as f32,(img.x+img.w) as f32,(img.y+img.h) as f32],
                                scale.min(4.0),color,size);
                        }
                    }
                }
            }
            if vertices.len()>MAX_VERTICES { return Err("panel vertex limit".into()); }
            let end=vertices.len() as u32; append_batch(&mut self.batches,sc,start,end);
        }
        if !vertices.is_empty() { self.vertices=Some(device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("panel vertices"), contents: bytemuck::cast_slice(&vertices), usage: wgpu::BufferUsages::VERTEX })); }
        Ok(())
    }
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>) { let Some(v)=&self.vertices else { return; }; pass.set_pipeline(&self.pipeline); pass.set_bind_group(0,&self.bind,&[]); pass.set_vertex_buffer(0,v.slice(..)); for b in &self.batches { let (x,y,w,h)=b.scissor; pass.set_scissor_rect(x,y,w,h); pass.draw(b.start..b.end,0..1); } }
}
fn quad(v: &mut Vec<Vertex>, r: [f32;4], tile: [f32;4], radius: f32, color: [f32;4], size:(u32,u32)) {
    if !r.iter().all(|v|v.is_finite()) || r[2]<=0.0 || r[3]<=0.0 { return; }
    let p=|x:f32,y:f32| [x/size.0 as f32*2.0-1.0,1.0-y/size.1 as f32*2.0];
    let make=|x,y,u,v| Vertex { pos:p(x,y),uv:[u,v],color,tile,radius };
    let [x,y,w,h]=r;
    let [l,t,right,bottom]=tile;
    // The glyph is placed 1:1, so half a texel of bilinear support is half a pixel.
    let extent = if radius > 0.0 { radius + 0.5 } else { 0.0 };
    let a=make(x-extent,y-extent,l-extent,t-extent);
    let b=make(x+w+extent,y-extent,right+extent,t-extent);
    let c=make(x+w+extent,y+h+extent,right+extent,bottom+extent);
    let d=make(x-extent,y+h+extent,l-extent,bottom+extent);
    v.extend_from_slice(&[a,b,c,a,c,d]);
}
fn monochrome_rgba(source: &[u8], target: &mut [u8]) {
    for (dst, src) in target.chunks_exact_mut(4).zip(source.chunks_exact(4)) { dst.copy_from_slice(&[255, 255, 255, src[3]]); }
}
#[cfg(test)] mod tests { use super::*;
    #[test]
    fn adjacent_batches_merge_only_with_matching_clip_and_contiguous_range() {
        let a = (0, 0, 10, 10); let b = (1, 0, 10, 10);
        let mut batches = Vec::new();
        append_batch(&mut batches, a, 0, 6);
        append_batch(&mut batches, a, 6, 12);
        append_batch(&mut batches, b, 12, 18);
        append_batch(&mut batches, a, 18, 24);
        append_batch(&mut batches, a, 30, 36);
        assert_eq!(batches, vec![Batch { scissor: a, start: 0, end: 12 }, Batch { scissor: b, start: 12, end: 18 }, Batch { scissor: a, start: 18, end: 24 }, Batch { scissor: a, start: 30, end: 36 }]);
    }
    #[test]
    fn batch_flatten_preserves_order_and_ignores_empty_ranges() {
        let a = (0, 0, 10, 10); let b = (1, 0, 10, 10);
        let input = [(a, 0, 6), (b, 6, 6), (a, 6, 12), (b, 12, 18), (a, 18, 24), (a, 30, 36)];
        let mut batches = Vec::new();
        for &(clip, start, end) in &input { append_batch(&mut batches, clip, start, end); }
        assert_eq!(batches[0], Batch { scissor: a, start: 0, end: 12 });
        let expected: Vec<_> = input.iter().flat_map(|&(clip, start, end)| (start..end).map(move |i| (clip, i))).collect();
        let actual: Vec<_> = batches.iter().flat_map(|batch| (batch.start..batch.end).map(move |i| (batch.scissor, i))).collect();
        assert_eq!(actual, expected);
    }
    #[test]
    fn glyph_quad_includes_fractional_bilinear_fringe_without_expanding_the_atlas_tile() {
        let mut vertices = Vec::new();
        let color = [0.15, 0.45, 0.75, 0.8];
        let tile = [12.0, 24.0, 20.0, 30.0];
        let bounds = [10.0, 12.0, 8.0, 6.0];
        quad(&mut vertices, bounds, tile, 1.25, color, (32, 32));
        assert_eq!(vertices.len(), 6);
        assert_eq!(vertices[0].pos, [-0.484375, 0.359375]);
        assert_eq!(vertices[2].uv, [21.75, 31.75]);
        assert!(vertices.iter().all(|v| v.tile == tile && v.color == color && v.radius == 1.25));
        quad(&mut vertices, bounds, [0.0; 4], 0.0, color, (32, 32));
        assert_eq!(vertices[6].pos, [-0.375, 0.25]);
        assert!(vertices[6..].iter().all(|v| v.radius == 0.0));
    }
    #[test] fn color_fonts_use_only_coverage() { let mut target = [0; 8]; monochrome_rgba(&[80, 0, 0, 80, 0, 0, 0, 0], &mut target); assert_eq!(target, [255,255,255,80,255,255,255,0]); } #[test] fn clip_is_clamped() { assert_eq!(scissor(Rect{x:-2.0,y:3.0,width:10.0,height:20.0},2.0,(12,24)),Some((0,6,12,18))); assert!(scissor(Rect{x:20.0,y:0.0,width:1.0,height:1.0},1.0,(12,24)).is_none()); } #[test] fn srgb_endpoints() { assert_eq!(linear(0.0),0.0); assert!((linear(1.0)-1.0).abs()<0.00001); } }
