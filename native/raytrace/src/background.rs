//! Raster scene background and fog prefix for direct view and lens composition.
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use crate::{gpu_types::{GpuPrimitive, GpuUniforms, CAPSULE, SPHERE}, scene::Scene};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position_radius: [f32; 4],
    local: [f32; 2],
    emission: [f32; 4],
    shape: u32,
    // World-space and shape-local displacement per world-space pixel.
    extrusion: [f32; 4],
}
const ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x2, 2 => Float32x4, 3 => Uint32, 4 => Float32x4];

// Private numeric geometry keys only; never use for security-sensitive or untrusted keys.
#[derive(Default)]
struct EndpointHasher(u64);
impl EndpointHasher {
    fn mix(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}
impl Hasher for EndpointHasher {
    fn finish(&self) -> u64 { self.0 }
    fn write_u32(&mut self, value: u32) { self.mix(value as u64); }
    fn write_u64(&mut self, value: u64) { self.mix(value); }
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks { self.mix(u64::from_le_bytes(chunk.try_into().unwrap())); }
        for &byte in chunks.remainder() { self.mix(byte as u64); }
    }
}
type Endpoint = (u32, u32, u32, u32);
fn endpoint(p: &GpuPrimitive, end: bool) -> Endpoint {
    let v = if end { p.b } else { p.a };
    // Canonicalize signed zero so exact geometric equality joins both representations.
    let bits = |x: f32| if x == 0.0 { 0 } else { x.to_bits() };
    (p.data[3], bits(v[0]), bits(v[1]), bits(v[2]))
}
fn normal(p: &GpuPrimitive) -> Option<[f32; 2]> {
    let d = [p.b[0]-p.a[0], p.b[1]-p.a[1]];
    let len = d[0].hypot(d[1]);
    if !len.is_finite() || len <= 1e-12 { return None; }
    Some([-d[1]/len, d[0]/len])
}
#[cfg(test)]
fn miter(n: [f32; 2], neighbors: &[([f32; 2], f32)], r: f32) -> [f32; 2] {
    if neighbors.len() != 2 { return [n[0]*r,n[1]*r]; }
    let other = neighbors.iter().map(|(v,_)| if v[0]*n[0]+v[1]*n[1] < 0.0 { [-v[0],-v[1]] } else { *v }).fold([0.0,0.0], |a,b| [a[0]+b[0],a[1]+b[1]]);
    let len = other[0].hypot(other[1]);
    if len < 1e-6 { return [n[0]*r,n[1]*r]; }
    let unit = [other[0]/len,other[1]/len];
    let width = (neighbors[0].1+neighbors[1].1)*0.5;
    let scale = (width/(unit[0]*n[0]+unit[1]*n[1]).abs().max(0.25)).min(width*4.0);
    [unit[0]*scale,unit[1]*scale]
}
#[derive(Default)]
struct Join {
    first: [([f32; 2], f32); 2],
    count: usize,
}
impl Join {
    fn push(&mut self, n: [f32; 2], r: f32) {
        if self.count < 2 { self.first[self.count] = (n, r); }
        self.count += 1;
    }
    fn miters(&self, n: [f32; 2], r: f32) -> ([f32; 2], [f32; 2]) {
        let fallback = || ([n[0]*r,n[1]*r], [n[0]*1.0,n[1]*1.0]);
        if self.count != 2 { return fallback(); }
        let other = self.first.iter().map(|(v,_)| if v[0]*n[0]+v[1]*n[1] < 0.0 { [-v[0],-v[1]] } else { *v }).fold([0.0,0.0], |a,b| [a[0]+b[0],a[1]+b[1]]);
        let len = other[0].hypot(other[1]);
        if len < 1e-6 { return fallback(); }
        let direction = [other[0]/len,other[1]/len];
        let denominator = (direction[0]*n[0]+direction[1]*n[1]).abs().max(0.25);
        let result = |width: f32| {
            let scale = (width/denominator).min(width*4.0);
            [direction[0]*scale,direction[1]*scale]
        };
        (result((self.first[0].1+self.first[1].1)*0.5), result((1.0_f32+1.0)*0.5))
    }
}

#[derive(Default)]
struct MeshWorkspace {
    segments: Vec<usize>,
    sort_keys: Vec<(usize, u32)>,
    sorted: Vec<usize>,
    normals: Vec<Option<[f32; 2]>>,
    endpoints: HashMap<Endpoint, Join, BuildHasherDefault<EndpointHasher>>,
    out: Vec<Vertex>,
}

fn v(pos: [f32; 3], radius: f32, local: [f32; 2], emission: [f32; 4], shape: u32, extrusion: [f32; 4]) -> Vertex {
    Vertex { position_radius: [pos[0],pos[1],pos[2],radius], local, emission, shape, extrusion }
}
fn offset(p: [f32; 3], n: [f32; 2], sign: f32) -> [f32; 3] { [p[0]+n[0]*sign,p[1]+n[1]*sign,p[2]] }
fn tri(out: &mut Vec<Vertex>, a: Vertex, b: Vertex, c: Vertex) { out.extend_from_slice(&[a,b,c]); }
fn cap(out: &mut Vec<Vertex>, p: [f32; 3], n: [f32; 2], r: f32, end: bool, color: [f32; 4]) {
    let tangent = [n[1],-n[0]];
    let direction = if end { 1.0 } else { -1.0 };
    let corner = |along: f32, side: f32| {
        let uv = [along*direction,side];
        let world = [tangent[0]*uv[0]+n[0]*uv[1],tangent[1]*uv[0]+n[1]*uv[1]];
        v(offset(p,[r*world[0],r*world[1]],1.0),r,[r*uv[0],r*uv[1]],color,2,[world[0],world[1],uv[0],uv[1]])
    };
    tri(out,corner(0.0,-1.0),corner(1.0,-1.0),corner(1.0,1.0));
    tri(out,corner(0.0,-1.0),corner(1.0,1.0),corner(0.0,1.0));
}
impl MeshWorkspace {
fn prepare(&mut self, scene: &Scene, max_bytes: u64) -> Result<&[Vertex], String> {
    let Self { segments, sort_keys, sorted, normals, endpoints, out } = self;
    segments.clear();
    normals.clear();
    endpoints.clear();
    out.clear();
    for (index, p) in scene.primitives.iter().enumerate() {
        normals.push(None);
        let Some(mat) = scene.materials.get(p.data[1] as usize) else { continue };
        if !p.a.iter().all(|x| x.is_finite()) || p.a[3] <= 0.0 || !mat.emission.iter().all(|x| x.is_finite()) { continue; }
        if p.data[0] == SPHERE {
            segments.push(index);
        } else if p.data[0] == CAPSULE && mat.emission[3] > 0.0 && p.b[3] == 1.0 && p.b.iter().all(|x| x.is_finite()) {
            if let Some(n) = normal(p) {
                normals[index] = Some(n);
                segments.push(index);
                for end in [false,true] { endpoints.entry(endpoint(p,end)).or_default().push(n,p.a[3]); }
            }
        }
    }
    // Compare the complete participating sequence and exact depth keys before reuse.
    let depth = |p: &GpuPrimitive| if p.data[0] == SPHERE { p.a[2]+p.a[3] } else { (p.a[2]+p.b[2])*0.5 };
    let unchanged = sort_keys.len() == segments.len() && segments.iter().zip(sort_keys.iter()).all(|(&index, &(old_index, bits))| {
        index == old_index && depth(&scene.primitives[index]).to_bits() == bits
    });
    if !unchanged {
        sort_keys.clear();
        sorted.clear();
        for &index in segments.iter() {
            sort_keys.push((index, depth(&scene.primitives[index]).to_bits()));
            sorted.push(index);
        }
        // The view is orthographic in -Z: smaller Z is farther. Stable tie order.
        sorted.sort_by(|a,b| depth(&scene.primitives[*a]).total_cmp(&depth(&scene.primitives[*b])));
    }
    for &index in sorted.iter() {
        let p = &scene.primitives[index];
        let mat = &scene.materials[p.data[1] as usize];
        let mut color = mat.emission;
        let a = [p.a[0],p.a[1],p.a[2]];
        if p.data[0] == SPHERE {
            color[3] = 1.0;
            let r = p.a[3];
            let at = |x: f32,y: f32| v([a[0]+x*r,a[1]+y*r,a[2]],r,[x*r,y*r],color,1,[x,y,x,y]);
            tri(out,at(-1.0,-1.0),at(1.0,-1.0),at(1.0,1.0));
            tri(out,at(-1.0,-1.0),at(1.0,1.0),at(-1.0,1.0));
        } else {
            color[3] = color[3].clamp(0.0,1.0);
            if color[3] == 0.0 { continue; }
            let b = [p.b[0],p.b[1],p.b[2]];
            let n = normals[index].unwrap();
            let start = &endpoints[&endpoint(p,false)];
            let end = &endpoints[&endpoint(p,true)];
            let (an, ae) = start.miters(n,p.a[3]);
            let (bn, be) = end.miters(n,p.a[3]);
            let av = |sign: f32| v(offset(a,an,sign),p.a[3],[0.0,sign*p.a[3]],color,0,[sign*ae[0],sign*ae[1],0.0,sign]);
            let bv = |sign: f32| v(offset(b,bn,sign),p.a[3],[0.0,sign*p.a[3]],color,0,[sign*be[0],sign*be[1],0.0,sign]);
            tri(out,av(-1.0),av(1.0),bv(1.0)); tri(out,av(-1.0),bv(1.0),bv(-1.0));
            if start.count == 1 { cap(out,a,n,p.a[3],false,color); }
            if end.count == 1 { cap(out,b,n,p.a[3],true,color); }
        }
        if (out.len() as u64).saturating_mul(std::mem::size_of::<Vertex>() as u64) > max_bytes || out.len() > u32::MAX as usize {
            return Err("background vertex buffer exceeds device budget".into());
        }
    }
    Ok(out)
}
}

#[cfg(test)]
fn mesh(scene: &Scene, max_bytes: u64) -> Result<Vec<Vertex>, String> {
    Ok(MeshWorkspace::default().prepare(scene, max_bytes)?.to_vec())
}

pub(crate) struct Background {
    target_view: wgpu::TextureView,
    _prefix: wgpu::Texture,
    prefix_group: wgpu::BindGroup,
    raster_group: wgpu::BindGroup,
    prefix_pipeline: wgpu::ComputePipeline,
    sky_pipeline: wgpu::RenderPipeline,
    mesh_pipeline: wgpu::RenderPipeline,
    vertices: wgpu::Buffer,
    workspace: MeshWorkspace,
    count: u32,
    dirty: bool,
}
fn vertex_buffer(device: &wgpu::Device, vertices: &[Vertex]) -> wgpu::Buffer {
    let bytes = bytemuck::cast_slice(vertices);
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("background-vertices"), contents: if bytes.is_empty() { &[0u8;4] } else { bytes }, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST })
}
fn entry(binding: u32, visibility: wgpu::ShaderStages, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry { wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None } }
fn uniform(visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    entry(0,visibility,wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<GpuUniforms>() as u64) })
}
fn texture(binding: u32, stage: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    entry(binding,stage,wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false })
}
fn sampler(binding: u32, stage: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry { entry(binding,stage,wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)) }
impl Background {
    pub(crate) fn new(device: &wgpu::Device, uniform_buffer: &wgpu::Buffer, fog_view: &wgpu::TextureView, fog_sampler: &wgpu::Sampler, scene: &Scene, size: (u32,u32), target_view: &wgpu::TextureView) -> Result<Self,String> {
        let limits = device.limits();
        if size.0 == 0 || size.1 == 0 || size.0 > limits.max_texture_dimension_2d || size.1 > limits.max_texture_dimension_2d || limits.max_texture_dimension_3d < 80 { return Err("background texture dimensions exceed device limits".into()); }
        let mut workspace = MeshWorkspace::default();
        let vertices = workspace.prepare(scene,limits.max_buffer_size)?;
        let vertex_buffer = vertex_buffer(device,vertices);
        let count = vertices.len() as u32;
        let prefix = device.create_texture(&wgpu::TextureDescriptor { label: Some("background-fog-prefix"), size: wgpu::Extent3d { width:80,height:50,depth_or_array_layers:13 }, mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D3,format:wgpu::TextureFormat::Rgba16Float,usage:wgpu::TextureUsages::STORAGE_BINDING|wgpu::TextureUsages::TEXTURE_BINDING,view_formats:&[] });
        let prefix_view = prefix.create_view(&Default::default());
        // The frame owns this raster target; the lens samples it when media is absent.
        let target_view = target_view.clone();
        let c = wgpu::ShaderStages::COMPUTE;
        let prefix_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label:Some("fog-prefix-layout"),entries:&[uniform(c),texture(1,c),sampler(2,c),entry(3,c,wgpu::BindingType::StorageTexture { access:wgpu::StorageTextureAccess::WriteOnly,format:wgpu::TextureFormat::Rgba16Float,view_dimension:wgpu::TextureViewDimension::D3 })] });
        let prefix_group = device.create_bind_group(&wgpu::BindGroupDescriptor { label:Some("fog-prefix-group"),layout:&prefix_layout,entries:&[
            wgpu::BindGroupEntry { binding:0,resource:uniform_buffer.as_entire_binding() },wgpu::BindGroupEntry { binding:1,resource:wgpu::BindingResource::TextureView(fog_view) },wgpu::BindGroupEntry { binding:2,resource:wgpu::BindingResource::Sampler(fog_sampler) },wgpu::BindGroupEntry { binding:3,resource:wgpu::BindingResource::TextureView(&prefix_view) }] });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label:Some("fog-prefix"),source:wgpu::ShaderSource::Wgsl(include_str!("shaders/fog_prefix.wgsl").into()) });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label:Some("fog-prefix"),bind_group_layouts:&[Some(&prefix_layout)],immediate_size:0 });
        let prefix_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor { label:Some("fog-prefix"),layout:Some(&layout),module:&module,entry_point:Some("main"),compilation_options:Default::default(),cache:None });
        let stages = wgpu::ShaderStages::VERTEX|wgpu::ShaderStages::FRAGMENT;
        let raster_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label:Some("background-raster-layout"),entries:&[uniform(stages),texture(1,wgpu::ShaderStages::FRAGMENT),sampler(2,wgpu::ShaderStages::FRAGMENT)] });
        let raster_group = device.create_bind_group(&wgpu::BindGroupDescriptor { label:Some("background-raster-group"),layout:&raster_layout,entries:&[wgpu::BindGroupEntry { binding:0,resource:uniform_buffer.as_entire_binding() },wgpu::BindGroupEntry { binding:1,resource:wgpu::BindingResource::TextureView(&prefix_view) },wgpu::BindGroupEntry { binding:2,resource:wgpu::BindingResource::Sampler(fog_sampler) }] });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label:Some("background"),source:wgpu::ShaderSource::Wgsl(include_str!("shaders/background.wgsl").into()) });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label:Some("background"),bind_group_layouts:&[Some(&raster_layout)],immediate_size:0 });
        let pipeline = |vs,fs,mesh: bool| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label:Some("background"),layout:Some(&layout),vertex:wgpu::VertexState { module:&module,entry_point:Some(vs),compilation_options:Default::default(),buffers:if mesh { &[Some(wgpu::VertexBufferLayout { array_stride:std::mem::size_of::<Vertex>() as u64,step_mode:wgpu::VertexStepMode::Vertex,attributes:&ATTRIBUTES })] } else { &[] } },
            fragment:Some(wgpu::FragmentState { module:&module,entry_point:Some(fs),compilation_options:Default::default(),targets:&[Some(wgpu::ColorTargetState { format:wgpu::TextureFormat::Rgba16Float,blend:if mesh { Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING) } else { None },write_mask:wgpu::ColorWrites::ALL })] }),primitive:Default::default(),depth_stencil:None,multisample:Default::default(),multiview_mask:None,cache:None });
        let sky_pipeline = pipeline("sky_vs","sky_fs",false);
        let mesh_pipeline = pipeline("mesh_vs","mesh_fs",true);
        Ok(Self { target_view,_prefix:prefix,prefix_group,raster_group,prefix_pipeline,sky_pipeline,mesh_pipeline,vertices:vertex_buffer,workspace,count,dirty:true })
    }
    pub(crate) fn view(&self) -> &wgpu::TextureView { &self.target_view }
    pub(crate) fn is_dirty(&self) -> bool { self.dirty }
    pub(crate) fn invalidate(&mut self) { self.dirty = true; }
    pub(crate) fn mark_clean(&mut self) { self.dirty = false; }
    pub(crate) fn refresh(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> Result<(),String> {
        let vertices = self.workspace.prepare(scene,device.limits().max_buffer_size)?;
        let bytes: &[u8] = bytemuck::cast_slice(vertices);
        if bytes.len() as u64 > self.vertices.size() {
            self.vertices = vertex_buffer(device,vertices);
        } else if !bytes.is_empty() {
            queue.write_buffer(&self.vertices, 0, bytes);
        }
        self.count = vertices.len() as u32;
        self.dirty = true;
        Ok(())
    }
    pub(crate) fn encode(&mut self, encoder: &mut wgpu::CommandEncoder, fog: Option<wgpu::ComputePassTimestampWrites<'_>>, raster: Option<wgpu::RenderPassTimestampWrites<'_>>) {
        if self.dirty {
          let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label:Some("background-fog-prefix"),timestamp_writes:fog });
          pass.set_pipeline(&self.prefix_pipeline); pass.set_bind_group(0,&self.prefix_group,&[]); pass.dispatch_workgroups(10,7,1); }
        { let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor { label:Some("background-raster"),color_attachments:&[Some(wgpu::RenderPassColorAttachment { view:&self.target_view,depth_slice:None,resolve_target:None,ops:wgpu::Operations { load:wgpu::LoadOp::Clear(wgpu::Color::BLACK),store:wgpu::StoreOp::Store } })],timestamp_writes:raster,..Default::default() });
          pass.set_bind_group(0,&self.raster_group,&[]); pass.set_pipeline(&self.sky_pipeline); pass.draw(0..3,0..1);
          if self.count > 0 { pass.set_pipeline(&self.mesh_pipeline); pass.set_vertex_buffer(0,self.vertices.slice(..)); pass.draw(0..self.count,0..1); } }
        self.dirty = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Frozen pre-workspace traversal, joins and sorting for byte-for-byte comparisons.
    fn reference_mesh(scene: &Scene) -> Vec<Vertex> {
        let mut segments = Vec::new();
        for p in &scene.primitives {
            let Some(mat) = scene.materials.get(p.data[1] as usize) else { continue };
            if !p.a.iter().all(|x| x.is_finite()) || p.a[3] <= 0.0 || !mat.emission.iter().all(|x| x.is_finite()) { continue; }
            if p.data[0] == SPHERE || (p.data[0] == CAPSULE && mat.emission[3] > 0.0 && p.b[3] == 1.0 && p.b.iter().all(|x| x.is_finite()) && normal(p).is_some()) { segments.push(p); }
        }
        let mut endpoints: HashMap<Endpoint, Vec<([f32;2],f32)>> = HashMap::new();
        for p in &segments {
            if p.data[0] != CAPSULE { continue; }
            let n = normal(p).unwrap();
            for end in [false,true] { endpoints.entry(endpoint(p,end)).or_default().push((n,p.a[3])); }
        }
        segments.sort_by(|a,b| {
            let depth = |p: &GpuPrimitive| if p.data[0] == SPHERE { p.a[2]+p.a[3] } else { (p.a[2]+p.b[2])*0.5 };
            depth(a).total_cmp(&depth(b))
        });
        let mut out = Vec::new();
        for p in segments {
            let mut color = scene.materials[p.data[1] as usize].emission;
            let a = [p.a[0],p.a[1],p.a[2]];
            if p.data[0] == SPHERE {
                color[3] = 1.0;
                let r = p.a[3];
                let at = |x: f32,y: f32| v([a[0]+x*r,a[1]+y*r,a[2]],r,[x*r,y*r],color,1,[x,y,x,y]);
                tri(&mut out,at(-1.0,-1.0),at(1.0,-1.0),at(1.0,1.0));
                tri(&mut out,at(-1.0,-1.0),at(1.0,1.0),at(-1.0,1.0));
            } else {
                color[3] = color[3].clamp(0.0,1.0);
                if color[3] == 0.0 { continue; }
                let b = [p.b[0],p.b[1],p.b[2]];
                let n = normal(p).unwrap();
                let an = miter(n,&endpoints[&endpoint(p,false)],p.a[3]);
                let bn = miter(n,&endpoints[&endpoint(p,true)],p.a[3]);
                let unit_neighbors = |end| endpoints[&endpoint(p,end)].iter().map(|(normal,_)| (*normal,1.0)).collect::<Vec<_>>();
                let ae = miter(n,&unit_neighbors(false),1.0);
                let be = miter(n,&unit_neighbors(true),1.0);
                let av = |sign: f32| v(offset(a,an,sign),p.a[3],[0.0,sign*p.a[3]],color,0,[sign*ae[0],sign*ae[1],0.0,sign]);
                let bv = |sign: f32| v(offset(b,bn,sign),p.a[3],[0.0,sign*p.a[3]],color,0,[sign*be[0],sign*be[1],0.0,sign]);
                tri(&mut out,av(-1.0),av(1.0),bv(1.0)); tri(&mut out,av(-1.0),bv(1.0),bv(-1.0));
                if endpoints[&endpoint(p,false)].len() == 1 { cap(&mut out,a,n,p.a[3],false,color); }
                if endpoints[&endpoint(p,true)].len() == 1 { cap(&mut out,b,n,p.a[3],true,color); }
            }
        }
        out
    }
    #[test] fn workspace_matches_previous_mesh_and_recovers() {
        let mut workspace = MeshWorkspace::default();
        let mut scene = Scene::reference(true);
        for step in 0..7 {
            match step {
                1 | 2 => for p in &mut scene.primitives {
                    p.a[0] += 0.013; p.a[1] -= 0.007;
                    if p.data[0] == CAPSULE { p.b[0] += 0.013; p.b[1] -= 0.007; }
                },
                3 => {
                    let mut ramps = scene.ramps;
                    ramps.curve_width = pion_ui::ScalarRamp::flat(0.35);
                    ramps.particle_size = pion_ui::ScalarRamp::flat(0.7);
                    ramps.curve_brightness = pion_ui::ScalarRamp::flat(0.3);
                    assert!(scene.set_ramps(ramps));
                    for (i, p) in scene.primitives.iter_mut().enumerate() { p.a[3] *= 0.4 + (i % 7) as f32 * 0.1; }
                    for (i, mat) in scene.materials.iter_mut().enumerate() { mat.emission[0] *= 0.25 + (i % 5) as f32 * 0.15; mat.emission[3] *= 0.5; }
                },
                4 => for mat in &mut scene.materials { mat.emission[3] = 0.0; },
                5 => for mat in &mut scene.materials { mat.emission[3] = 0.75; },
                6 => { scene.primitives.reverse(); for p in scene.primitives.iter_mut().take(8) { p.a[2] += 0.01; } },
                _ => {},
            }
            let expected = reference_mesh(&scene);
            let actual = workspace.prepare(&scene,u64::MAX).unwrap();
            assert_eq!(bytemuck::cast_slice::<Vertex,u8>(actual),bytemuck::cast_slice::<Vertex,u8>(&expected),"step {step}");
            if !expected.is_empty() {
                assert!(workspace.prepare(&scene,4).is_err());
                let recovered = workspace.prepare(&scene,u64::MAX).unwrap();
                assert_eq!(bytemuck::cast_slice::<Vertex,u8>(recovered),bytemuck::cast_slice::<Vertex,u8>(&expected));
            }
        }
    }
    #[test] fn endpoint_keys_canonicalize_zero_and_keep_owners() {
        let scene = Scene::reference(false);
        let mut p = *scene.primitives.iter().find(|p| p.data[0] == CAPSULE).unwrap();
        p.a = [-0.0,0.0,-0.0,1.0];
        let zero = endpoint(&p,false);
        p.a = [0.0,-0.0,0.0,1.0];
        assert_eq!(zero,endpoint(&p,false));
        let mut joins: HashMap<Endpoint, usize, BuildHasherDefault<EndpointHasher>> = HashMap::default();
        joins.insert(zero,1);
        assert_eq!(joins.get(&endpoint(&p,false)),Some(&1));
        p.data[3] = p.data[3].wrapping_add(1);
        joins.insert(endpoint(&p,false),2);
        assert_eq!(joins.len(),2);
        assert_eq!(joins.get(&zero),Some(&1));
        assert_eq!(joins.get(&endpoint(&p,false)),Some(&2));
        let mut a = EndpointHasher::default(); let mut b = EndpointHasher::default();
        a.write_u32(42); a.write_u64(123); a.write(b"endpoint-test");
        b.write_u32(42); b.write_u64(123); b.write(b"endpoint-test");
        assert_eq!(a.finish(),b.finish());
    }
    #[test] fn paired_miters_match_independent_reference() {
        let cases: &[([f32; 2], f32, &[([f32; 2], f32)])] = &[
            ([0.0,1.0],0.3,&[]),
            ([0.0,1.0],0.3,&[([0.0,1.0],0.3)]),
            ([0.0,1.0],0.3,&[([0.0,1.0],0.3),([0.6,-0.8],0.7)]),
            ([0.0,1.0],0.3,&[([0.0,0.0],0.3),([0.0,0.0],0.7)]),
            ([0.0,1.0],0.3,&[([0.0,1.0],0.3),([0.6,0.8],0.7),([-0.6,0.8],0.5)]),
        ];
        for &(n,r,nodes) in cases {
            let mut join = Join::default();
            for &(normal,width) in nodes { join.push(normal,width); }
            let (actual,unit) = join.miters(n,r);
            let unit_nodes: Vec<_> = nodes.iter().map(|(normal,_)| (*normal,1.0)).collect();
            assert_eq!(actual.map(f32::to_bits),miter(n,nodes,r).map(f32::to_bits));
            assert_eq!(unit.map(f32::to_bits),miter(n,&unit_nodes,1.0).map(f32::to_bits));
        }
    }
    #[test] fn shaders_validate() {
        for source in [include_str!("shaders/background.wgsl"),include_str!("shaders/fog_prefix.wgsl")] {
            let module = naga::front::wgsl::parse_str(source).unwrap();
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(),naga::valid::Capabilities::all()).validate(&module).unwrap();
        }
    }
    #[test] fn scene_mesh_finite_and_bounded() {
        let scene = Scene::reference(true);
        let vertices = mesh(&scene,u64::MAX).unwrap();
        assert!(!vertices.is_empty());
        assert!(vertices.iter().all(|v| v.position_radius.iter().chain(v.local.iter()).chain(v.emission.iter()).chain(v.extrusion.iter()).all(|x| x.is_finite())));
        assert!(mesh(&scene,4).is_err());
        assert!(vertices.iter().all(|v| (0.0..=1.0).contains(&v.emission[3])));
    }
    #[test] fn zero_opacity_and_depth_order() {
        let mut scene = Scene::reference(false);
        for material in &mut scene.materials { material.emission[3] = 0.0; }
        let vertices = mesh(&scene,u64::MAX).unwrap();
        assert!(vertices.iter().all(|v| v.shape == 1));
        let depths: Vec<f32> = vertices.chunks_exact(6).map(|chunk| chunk[0].position_radius[2]+chunk[0].position_radius[3]).collect();
        assert!(depths.windows(2).all(|w| w[0] <= w[1]));
    }
    #[test] fn thin_geometry_expands_and_preserves_shared_join_and_opacity() {
        let mut scene = Scene::reference(false);
        let mut first = *scene.primitives.iter().find(|p| p.data[0] == CAPSULE && p.b[3] == 1.0).unwrap();
        let r = 0.00001;
        first.a = [0.0,0.0,0.0,r]; first.b = [0.1,0.0,0.0,1.0];
        let mut second = first;
        second.a = [0.1,0.0,0.0,r]; second.b = [0.2,0.0,0.0,1.0];
        scene.primitives = vec![first,second];
        scene.materials[first.data[1] as usize].emission[3] = 0.5;
        let vertices = mesh(&scene,u64::MAX).unwrap();
        assert_eq!(vertices.len(), 6*2 + 6*2); // only the two outer caps
        assert!(vertices.iter().all(|v| v.emission[3] == 0.5));
        let pixel = 1.0/101.0; // odd physical height
        let sides = &vertices[..6];
        let min_y = sides.iter().map(|v| v.position_radius[1]+v.extrusion[1]*pixel).fold(f32::INFINITY,f32::min);
        let max_y = sides.iter().map(|v| v.position_radius[1]+v.extrusion[1]*pixel).fold(f32::NEG_INFINITY,f32::max);
        assert!(min_y < -pixel && max_y > pixel);
        let join_a = &vertices[2];
        let join_b = &vertices[12+1];
        assert_eq!(join_a.position_radius, join_b.position_radius);
        assert_eq!(join_a.extrusion, join_b.extrusion);
        scene.materials[first.data[1] as usize].emission[3] = 0.0;
        assert!(mesh(&scene,u64::MAX).unwrap().is_empty());
        scene.materials[first.data[1] as usize].emission[3] = 1.0;
        assert!(mesh(&scene,u64::MAX).unwrap().iter().all(|v| v.emission[3] == 1.0));
        let shader = include_str!("shaders/background.wgsl");
        assert!(shader.contains("u.post.w >= 0.5"));
        assert!(shader.contains("2.0*in.radius/pixel"));
    }
    #[test] fn thin_sphere_quad_expands_in_both_axes() {
        let mut scene = Scene::reference(false);
        let mut sphere = *scene.primitives.iter().find(|p| p.data[0] == SPHERE).unwrap();
        sphere.a = [0.0,0.0,0.0,0.00001];
        scene.primitives = vec![sphere];
        let vertices = mesh(&scene,u64::MAX).unwrap();
        assert_eq!(vertices.len(), 6);
        assert!(vertices.iter().all(|v| v.extrusion[0].abs() == 1.0 && v.extrusion[1].abs() == 1.0));
    }
    #[test] fn miter_join_shared() {
        let a = [0.0,1.0]; let b = [-0.6,0.8]; let nodes = [(a,1.0),(b,1.0)];
        let x = miter(a,&nodes,1.0); let y = miter(b,&nodes,1.0);
        assert!((x[0]-y[0]).abs()<1e-6 && (x[1]-y[1]).abs()<1e-6);
    }
}
