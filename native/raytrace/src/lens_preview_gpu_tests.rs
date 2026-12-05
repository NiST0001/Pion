// Included by renderer::tests::lens_preview. All input and output live in the
// headless fixture and exercise the active renderer.
use super::{finish_hardware_fixture, lens_hardware_fixture, Renderer};
use crate::glass_surface::GlassSurface;
use crate::panel::{Control, PanelDraw, PanelEdit};
use crate::ui_material::{UiLight, UiLightShape, UiMaterialSnapshot};

const W: u32 = 128;
const H: u32 = 64;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

#[cfg(target_os = "linux")]
mod lamp_cache_gpu_tests { include!("lamp_cache_gpu_tests.rs"); }
include!("composer_corner_pixels.rs");
include!("lens_front_core_gpu_tests.rs");
include!("lens_rear_reflection_gpu_tests.rs");
include!("lens_lamp_bevel_gpu_tests.rs");
include!("lens_tail_profile_gpu_tests.rs");
include!("lens_contour_softness_gpu_tests.rs");
include!("lens_seam_gpu_tests.rs");
include!("lens_seam_coat_gpu_tests.rs");
include!("lens_partial_contact_gpu_tests.rs");
include!("lens_reflection_dynamics_probe.rs");

fn edit(r: &mut Renderer, control: Control, value: f32) {
    r.apply_panel_edit(PanelEdit::scalar(control, value)).unwrap();
}

fn media(f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    media_at(W, H, f)
}

fn media_at(width: u32, height: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    (0..width * height).flat_map(|i| f(i % width, i / width)).collect()
}

// Opt-in test input only. Caller owns decoding and helper lifecycle.
fn reference_rgba(variable: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(std::env::var_os(variable)?).unwrap();
    let mut rgba = vec![0; 2880 * 2880 * 4];
    file.read_exact(&mut rgba).unwrap();
    assert_eq!(file.read(&mut [0]).unwrap(), 0, "unexpected trailing {variable} data");
    Some(rgba)
}

fn unknown(context: &str) -> ! {
    eprintln!("LENS {context}: completion unknown; retaining GPU owners");
    loop { std::thread::park(); }
}

fn readback(r: &Renderer, size: usize, encode: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Buffer)) -> Vec<u8> {
    let scope = r.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let buffer = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("lens preview readback"), size: size as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false,
    });
    let mut encoder = r.device.create_command_encoder(&Default::default());
    encode(&mut encoder, &buffer);
    r.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
    if let Err(e) = r.device.poll(wgpu::PollType::wait_indefinitely()) {
        unknown(&e.to_string());
    }
    if let Some(error) = pollster::block_on(scope.pop()) { panic!("lens readback validation: {error}"); }
    rx.recv().expect("lens readback callback missing after completion").expect("lens map failed");
    let mapped = buffer.get_mapped_range(..).unwrap();
    let bytes = mapped.to_vec();
    drop(mapped);
    buffer.unmap();
    bytes
}

fn copy_display(encoder: &mut wgpu::CommandEncoder, dst: &wgpu::Buffer, src: &wgpu::Texture, stride: u32) {
    let size = src.size();
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: src, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: dst, layout: wgpu::TexelCopyBufferLayout {
            offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(size.height),
        } }, size,
    );
}

fn lane(p: &[u8], c: usize) -> f32 {
    f32::from_ne_bytes(p[4*c..4*c+4].try_into().unwrap())
}

struct Frame {
    rgba: Vec<u8>,
    guide: Vec<[f32; 4]>,
    bytes: Vec<u8>,
    hdr: Vec<[f32; 4]>,
    reflected: Vec<[f32; 4]>,
}

struct Probe {
    target: wgpu::Texture,
    view: wgpu::TextureView,
    unpack: wgpu::ComputePipeline,
    unpacked: wgpu::Buffer,
    inputs: wgpu::BindGroup,
}

impl Probe {
    fn new(r: &Renderer) -> Self {
        let size = r.frame.hdr.size();
        Self::with_target(r, size.width, size.height)
    }

    fn with_target(r: &Renderer, width: u32, height: u32) -> Self {
        let raster = r.frame.hdr.size();
        let n = (raster.width * raster.height) as usize;
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let target = r.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lens preview offscreen"), size, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: FORMAT, view_formats: &[],
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        });
        let view = target.create_view(&Default::default());
        // Read exact texels from production bindings without adding COPY_SRC usage.
        let shader = r.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lens test HDR readback"), source: wgpu::ShaderSource::Wgsl(r#"
@group(0) @binding(0) var composite: texture_2d<f32>;
@group(0) @binding(1) var reflected: texture_2d<f32>;
@group(0) @binding(2) var guide: texture_2d<f32>;
@group(0) @binding(3) var<storage, read_write> pixels: array<vec4f>;
@compute @workgroup_size(8,8) fn unpack(@builtin(global_invocation_id) id: vec3u) {
    let size = textureDimensions(composite);
    if (any(id.xy >= size)) { return; }
    let i = id.y * size.x + id.x;
    pixels[i] = textureLoad(guide, vec2i(id.xy), 0);
    pixels[size.x * size.y + i] = textureLoad(composite, vec2i(id.xy), 0);
    pixels[2u * size.x * size.y + i] = textureLoad(reflected, vec2i(id.xy), 0);
}"#.into()),
        });
        let mut entries: Vec<_> = (0..3).map(|binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }).collect();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        let inputs_layout = r.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lens readback inputs"), entries: &entries,
        });
        let layout = r.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lens readback layout"), bind_group_layouts: &[Some(&inputs_layout)], immediate_size: 0,
        });
        let unpack = r.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("lens test HDR readback"), layout: Some(&layout), module: &shader,
            entry_point: Some("unpack"), compilation_options: Default::default(), cache: None,
        });
        let unpacked = r.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lens test unpacked HDR and guide"), size: (48 * n) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false,
        });
        let hdr_view = r.frame.hdr.create_view(&Default::default());
        let reflection_view = r.frame.reflected.create_view(&Default::default());
        let guide_view = r.frame.guide.create_view(&Default::default());
        let inputs = r.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lens test HDR inputs"), layout: &inputs_layout, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&hdr_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&reflection_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&guide_view) },
                wgpu::BindGroupEntry { binding: 3, resource: unpacked.as_entire_binding() },
            ],
        });
        Self { target, view, unpack, unpacked, inputs }
    }

    fn draw(&self, r: &mut Renderer, label: &str) -> Frame {
        self.draw_with(r, label, 1.0, false)
    }

    fn draw_with(&self, r: &mut Renderer, label: &str, scale: f32, forced_colors: bool) -> Frame {
        if let Err(error) = r.render_into(false, &PanelDraw::default(), scale, forced_colors, &self.target, &self.view) {
            if r.finish().is_err() { unknown(&error); }
            panic!("{label}: {error}");
        }
        let size = self.target.size();
        let raster = r.frame.hdr.size();
        let n = (raster.width * raster.height) as usize;
        let alignment = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let stride = (4 * size.width).div_ceil(alignment) * alignment;
        let display_end = (stride * size.height) as usize;
        let raw = readback(r, display_end + 48 * n, |encoder, dst| {
            copy_display(encoder, dst, &self.target, stride);
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&self.unpack);
                pass.set_bind_group(0, &self.inputs, &[]);
                pass.dispatch_workgroups(raster.width.div_ceil(8), raster.height.div_ceil(8), 1);
            }
            encoder.copy_buffer_to_buffer(&self.unpacked, 0, dst, display_end as u64, (48 * n) as u64);
        });
        if !forced_colors {
            assert!(!r.needs_frame(false), "{label}: static frame failed to settle");
        }
        let (display, optics) = raw.split_at(display_end);
        let rgba: Vec<u8> = display.chunks_exact(stride as usize)
            .flat_map(|row| row[..4 * size.width as usize].iter().copied()).collect();
        let vec4 = |start: usize| optics[start*n..(start+16)*n].chunks_exact(16)
            .map(|p| std::array::from_fn(|c| lane(p, c))).collect();
        let mut bytes = rgba.clone();
        bytes.extend_from_slice(optics);
        Frame { rgba, guide: vec4(0), hdr: vec4(16), reflected: vec4(32), bytes }
    }
}

fn idx(x: u32, y: u32) -> usize { (y * W + x) as usize }
fn code(frame: &Frame, x: u32, y: u32) -> u8 { frame.rgba[4*idx(x,y)] }
fn energy(p: [f32; 4]) -> f32 { 0.2126*p[0] + 0.7152*p[1] + 0.0722*p[2] }
fn close_code(actual: u8, expected: u8) -> bool { actual.abs_diff(expected) <= 2 }

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn glass_reflection_recipe_keeps_transmission_and_direct_lights() {
    use crate::glass_surface::ChatGlassSurface;
    use super::{lens_hardware_fixture_with_options, RenderOptions};

    let viewport = [W as f32, H as f32];
    let surface = |x, y, width, height, corner_radius| GlassSurface {
        x, y, width, height, corner_radius, viewport_width: viewport[0], viewport_height: viewport[1],
    };
    let patch = |surface| ChatGlassSurface { surface, clip: [0.0, 0.0, viewport[0], viewport[1]] };
    let light = |id, center| UiLight { id, center, viewport, power: 0.4, color: [1.0, 0.26, 0.02],
        shape: UiLightShape::Segment { end: [center[0] + 4.0, center[1]], stroke: 2.0 } };
    let centers = [[25.5, 20.5], [65.5, 19.5], [104.5, 31.5], [69.5, 43.5]];
    // >8 emitters exercise the optical tile mask in the full recipe. The
    // unchanged resolve must keep the direct cores in either recipe.
    let lamps: Vec<_> = centers.into_iter().chain((0..5).map(|i| [8.5 + 9.0 * i as f32, 59.5]))
        .enumerate().map(|(i, xy)| light(i as u64 + 1, xy)).collect();
    let pixels = media(|x, y| [35 + 10 * (x % 7) as u8, 80 + 5 * (y % 7) as u8, 98, 255]);
    let run = |glass_reflections| {
        let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
            RenderOptions { glass_reflections, ..Default::default() });
        r.set_glass_panels(None, None).unwrap();
        r.set_oneiron_ui(true).unwrap();
        r.set_glass_surface(surface(44.0, 28.25, 47.0, 26.0, 0.0)).unwrap();
        r.set_oneiron_layout_glass(&[patch(surface(51.0, 8.0, 31.0, 23.0, 3.0))],
            &[(patch(surface(91.0, 19.0, 31.0, 28.0, 3.0)), 0.40)],
            &[patch(surface(6.0, 8.0, 38.0, 25.0, 0.0))]).unwrap();
        for (c, v) in [(Control::ReflectionStrength, 0.8), (Control::ReflectionRoughness, 0.1),
            (Control::EdgeWidth, 0.07), (Control::Opacity, 0.55), (Control::BackgroundBlur, 0.4)] {
            edit(&mut r, c, v);
        }
        r.update_media_background(1, 1, W, H, &pixels).unwrap();
        let probe = Probe::new(&r);
        let unlit = probe.draw(&mut r, "no direct lamp source");
        r.set_ui_lights(&lamps).unwrap();
        let lit = probe.draw(&mut r, "finite orange lamps");
        r.set_layout_glass(&[], Some(patch(surface(61.0, 34.0, 20.0, 20.0, 10.0)))).unwrap();
        let mounted = probe.draw(&mut r, "mounted disc over structural glass");
        finish_hardware_fixture(&r, &errors);
        (unlit, lit, mounted)
    };
    let (off_unlit, off_lit, off_mounted) = run(false);
    no_reflection(&off_unlit, "off rear W");
    no_reflection(&off_lit, "off lamp R and rear W");
    no_reflection(&off_mounted, "off mounted lamp R and rear W");
    assert!(off_lit.hdr == off_unlit.hdr, "direct lamp altered raw T");
    for (xy, owner) in centers.into_iter().zip([3100.0, 3101.0, 3102.0, 3000.0]) {
        let (x, y) = (xy[0] as u32 + 1, xy[1] as u32);
        assert_eq!(off_lit.guide[idx(x, y)][3], owner);
        assert!(energy(off_lit.hdr[idx(x, y)]) > 0.01, "missing glass transmission at {x},{y}");
        let direct = linear_pixel(&off_lit, W, x, y)[0] - linear_pixel(&off_unlit, W, x, y)[0];
        assert!(direct > 0.25, "missing direct orange core over receiver {owner}: {direct}");
    }
    let (on_unlit, on_lit, on_mounted) = run(RenderOptions::default().glass_reflections);
    let peak = |frame: &Frame| frame.reflected.iter().copied().map(energy).fold(0.0, f32::max);
    eprintln!("LENS recipe raw peaks: off={} on-W={} on-R+W={} mounted-on={}",
        peak(&off_lit), peak(&on_unlit), peak(&on_lit), peak(&on_mounted));
    assert!(peak(&on_unlit) > 0.001, "lit wallpaper must produce external W in the full recipe");
    for xy in centers {
        let i = idx(xy[0] as u32 + 1, xy[1] as u32);
        assert!(energy(on_lit.reflected[i]) - energy(on_unlit.reflected[i]) > 0.001,
            "finite lamp must contribute R in the full recipe at {xy:?}");
    }
    let mount = idx(70, 43);
    assert_eq!(off_mounted.guide[mount][3], 3100.0);
    assert!(energy(on_mounted.reflected[mount]) > 0.001, "mounted disc must reflect its lamp");
    for (on, off) in [(&on_unlit, &off_unlit), (&on_lit, &off_lit), (&on_mounted, &off_mounted)] {
        check_additive_hdr(on, off);
        assert!(on.guide == off.guide, "coverage or geometry changed across recipes");
        assert!(on.hdr.iter().zip(&off.hdr).all(|(a, b)| a[3] == b[3]), "AA guide keys changed");
        assert!(on.reflected.iter().zip(&off.reflected).all(|(a, b)| a[3] == b[3]), "transient coverage changed");
    }
}

fn no_reflection(frame: &Frame, label: &str) {
    for (i, p) in frame.reflected.iter().enumerate() {
        assert_eq!(p[..3], [0.0; 3], "{label}: nonzero raw R at {i}: {p:?}");
    }
}

// A center guide may miss a valid subpixel bevel, or show a front-going
// normal. Use geometry to prove *zero full-footprint support* instead.
// The looser outer annulus here ignores finite-screen and occlusion loss;
// those are checked separately in the directed rear-plane fixture.
#[derive(Clone, Copy)]
struct RearGeometry {
    center: [f64; 2], half: [f64; 2], scale: [f64; 2],
    corner: f64, edge: f64, top: f64,
}

fn rear_geometry(r: &Renderer, width: u32, height: u32) -> Vec<RearGeometry> {
    let h = f64::from(height);
    r.scene.primitives.iter().filter(|p| (3000..=3003).contains(&p.data[3])).map(|p| {
        let ellipse = p.data[0] == 3;
        let radius = f64::from(p.b[0].min(p.b[1]));
        RearGeometry {
            center: [f64::from(width) - 0.5 + h * (f64::from(p.a[0]) - f64::from(0.8_f32)),
                h * (0.5 - f64::from(p.a[1])) - 0.5],
            half: [p.b[0], p.b[1]].map(|v| h * if ellipse { radius } else { f64::from(v) }),
            scale: [p.b[0], p.b[1]].map(|v| if ellipse { f64::from(v) / radius } else { 1.0 }),
            corner: h * if ellipse { radius } else { f64::from(p.a[3]) },
            edge: h * f64::from(p.b[3]),
            top: f64::from(p.a[2]) + f64::from(p.b[2]),
        }
    }).collect()
}

impl RearGeometry {
    fn q(self, abs_local: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|a| abs_local[a] / self.scale[a] - self.half[a] + self.corner)
    }

    fn distance(self, q: [f64; 2]) -> f64 {
        q[0].max(0.0).hypot(q[1].max(0.0)) + q[0].max(q[1]).min(0.0) - self.corner
    }
}

fn rear_footprint_possible(i: usize, width: u32, geometry: &[RearGeometry]) -> bool {
    let px = [(i % width as usize) as f64, (i / width as usize) as f64];
    geometry.iter().any(|g| {
        let a: [f64; 2] = std::array::from_fn(|k| (px[k] - g.center[k]).abs());
        g.edge > 0.0 && g.top > 0.0 &&
            g.distance(g.q(a.map(|x| (x - 0.5).max(0.0)))) <= 0.001 &&
            g.distance(g.q(a.map(|x| x + 0.5))) >= -0.16 * g.edge - 0.001
    })
}

fn no_reflection_outside_rear_footprint(r: &Renderer, frame: &Frame, width: u32, height: u32, label: &str) {
    let geometry = rear_geometry(r, width, height);
    for (i, p) in frame.reflected.iter().enumerate() {
        if !rear_footprint_possible(i, width, &geometry) {
            assert_eq!(p[..3], [0.0; 3], "{label}: nonzero raw R outside rear footprint at {i}: {p:?}");
        }
    }
}

// The core suite shares only readback here. A same-depth flat guide at
// all four diagonal neighbors brackets the whole center pixel inside the
// convex flat face. Do not use a point guide to prove exterior support.
fn no_reflection_outside_rear_hits(frame: &Frame, width: u32, height: u32, label: &str) {
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let i = (y * width + x) as usize;
            let g = frame.guide[i];
            if g[3] != 0.0 && g[..2] == [0.0; 2] && [y-1, y+1].into_iter().all(|j|
                [x-1, x+1].into_iter().all(|k| frame.guide[(j * width + k) as usize] == g)) {
                assert_eq!(frame.reflected[i][..3], [0.0; 3], "{label}: R inside flat face at {x},{y}");
            }
        }
    }
}

fn linear_pixel(frame: &Frame, width: u32, x: u32, y: u32) -> [f32; 3] {
    let i = (4 * (y * width + x)) as usize;
    assert_eq!(frame.rgba[i + 3], 255, "unexpected resolve alpha at {x},{y}");
    std::array::from_fn(|c| pion_ui::color::srgb_to_linear(frame.rgba[i + c] as f32 / 255.0))
}

fn close_rgb(actual: [f32; 3], expected: [f32; 3], tolerance: f32, label: &str) {
    assert!((0..3).all(|c| (actual[c] - expected[c]).abs() <= tolerance),
        "{label}: decoded resolve RGB {actual:?}, expected {expected:?}");
}

fn check_additive_hdr(on: &Frame, transmission: &Frame) {
    for (i, ((hdr, r), t)) in on.hdr.iter().zip(&on.reflected).zip(&transmission.hdr).enumerate() {
        for c in 0..3 {
            let expected = t[c] + r[c];
            // Both storage reads have independent half-float rounding.
            assert!((hdr[c] - expected).abs() <= 0.002 * expected + 0.000001,
                "HDR differs from T+R at {i} channel {c}: {} vs {expected}", hdr[c]);
        }
    }
}

#[derive(Debug)]
struct RingEnergy { hole: f32, peak: f32, shoulders: f32, total: f32 }

fn ring_energy(on: &Frame, cx: f32) -> RingEnergy {
    let mut stats = RingEnergy { hole: 0.0, peak: 0.0, shoulders: 0.0, total: 0.0 };
    let mut hole_count = 0;
    for y in 17..47 { for x in 20..108 {
        let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - 32.0);
        let v = energy(on.reflected[idx(x,y)]);
        if d < 4.0 { stats.hole += v; hole_count += 1; }
        if (7.0..13.0).contains(&d) { stats.peak = stats.peak.max(v); }
        if (d - 10.0).abs() >= 3.0 { stats.shoulders += v; }
        stats.total += v;
    }}
    stats.hole /= hole_count as f32;
    stats
}

fn check_stack(r: &mut Renderer, probe: &Probe, slab: GlassSurface, single: &Frame, bare: &Frame) {
    let i = idx(63, 30); // Parallel faces on every registered surface at this point.
    assert!(r.set_glass_panels(Some(slab), None).unwrap());
    let coplanar = probe.draw(r, "coincident input and sidebar");
    assert_eq!(coplanar.hdr[i], single.hdr[i], "same-depth glass attenuated twice");
    assert!(r.set_glass_panels(None, None).unwrap());
    r.set_ui_materials(UiMaterialSnapshot {
        glass: Some(GlassSurface { x: 48.0, y: 16.0, width: 32.0, height: 32.0, corner_radius: 16.0, ..slab }),
        emission: None,
    }).unwrap();
    let stacked = probe.draw(r, "input plus depth-separated attachment");
    assert_eq!(stacked.guide[i][3], 3001.0);
    assert!(stacked.guide[i][2] + 0.15 < single.guide[i][2], "guide missed the front slab");
    for c in 0..3 {
        // Identical interfaces and thickness: two slabs multiply the measured
        // single-layer gain, including Beer absorption, independently per RGB.
        let expected = single.hdr[i][c].powi(2) / bare.hdr[i][c];
        assert!((stacked.hdr[i][c] - expected).abs() < 0.003 * expected,
            "stack channel {c}: {} vs {expected}", stacked.hdr[i][c]);
    }
    r.set_ui_materials(Default::default()).unwrap();
    assert!(probe.draw(r, "removed attachment").bytes == single.bytes,
        "removed stack layer changed the original pose");
}

fn check_no_spill(core: &Frame, sharp: &Frame, rough: &Frame, black: &Frame) {
    for y in 0..H {
        for x in 0..W {
            let i = idx(x, y);
            let radius = (x as f32 + 0.5 - 48.0).hypot(y as f32 + 0.5 - 32.0);
            // Direct core only intersects [8,12] plus a subpixel footprint.
            assert_eq!(core.hdr[i], black.hdr[i], "direct core entered HDR at {x},{y}");
            if !(7.0..=13.0).contains(&radius) {
                assert_eq!(core.rgba[4*i..4*i+4], black.rgba[4*i..4*i+4],
                    "direct emission spill in resolve at {x},{y}");
            }
            // The specular lobe has tails, but only on the receiving material.
            if rough.guide[i][3] == 0.0 {
                for f in [sharp, rough] {
                    assert_eq!(f.hdr[i], core.hdr[i], "reflection outside glass at {x},{y}");
                    assert_eq!(f.reflected[i], core.reflected[i], "R outside glass at {x},{y}");
                    assert_eq!(f.rgba[4*i..4*i+4], core.rgba[4*i..4*i+4],
                        "resolved highlight outside glass at {x},{y}");
                }
            }
        }
    }
}

fn check_disc_profile(r: &mut Renderer, probe: &Probe) {
    let disc = UiLight { id: 1, center: [64.5, 32.5], viewport: [W as f32, H as f32],
        color: [0.25, 0.6, 1.0], power: 2.0, shape: UiLightShape::Disc { radius: 0.8 } };
    r.set_ui_lights(&[disc]).unwrap();
    edit(r, Control::ReflectionStrength, 0.0);
    let core = probe.draw(r, "isolated small disc, core only");
    no_reflection(&core, "strength-zero disc");
    edit(r, Control::ReflectionStrength, 1.0);
    edit(r, Control::ReflectionRoughness, 0.35);
    let rough = probe.draw(r, "isolated small disc, rough reflection");
    check_additive_hdr(&rough, &core);
    // Orthographic normal incidence: Z gap .20 times H=64 and angular slope
    // scale 2*roughness² gives 3.14 px before raster filtering. The old
    // uniform coverage model was constant out to hypot(3.14,.564)-.8 = 2.39 px,
    // so the old d=2 sample cannot pass the center-drop assertion. Independent
    // disk integration of (1 + r²/a²)^-2 gives normalized 0.53, 0.29 and
    // 0.05 at d = 2, 3, 6 respectively; use wider bounds than exact agreement.
    let peak = energy(rough.reflected[idx(64, 32)]);
    assert!(peak > 0.005, "no reflected disc: {peak}");
    for (dx, dy) in [(1,0), (-1,0), (0,1), (0,-1)] {
        let profile: [f32; 10] = std::array::from_fn(|d| {
            let i = idx((64 + dx*d as i32) as u32, (32 + dy*d as i32) as u32);
            assert_eq!(rough.guide[i][3], 3000.0);
            assert!(rough.guide[i][0].hypot(rough.guide[i][1]) < 1.0e-4);
            energy(rough.reflected[i]) / peak
        });
        eprintln!("LENS disc axis=({dx},{dy}) peak={peak:.5} profile={profile:?}");
        assert!(profile[2] < 0.90 && profile[3] > 0.03 && profile[6] > 0.002
            && profile[6] < 0.65 * profile[3], "disc has no graded shoulder and tail: {profile:?}");
        assert!(profile.windows(2).all(|p| p[1] <= p[0] + 0.005 && p[0] - p[1] < 0.65),
            "disc lobe jumps or brightens away from its center: {profile:?}");
    }
    r.set_ui_lights(&[]).unwrap();
}

fn check_frost(r: &mut Renderer, probe: &Probe) {
    edit(r, Control::ReflectionStrength, 1.0);
    edit(r, Control::GlassBrightness, 1.0);
    let set_sigma = |r: &mut Renderer, sigma: f32| edit(r, Control::BackgroundBlur, (sigma / 32.0).sqrt());
    let put_media = |r: &mut Renderer, sequence, data: Vec<u8>| {
        assert!(r.update_media_background(1, sequence, W, H, &data).unwrap());
    };
    let row = |frame: &Frame, x, channel: usize| frame.hdr[idx(x, 32)][channel];
    put_media(r, 6, media(|x,_| if x == 63 || x == 64 { [255,174,100,255] } else { [0,0,0,255] }));
    set_sigma(r, 0.0);
    let sharp = probe.draw(r, "clear isolated stripe");
    set_sigma(r, 5.0);
    let blur = probe.draw(r, "frosted isolated stripe");
    for frame in [&sharp, &blur] { no_reflection_outside_rear_footprint(r, frame, W, H, "stripe without lamps"); }
    assert_eq!(sharp.reflected, blur.reflected, "frost changed unfiltered R");
    set_sigma(r, 0.0);
    assert!(probe.draw(r, "zero frost restored stripe").bytes == sharp.bytes);

    // A two-texel stripe straddles the symmetry axis of the power-of-two
    // fixture, avoiding decimation-phase drift obscuring the shape check.
    // At 1:1 cover with no R or foreground, frost must produce one connected
    // lobe. The old point taps leave gaps, then copies near 5 and 7 pixels.
    let center = row(&blur, 64, 0) / row(&sharp, 64, 0);
    assert!(row(&sharp, 63, 0) > 0.8 && row(&sharp, 64, 0) > 0.8
        && (40..89).all(|x| (63..=64).contains(&x) || row(&sharp, x, 0) < 0.001),
        "zero blur softened the isolated stripe");
    // Gaussian mass across the two source pixels at x=0.5 gives ~.158.
    // Allow discrete-filter error while rejecting both a narrow spike and
    // excessive broadening. The energy check below is independent of shape.
    assert!((0.135..0.185).contains(&center), "sigma 5 center gain: {center}");
    for (start, side) in [(63, -1), (64, 1)] {
        let profile: [f32; 17] = std::array::from_fn(|d|
            row(&blur, (start + side * d as i32) as u32, 0) / row(&blur, start as u32, 0));
        eprintln!("LENS frost stripe side={side} center_gain={center:.5} profile={profile:?}");
        // Gaussian references at offsets 1, 4 and 9 from this peak are
        // approximately .96, .67 and .17. No distant-tail floor is needed.
        assert!((0.86..=1.01).contains(&profile[1]) && (0.52..0.81).contains(&profile[4])
            && (0.07..0.30).contains(&profile[9])
            && profile.windows(2).all(|p| p[1] <= p[0] + 0.007),
            "frost has a gap, secondary peak, or missing falloff: {profile:?}");
    }
    for c in 0..3 {
        let sum = (24..105).map(|x| row(&blur, x, c)).sum::<f32>();
        let input = row(&sharp, 63, c) + row(&sharp, 64, c);
        assert!((sum / input - 1.0).abs() < 0.025, "stripe channel {c} lost energy: {sum} vs {input}");
    }

    // R is a period-4 stripe, G is period-24, B is DC. Measure the signed
    // half-period contrast over three full low-frequency periods well inside
    // the flat face and away from the media boundary, all in linear RGB.
    put_media(r, 7, media(|x,_| [if x % 4 < 2 { 204 } else { 32 },
        if x % 24 < 12 { 182 } else { 48 }, 113, 255]));
    let clear = probe.draw(r, "clear two-frequency texture");
    set_sigma(r, 4.0);
    let medium = probe.draw(r, "moderate frost on two-frequency texture");
    set_sigma(r, 10.0);
    let broad = probe.draw(r, "broad frost on two-frequency texture");
    for frame in [&clear, &medium, &broad] {
        no_reflection_outside_rear_footprint(r, frame, W, H, "two-frequency media without lamps");
        assert_eq!(frame.reflected, clear.reflected, "frost changed R");
    }
    let mean = |frame: &Frame, c, half_period: Option<u32>| (24..96).map(|x| {
        let sign = if half_period.is_some_and(|p| (x / p) % 2 == 1) { -1.0 } else { 1.0 };
        sign * row(frame, x, c)
    }).sum::<f32>() / 72.0;
    for (c, half_period) in [(0, 2), (1, 12)] {
        let base = mean(&clear, c, Some(half_period));
        assert!(base > 0.1, "clear texture missing its contrast in channel {c}: {base}");
        let mid = mean(&medium, c, Some(half_period)) / base;
        let wide = mean(&broad, c, Some(half_period)) / base;
        eprintln!("LENS frost stripe half_period={half_period} clear={base:.5} medium={mid:.5} broad={wide:.5}");
        if c == 0 {
            assert!(mid.abs() < 0.25 && wide.abs() < 0.15, "high frequency leaked through frost");
        } else {
            assert!(mid > 0.32 && mid < 0.9 && wide.abs() < 0.65 * mid,
                "coarse texture did not soften further at larger sigma");
        }
    }
    for c in 0..3 {
        let dc = mean(&clear, c, None);
        for frame in [&medium, &broad] {
            let actual = mean(frame, c, None);
            assert!((actual / dc - 1.0).abs() < 0.02, "frost changed channel {c} DC: {actual} vs {dc}");
        }
    }
    assert!(clear.hdr[idx(64, 8)] == broad.hdr[idx(64, 8)], "frost leaked off glass");
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn composer_occultation_restores_chat_without_stale_glass_or_core() {
    use crate::ui_material::UiEmission;

    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    let probe = Probe::new(&r);
    let viewport = [W as f32, H as f32];
    let surface = |x, y, width, height| GlassSurface {
        x, y, width, height, viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
    };
    let input = surface(32.0, 36.0, 64.0, 24.0);
    let attachment = UiMaterialSnapshot {
        glass: Some(surface(98.5, 34.5, 26.0, 26.0)),
        emission: Some(UiEmission { center: [111.5, 47.5], viewport, rotation: 0.0,
            scale: [1.0; 2], size: 24.0, power: 0.25 }),
    };
    let sidebar = surface(4.0, 20.0, 20.0, 40.0);
    let topbar = surface(32.0, 4.0, 92.0, 12.0);
    for (c, v) in [(Control::Glass, 1.0), (Control::Opacity, 1.0), (Control::ReflectionStrength, 0.0),
        (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 0.0)] {
        edit(&mut r, c, v);
    }
    let edges = [0.020, 0.060, 0.070, 0.010];
    for (slot, edge) in edges.into_iter().enumerate() {
        edit(&mut r, Control::Target, (slot + 1) as f32);
        assert_eq!(r.selected_target(), 3000 + slot as u64);
        edit(&mut r, Control::EdgeWidth, edge);
    }
    let settings = r.settings_snapshot(false);
    let check_geometry = |r: &Renderer, attached: bool| {
        for (slot, edge) in edges.into_iter().enumerate() {
            let id = 3000 + slot as u32;
            let mut matches = r.scene.primitives.iter().filter(|p| p.data[3] == id);
            let expected = if slot == 1 && !attached { None } else { Some(edge) };
            assert_eq!(matches.next().map(|p| p.b[3]), expected, "presence or bevel of {id}");
            assert!(matches.next().is_none(), "duplicate glass {id}");
        }
    };
    let wall = [104, 132, 156, 255];
    assert!(r.update_media_background(1, 1, W, H, &media(|_, _| wall)).unwrap());
    r.set_glass_surface(input).unwrap();
    r.set_ui_materials(attachment).unwrap();
    assert!(r.set_glass_panels(Some(sidebar), Some(topbar)).unwrap());
    r.set_ui_lights(&[UiLight { id: 100, center: [13.5, 39.5], viewport,
        color: [0.0, 0.8, 0.2], power: 0.5, shape: UiLightShape::Disc { radius: 3.0 } }]).unwrap();
    check_geometry(&r, true);
    let chat = probe.draw(&mut r, "direct chat");
    for (x, y, id) in [(64, 47, 3000.0), (111, 47, 3001.0), (13, 39, 3002.0), (76, 9, 3003.0)] {
        assert_eq!(chat.guide[idx(x, y)][3], id);
    }
    // Full white coating gives a known 0.08 linear backing at each core.
    close_rgb(linear_pixel(&chat, W, 111, 47), [0.33; 3], 0.006, "one attachment cross");
    close_rgb(linear_pixel(&chat, W, 13, 39), [0.08, 0.48, 0.18], 0.006, "one sidebar disc");

    // Match the host's hidden layout: retain the input geometry, withdraw the
    // attachment snapshot, and leave independently registered panels/lights alone.
    r.set_composer_visible(false);
    assert!(r.needs_frame(false), "hiding input alone must invalidate the frame");
    r.set_ui_materials(UiMaterialSnapshot::default()).unwrap();
    check_geometry(&r, false);
    let hidden = probe.draw(&mut r, "settings occultation");
    assert_eq!(r.settings_snapshot(false), settings);
    for (i, (&before, after)) in chat.guide.iter().zip(&hidden.guide).enumerate() {
        let pixel = &hidden.rgba[4 * i..4 * i + 4];
        if before[3] == 3002.0 || before[3] == 3003.0 {
            assert_eq!(*after, before, "panel guide at pixel {i}");
            assert_eq!(pixel, &chat.rgba[4 * i..4 * i + 4], "panel or foreground changed at pixel {i}");
        } else {
            assert_eq!(*after, [0.0; 4], "stale composer guide at pixel {i}");
            assert!(pixel.iter().zip(wall).all(|(&a, b)| close_code(a, b)), "wall or stale core at pixel {i}: {pixel:?}");
        }
    }

    r.set_composer_visible(true);
    assert!(r.needs_frame(false), "showing input alone must invalidate the frame");
    r.set_glass_surface(input).unwrap();
    r.set_ui_materials(attachment).unwrap();
    check_geometry(&r, true); // Reinserted attachment must use its instance edge, even before drawing.
    let restored = probe.draw(&mut r, "first restored chat");
    assert!(restored.bytes == chat.bytes, "restored chat differs on its first frame");
    r.set_composer_visible(true);
    r.set_glass_surface(input).unwrap();
    r.set_ui_materials(attachment).unwrap();
    assert!(!r.needs_frame(false), "identical chat layout must stay idle");
    assert!(Probe::new(&r).draw(&mut r, "idle repaint into a fresh target").bytes == restored.bytes);
    assert_eq!(r.settings_snapshot(false), settings);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn glass_dispersion_separates_red_and_blue_without_moving_green() {
    use crate::glass_surface::ChatGlassSurface;
    use Control::*;
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    let strength = r.panel_values(false).glass_dispersion;
    let slab = GlassSurface { x: 12.0, y: 12.0, width: 42.0, height: 40.0, corner_radius: 6.0,
        viewport_width: W as f32, viewport_height: H as f32 };
    r.set_glass_surface(slab).unwrap();
    r.set_chat_glass(&[ChatGlassSurface { surface: GlassSurface { x: 72.0, ..slab },
        clip: [0.0, 0.0, W as f32, H as f32] }]).unwrap();
    let rgba = media(|x, y| {
        let gray = if (x / 3 + y / 4) % 2 == 0 { 40 } else { 224 };
        [gray, gray, gray, if (x / 7 + y / 9) % 2 == 0 { 255 } else { 96 }]
    });
    r.update_media_background(1, 1, W, H, &rgba).unwrap();
    for (control, value) in [(Glass, 1.0), (EdgeWidth, 0.070), (AntiAlias, 0.0), (Sharpen, 0.0)] {
        edit(&mut r, control, value);
    }
    let probe = Probe::new(&r);
    for blur in [0.0, 0.4] {
        edit(&mut r, BackgroundBlur, blur);
        edit(&mut r, GlassDispersion, 0.0);
        let mono = probe.draw(&mut r, "dispersion off");
        edit(&mut r, GlassDispersion, strength);
        let rgb = probe.draw(&mut r, "default dispersion");
        assert_eq!(r.last_optical_passes, [false, false, true]);
        assert_eq!(mono.guide, rgb.guide);
        assert_eq!(mono.reflected, rgb.reflected);
        assert!(mono.hdr.iter().zip(&rgb.hdr).all(|(a, b)| a[1] == b[1] && a[3] == b[3]));
        for (x, y) in [(6, 6), (32, 32), (94, 32)] {
            assert_eq!(mono.hdr[idx(x, y)], rgb.hdr[idx(x, y)], "air or flat {x},{y}");
        }
        for id in [3000.0, 3100.0] {
            for channel in [0, 2] {
                assert!(mono.hdr.iter().zip(&rgb.hdr).zip(&rgb.guide).any(|((a, b), g)|
                    g[3] == id && (a[channel] - b[channel]).abs() > 0.001), "{id}/{channel} Frost {blur}");
            }
        }
        edit(&mut r, Target, 1.0);
        edit(&mut r, GlassDispersion, 0.0); // affects only 3000
        let local = probe.draw(&mut r, "local achromatic override");
        for (i, g) in rgb.guide.iter().enumerate() {
            if g[3] == 3000.0 { assert_eq!(local.hdr[i], mono.hdr[i]); }
            if g[3] == 3100.0 { assert_eq!(local.hdr[i], rgb.hdr[i]); }
        }
        r.apply_panel_edit(PanelEdit::inherit(GlassDispersion)).unwrap();
        assert_eq!(probe.draw(&mut r, "local inheritance restored").bytes, rgb.bytes);
        edit(&mut r, Target, 0.0);
        edit(&mut r, GlassDispersion, 0.0);
        assert_eq!(probe.draw(&mut r, "achromatic frame restored").bytes, mono.bytes);
    }
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a discrete Vulkan GPU"]
fn deterministic_lens_preview() {
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    let info = adapter.get_info();
    eprintln!("LENS adapter={info:?}");
    assert_eq!(info.device_type, wgpu::DeviceType::DiscreteGpu);
    let size = r.frame.hdr.size();
    assert_eq!((size.width, size.height), (W, H), "hardware fixture dimensions changed");
    let probe = Probe::new(&r);
    let slab = GlassSurface { x: 12.0, y: 12.0, width: 104.0, height: 40.0,
        viewport_width: W as f32, viewport_height: H as f32, corner_radius: 6.0 };
    r.set_glass_surface(slab).unwrap();
    r.set_ui_materials(Default::default()).unwrap();
    r.set_ui_lights(&[]).unwrap();
    for (c, v) in [(Control::Glass, 1.0), (Control::GlassBrightness, 1.0),
        (Control::Opacity, 0.0), (Control::ReflectionStrength, 0.0), (Control::ReflectionRoughness, 0.0),
        (Control::EdgeWidth, 0.07), (Control::BackgroundBlur, 0.0), (Control::AntiAlias, 0.0),
        (Control::Sharpen, 0.0), (Control::Exposure, 0.0)] { edit(&mut r, c, v); }

    let pattern = media(|x,y| {
        let v = if (x / 3 + y / 3) % 2 == 0 { 48 } else { 176 };
        [v, v + 12, v + 24, 255]
    });
    assert!(r.update_media_background(1, 1, W, H, &pattern).unwrap());
    assert!(r.needs_frame(false), "initial pose did not request a frame");
    let first = probe.draw(&mut r, "first patterned pose");
    let repeated = Probe::new(&r).draw(&mut r, "cached patterned pose into a fresh target");
    assert!(first.bytes == repeated.bytes, "first and cached pose differ");

    let moved_slab = GlassSurface { x: slab.x + 8.0, ..slab };
    r.set_glass_surface(moved_slab).unwrap();
    assert!(r.needs_frame(false), "new pose did not request a frame");
    let moved = probe.draw(&mut r, "shifted slab");
    let (old_edge, new_edge) = (idx(16,32), idx(120,32));
    assert_eq!([first.guide[old_edge][3], moved.guide[old_edge][3]], [3000.0, 0.0]);
    assert_eq!([first.guide[new_edge][3], moved.guide[new_edge][3]], [0.0, 3000.0]);
    r.set_glass_surface(slab).unwrap();
    assert!(probe.draw(&mut r, "restored slab").bytes == first.bytes, "pose round trip drifted");

    edit(&mut r, Control::Glass, 0.0);
    let reference = probe.draw(&mut r, "unlensed media reference");
    assert!(reference.guide.iter().all(|g| *g == [0.0; 4]), "disabled glass left a guide");
    assert!(reference.reflected.iter().all(|p| energy(*p) == 0.0), "disabled glass left reflection");
    edit(&mut r, Control::Glass, 1.0);
    check_stack(&mut r, &probe, slab, &first, &reference);
    // Normalize by measured flat transmission: interface loss preserves
    // contrast/phase, and attenuation at the bevel alone cannot brighten a
    // dark square beyond what the flat lens transmits at the same coordinate.
    let flat_gain = first.hdr[idx(63,30)][0] / reference.hdr[idx(63,30)][0];
    let mut center_error = 0.0;
    let mut center_n = 0;
    let mut bevel_error = 0.0;
    let mut bevel_n = 0;
    let mut brightened = 0;
    for y in 12..52 { for x in 24..104 {
        let i = idx(x,y);
        let g = first.guide[i];
        let error = first.hdr[i][0] - flat_gain * reference.hdr[i][0];
        if (26..38).contains(&y) && (40..88).contains(&x) {
            assert!(g[3] == 3000.0 && g[0].hypot(g[1]) < 0.05, "flat center guide: {g:?}");
            center_error += error.abs();
            center_n += 1;
        } else if g[3] == 3000.0 && g[0].hypot(g[1]) > 0.1 && g[2].is_finite() && g[2] > 0.0 {
            bevel_error += error.abs();
            brightened += usize::from(error > 0.015);
            bevel_n += 1;
        }
    }}
    let flat_mae = center_error / center_n as f32;
    let bevel_mae = bevel_error / bevel_n.max(1) as f32;
    let sample = [code(&first,60,30), code(&first,63,30)];
    eprintln!("LENS pattern center={sample:?}, flat_gain={flat_gain:.4}, flat_mae={flat_mae:.4}, bevel_mae={bevel_mae:.4}, tilted={bevel_n}, brightened={brightened}");
    assert!((0.6..=1.05).contains(&flat_gain) && sample[0] < 60 && sample[1] > 140 && flat_mae < 0.005,
        "clear center lost detail");
    assert!(bevel_n > 16 && bevel_mae > flat_mae + 0.01 && brightened > 4, "no refraction on valid tilted hits");

    // Isolate R with transmission disabled. Wall radiance can reach a rear
    // bevel hit, but flat faces and rays that miss the wall stay black.
    edit(&mut r, Control::GlassBrightness, 0.0);
    edit(&mut r, Control::ReflectionStrength, 1.0);
    let feature = |v| media(|x,y| {
        if (8..120).contains(&x) && (5..42).contains(&y) { [v,v,v,255] } else { [0,0,0,255] }
    });
    assert!(r.update_media_background(1, 2, W, H, &feature(32)).unwrap());
    let dark = probe.draw(&mut r, "dark wall, no lamps");
    no_reflection_outside_rear_footprint(&r, &dark, W, H, "dark wall");
    assert!(r.update_media_background(1, 3, W, H, &feature(255)).unwrap());
    for roughness in [0.0, 0.1, 0.35] {
        edit(&mut r, Control::ReflectionRoughness, roughness);
        let bright = probe.draw(&mut r, "white wall, no lamps");
        assert_eq!(bright.guide[idx(60,30)][3], 3000.0);
        no_reflection_outside_rear_footprint(&r, &bright, W, H, &format!("white wall, roughness {roughness}"));
        close_rgb(linear_pixel(&bright, W, 60, 30), [0.0; 3], 0.0, "T disabled over white wall");
    }
    edit(&mut r, Control::GlassBrightness, 4.0);
    edit(&mut r, Control::ReflectionStrength, 4.0);
    let boosted = probe.draw(&mut r, "boosted white wall without lamps");
    assert!(boosted.hdr[idx(60, 30)][0] > 2.0, "wall gain did not reach HDR");
    no_reflection_outside_rear_footprint(&r, &boosted, W, H, "boosted white wall, maximum reflection strength");
    edit(&mut r, Control::GlassBrightness, 0.0);
    edit(&mut r, Control::ReflectionStrength, 0.0);
    edit(&mut r, Control::ReflectionRoughness, 0.0);
    edit(&mut r, Control::Exposure, 1.0);
    let exposed = probe.draw(&mut r, "media exposure");
    let expected = pion_ui::color::linear_to_srgb((2.0 * pion_ui::color::srgb_to_linear(176.0/255.0)).min(1.0));
    // Replace white by a midtone to probe exposure rather than just clipping.
    assert!(r.update_media_background(1, 4, W, H, &feature(176)).unwrap());
    let mid = probe.draw(&mut r, "replaced media exposure");
    let new_code = code(&mid, 60, 8);
    eprintln!("LENS media outside-glass white={} EV+1 midtone={new_code} expected={:.1}", code(&exposed,60,8), expected*255.0);
    assert!(close_code(code(&exposed,60,8),255) && close_code(new_code,(expected*255.0).round() as u8));

    edit(&mut r, Control::Exposure, 0.0);
    assert!(r.update_media_background(1, 5, W, H, &media(|_,_| [0,0,0,255])).unwrap());
    let black = probe.draw(&mut r, "black without ring");
    let mut ring = UiLight { id: 1, center: [48.0, 32.0], viewport: [W as f32, H as f32],
        color: [0.2,0.7,1.0], power: 0.65, shape: UiLightShape::Ring { radius: 10.0, stroke: 4.0 } };
    r.set_ui_lights(&[ring]).unwrap();
    let core = probe.draw(&mut r, "ring at strength zero");
    edit(&mut r, Control::Glass, 0.0);
    let bare_core = probe.draw(&mut r, "direct ring without glass");
    edit(&mut r, Control::Glass, 1.0);
    edit(&mut r, Control::ReflectionStrength, 1.0);
    let sharp = probe.draw(&mut r, "sharp ring reflection");
    edit(&mut r, Control::ReflectionRoughness, 0.35);
    let rough = probe.draw(&mut r, "rough ring reflection");
    edit(&mut r, Control::ReflectionRoughness, 0.0);
    ring.center[0] = 80.0;
    r.set_ui_lights(&[ring]).unwrap();
    let moved = probe.draw(&mut r, "moved ring reflection");
    edit(&mut r, Control::ReflectionStrength, 0.0);
    let moved_core = probe.draw(&mut r, "moved direct ring");
    edit(&mut r, Control::ReflectionStrength, 1.0);
    r.set_ui_lights(&[]).unwrap();
    let removed = probe.draw(&mut r, "ring removed");

    let a = ring_energy(&sharp, 48.0);
    let b = ring_energy(&rough, 48.0);
    let m = ring_energy(&moved, 80.0);
    let old_peak = ring_energy(&moved, 48.0).peak;
    eprintln!("LENS ring sharp={a:?} rough={b:?} moved={m:?} old_peak={old_peak:.5}");
    assert!(a.peak > 0.001 && a.hole < 0.15*a.peak, "sharp reflected ring must retain its hole");
    // Integrating the normal-incidence GGX kernel over radii 8..12 gives
    // roughly 13% of the peak at the center and 22% at d=4. Allow tails.
    assert!(b.peak > 0.001 && b.hole < 0.5*b.peak, "rough reflected ring must retain an opening");
    assert!(b.total > 0.0 && b.shoulders*a.total > a.shoulders*b.total + 0.02*a.total*b.total,
        "roughness must redistribute reflected energy beyond the sharp annulus");
    assert!(m.peak > 0.001 && old_peak < 0.25*m.peak, "ring reflection must follow its source");
    assert!(black.bytes == removed.bytes, "removed ring left stale light");
    for frame in [&core, &bare_core, &moved_core] {
        no_reflection(frame, "direct ring without reflection");
    }
    let expected = ring.color.map(|c| c * ring.power);
    for frame in [&core, &bare_core] {
        close_rgb(linear_pixel(frame, W, 58, 32), expected, 0.005, "direct ring");
        close_rgb(linear_pixel(frame, W, 54, 32), [0.0; 3], 0.0, "inside inner ring radius");
        close_rgb(linear_pixel(frame, W, 61, 32), [0.0; 3], 0.0, "beyond outer ring radius");
    }
    close_rgb(linear_pixel(&moved_core, W, 90, 32), expected, 0.005, "moved direct ring");
    assert_eq!(linear_pixel(&moved_core, W, 58, 32), [0.0; 3], "direct motion left a trail");
    for frame in [&sharp, &rough, &moved] {
        check_additive_hdr(frame, &black);
    }
    check_no_spill(&core, &sharp, &rough, &black);
    check_disc_profile(&mut r, &probe);
    check_frost(&mut r, &probe);
    finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn odd_viewport_frost_and_media_minification() {
    const WIDTH: u32 = 129;
    const HEIGHT: u32 = 65;
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const WHITE: [u8; 4] = [255; 4];
    let pixel = |x: u32, y: u32| (y * WIDTH + x) as usize;
    // Whole periods of every source pattern, well inside the flat face.
    let roi: Vec<_> = (24..40).flat_map(|y| (32..96).map(move |x| pixel(x, y))).collect();
    let set_frost = |r: &mut Renderer, on: bool| {
        edit(r, Control::BackgroundBlur, if on { (5.0_f32 / 32.0).sqrt() } else { 0.0 });
    };

    for ratio in [1, 4] {
        // Media dimensions stay fixed for each owned renderer/media source.
        let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
        eprintln!("LENS odd {ratio}:1 adapter={:?}", adapter.get_info());
        if let Err(error) = r.resize(WIDTH, HEIGHT) {
            finish_hardware_fixture(&r, &errors);
            panic!("odd fixture resize: {error}");
        }
        let probe = Probe::new(&r);
        let size = probe.target.size();
        assert_eq!((size.width, size.height), (WIDTH, HEIGHT));
        r.set_glass_surface(GlassSurface { x: 12.0, y: 10.0, width: 105.0, height: 45.0,
            viewport_width: WIDTH as f32, viewport_height: HEIGHT as f32, corner_radius: 6.0 }).unwrap();
        r.set_ui_materials(Default::default()).unwrap();
        r.set_ui_lights(&[]).unwrap();
        for (c, v) in [(Control::Glass, 1.0), (Control::GlassBrightness, 1.0),
            (Control::Opacity, 0.0), (Control::ReflectionStrength, 0.0), (Control::ReflectionRoughness, 0.0),
            (Control::BackgroundBlur, 0.0), (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0),
            (Control::Exposure, 0.0)] { edit(&mut r, c, v); }

        let (sw, sh) = (ratio * WIDTH, ratio * HEIGHT);
        let mut sequence = 0;
        let mut upload = |r: &mut Renderer, rgba: Vec<u8>| {
            sequence += 1;
            match r.update_media_background(1, sequence, sw, sh, &rgba) {
                Ok(accepted) => assert!(accepted, "media revision {sequence} rejected"),
                Err(error) => {
                    finish_hardware_fixture(r, &errors);
                    panic!("media revision {sequence}: {error}");
                }
            }
        };
        // Orthogonal slow color ramps and an independent DC blue channel.
        upload(&mut r, media_at(sw, sh, |x, y| [(48 + 152*x/sw) as u8, (64 + 144*y/sh) as u8, 113, 255]));
        let clear = probe.draw(&mut r, "odd clear color ramps");
        set_frost(&mut r, true);
        let frosted = probe.draw(&mut r, "odd frosted color ramps");
        for frame in [&clear, &frosted] { no_reflection(frame, "odd color ramps without lamps"); }
        set_frost(&mut r, false);
        assert!(probe.draw(&mut r, "odd zero-blur restoration").bytes == clear.bytes,
            "{ratio}:1 zero blur changed the exact bypass output");
        assert!(clear.hdr[pixel(95, 32)][0] - clear.hdr[pixel(32, 32)][0] > 0.15);
        assert!(clear.hdr[pixel(64, 39)][1] - clear.hdr[pixel(64, 24)][1] > 0.08);
        for &i in &roi {
            let g = clear.guide[i];
            assert!(g[3] == 3000.0 && g[0].hypot(g[1]) < 1.0e-4, "ROI left the flat face: {g:?}");
            for c in 0..3 {
                let expected = clear.hdr[i][c];
                let actual = frosted.hdr[i][c];
                assert!(expected > 0.04 && (actual - expected).abs() < 0.04 * expected,
                    "{ratio}:1 color changed at pixel {i} channel {c}: {actual} vs {expected}");
            }
        }

        upload(&mut r, media_at(sw, sh, |_, _| WHITE));
        let white = probe.draw(&mut r, "odd clear white calibration");
        for px in 0..4 {
            // None gives one white source column per four. A row phase gives
            // one white texel in alternating 4x4 cells (a sparse checkerboard).
            for py in [None, Some(0), Some(1), Some(2), Some(3)] {
                let duty = if py.is_none() { 0.25 } else { 1.0 / 32.0 };
                let label = format!("{ratio}:1 odd frost, source phase ({px}, {py:?})");
                upload(&mut r, media_at(sw, sh, |x, y| {
                    if x % 4 == px && py.is_none_or(|p| y % 4 == p && (x / 4 + y / 4) % 2 == 0) {
                        WHITE
                    } else { BLACK }
                }));
                if ratio == 1 && py.is_none() {
                    set_frost(&mut r, false);
                    let line = probe.draw(&mut r, "odd clear one-texel lines");
                    for &i in &roi {
                        let expected = if i % WIDTH as usize % 4 == px as usize { white.hdr[i][0] } else { 0.0 };
                        assert!((line.hdr[i][0] - expected).abs() < 0.001, "{label}: zero blur softened lines");
                    }
                }
                set_frost(&mut r, true);
                let frame = probe.draw(&mut r, &label);
                for c in 0..3 {
                    let mean = roi.iter().map(|&i| frame.hdr[i][c] / white.hdr[i][c]).sum::<f32>() / roi.len() as f32;
                    // Match the linear-light white area, without assuming a
                    // particular reconstruction kernel or mip level.
                    assert!((mean / duty - 1.0).abs() < 0.16,
                        "{label}: channel {c} mean {mean} vs duty {duty}");
                }
                assert!(roi.iter().all(|&i| frame.hdr[i][0] < 2.0 * duty * white.hdr[i][0]),
                    "{label}: frost left high-contrast peaks");
            }
        }

        if ratio == 4 {
            // Cover maps view pixel centers to (4*x+1.5, 4*y+1.5) in
            // source texel coordinates. This sample at (phase 0, phase 0)
            // is outside every center's bilinear footprint on the flat face.
            let spot = (4 * 64, 4 * 32);
            edit(&mut r, Control::ReflectionStrength, 1.0);
            set_frost(&mut r, false);
            upload(&mut r, media_at(sw, sh, |x, y| if (x, y) == spot { WHITE } else { BLACK }));
            let bypass = probe.draw(&mut r, "4:1 single off-center wall pixel, clear");
            no_reflection_outside_rear_footprint(&r, &bypass, WIDTH, HEIGHT, "4:1 clear, no lamps");
            assert!(roi.iter().all(|&i| bypass.hdr[i][..3] == [0.0; 3]),
                "bilinear bypass picked up the off-center source sample");
            set_frost(&mut r, true);
            let frost = probe.draw(&mut r, "4:1 single off-center wall pixel, frost");
            // A single white texel at 4:1 covers 1/16 of one raster pixel.
            // Integrate a flat-face window +/- roughly four sigma about it.
            for c in 0..3 {
                let integrated = (12..53).flat_map(|y| (44..85).map(move |x| pixel(x, y)))
                    .map(|i| frost.hdr[i][c] / white.hdr[i][c]).sum::<f32>();
                eprintln!("LENS 4:1 off-center wall pixel integrated T[{c}]={integrated:.6}");
                assert!((16.0 * integrated - 1.0).abs() < 0.08, "4:1 frost lost off-center energy");
            }
            no_reflection_outside_rear_footprint(&r, &frost, WIDTH, HEIGHT, "4:1 frost, no lamps");
            edit(&mut r, Control::ReflectionRoughness, 0.35);
            let rough = probe.draw(&mut r, "4:1 single off-center wall pixel, rough glass");
            no_reflection_outside_rear_footprint(&r, &rough, WIDTH, HEIGHT, "4:1 frost and rough reflection, no lamps");
            let geometry = rear_geometry(&r, WIDTH, HEIGHT);
            for i in 0..frost.hdr.len() {
                if !rear_footprint_possible(i, WIDTH, &geometry) {
                    assert_eq!(rough.hdr[i], frost.hdr[i], "roughness changed T at {i}");
                }
            }
            edit(&mut r, Control::ReflectionStrength, 0.0);
            let t_only = probe.draw(&mut r, "4:1 frosted transmission only");
            for frame in [&frost, &rough] { check_additive_hdr(frame, &t_only); }
        }
        finish_hardware_fixture(&r, &errors);
    }
}

include!("frost_psf_gpu_tests.rs");
include!("chat_glass_gpu_tests.rs");
include!("lens_transmission_gpu_tests.rs");
include!("lens_finite_lamp_gpu_tests.rs");
include!("lens_footprint_gpu_tests.rs");
include!("lens_critical_roll_gpu_tests.rs");
include!("lens_status_lights_gpu_tests.rs");
include!("frame_pace_gpu_tests.rs");
