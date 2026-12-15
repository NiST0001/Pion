//! Renderer-level A/B at native raster size, using the same production Frost,
//! finite through-path, footprint integration, coating and resolve in both arms.
#![cfg(target_os = "linux")]

use super::*;
use crate::{
    glass_surface::{ChatGlassSurface, GlassSurface},
    panel::{Control, PanelEdit},
    ui_material::{UiLight, UiLightShape},
};
use std::{path::Path, sync::mpsc, time::Duration};
use wgpu::{TextureFormat as Format, TextureUsages as Usage};

const SIZE: (u32, u32) = (96, 68);
const RECT: [u32; 4] = [5, 7, 87, 56]; // physical x, y, width, height
const DISPLAY: Format = Format::Bgra8UnormSrgb;
const VIEWPORT: [f32; 2] = [SIZE.0 as f32, SIZE.1 as f32];

fn swiftshader_renderer() -> (wgpu::Instance, Renderer) {
    assert_eq!(std::env::var("PION_TEST_SOFTWARE_VULKAN").as_deref(), Ok("1"));
    let icd = std::env::var("VK_DRIVER_FILES").expect("explicit SwiftShader ICD");
    let path = Path::new(&icd);
    assert!(path.is_absolute() && path.is_file() && !icd.contains(':'));
    assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("vk_swiftshader_icd.json"));
    if let Some(legacy) = std::env::var_os("VK_ICD_FILENAMES") {
        assert_eq!(legacy.as_os_str(), path.as_os_str());
    }
    for key in ["DISPLAY", "WAYLAND_DISPLAY", "VK_ADD_DRIVER_FILES"] {
        assert!(std::env::var_os(key).is_none(), "unexpected {key}");
    }
    for node in ["/dev/dri", "/dev/nvidia0", "/dev/nvidiactl", "/dev/kfd"] {
        assert!(!Path::new(node).exists(), "unexpected hardware node {node}");
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    let [adapter] = adapters.as_slice() else { panic!("expected exactly one SwiftShader ICD") };
    let info = adapter.get_info();
    assert_eq!((info.backend, info.device_type, info.vendor, info.device),
        (wgpu::Backend::Vulkan, wgpu::DeviceType::Cpu, 0x1ae0, 0xc0de), "{info:?}");
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
        ..Default::default()
    })).expect("SwiftShader device");
    // Test-only construction after the strict CPU ICD check. Standalone and
    // shared application entry points retain their hardware admission unchanged.
    let errors = Arc::new(Mutex::new(None));
    let report = errors.clone();
    device.on_uncaptured_error(Arc::new(move |e| record_error(&report, e.to_string())));
    let loss = Arc::<std::sync::OnceLock<String>>::default();
    let report = loss.clone();
    device.set_device_lost_callback(move |reason, msg| {
        if reason != wgpu::DeviceLostReason::Destroyed {
            let _ = report.set(format!("{reason:?}: {msg}"));
        }
    });
    let config = wgpu::SurfaceConfiguration {
        usage: Usage::RENDER_ATTACHMENT, format: DISPLAY, color_space: wgpu::SurfaceColorSpace::Auto,
        width: SIZE.0, height: SIZE.1, present_mode: wgpu::PresentMode::Fifo,
        desired_maximum_frame_latency: 2, alpha_mode: wgpu::CompositeAlphaMode::Opaque,
        view_formats: vec![],
    };
    let renderer = pollster::block_on(Renderer::initialize(device, queue, config,
        RenderOptions { glass_reflections: false, ..Default::default() }, false, errors, loss,
        info, false)).expect("production transmission renderer");
    (instance, renderer)
}

// Only paints source pixels. Two source-over draws emulate a black glyph
// outline/shadow and a translucent cyan fill, with a fine checker/dashed edge.
// Both arms use the same stroke code in absolute framebuffer coordinates.
const PAINT: &str = r#"
@group(0) @binding(0) var wallpaper: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(2.0*p.x-1.0, 1.0-2.0*p.y, 0.0, 1.0);
}
@fragment fn copy_wallpaper(@builtin(position) p: vec4f) -> @location(0) vec4f {
    return textureLoad(wallpaper, vec2i(p.xy), 0);
}
fn box(p: vec2f, lo: vec2f, hi: vec2f) -> f32 {
    let d = max(lo-p, p-hi);
    return clamp(0.5-max(d.x,d.y), 0.0, 1.0);
}
fn stroke(p: vec2f) -> f32 {
    let fine = select(0.55, 1.0, i32(p.x) % 3 == 1);
    let line = box(p, vec2f(34., 36.5), vec2f(63., 38.5)) * fine;
    let stem = box(p, vec2f(42., 37.), vec2f(44., 48.));
    // Cross x+y=54.5: both refracted composer and naked sharp edge taps
    // must match the precomposited wallpaper, even with opaque high contrast.
    let slash = box(vec2f(p.x-p.y, p.x+p.y), vec2f(-6., 47.), vec2f(11., 68.));
    // Controls: ink over another glass, and ink over exposed air.
    let peer = box(p, vec2f(73., 40.), vec2f(88., 44.));
    let air = box(p, vec2f(10., 12.), vec2f(18., 15.));
    return max(max(max(line,stem),slash), max(peer,air));
}
fn dark(p: vec2f) -> vec4f {
    return vec4f(0.0, 0.0, 0.0, 0.72*stroke(p-vec2f(0., 2.5)));
}
fn bright(p: vec2f) -> vec4f {
    return vec4f(0.04, 0.92, 0.76, 0.83*stroke(p));
}
@fragment fn fill_shadow(@builtin(position) p: vec4f) -> @location(0) vec4f { return dark(p.xy); }
@fragment fn fill_ink(@builtin(position) p: vec4f) -> @location(0) vec4f { return bright(p.xy); }
@fragment fn fill_atlas_ink(@builtin(position) p: vec4f) -> @location(0) vec4f {
    if (p.y < 24.0) { return vec4f(0.04, 0.92, 0.76, 0.83); }
    return bright(p.xy);
}
@fragment fn fill_frost_atlas_ink(@builtin(position) p: vec4f) -> @location(0) vec4f {
    if (p.y < 24.0) {
        // Leave a clear gap at row 12. The second stripe extends into the
        // donor rows and would reach Lower through a combined Frost pyramid.
        let lines = max(box(p.xy, vec2f(8., 3.), vec2f(78., 8.)),
            box(p.xy, vec2f(8., 17.), vec2f(78., 24.)));
        return vec4f(0.04, 0.92, 0.76, 0.83 * lines);
    }
    return bright(p.xy);
}
"#;

fn pipeline(device: &wgpu::Device, module: &wgpu::ShaderModule, entry: &str, format: Format,
    blend: Option<wgpu::BlendState>) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry), layout: None,
        vertex: wgpu::VertexState { module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
        primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module, entry_point: Some(entry), compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None, cache: None,
    })
}

fn paint(encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>, scissor: Option<[u32; 4]>,
    draws: &[(&wgpu::RenderPipeline, Option<&wgpu::BindGroup>)]) {
    paint_scissors(encoder, view, load, [scissor], draws);
}

fn paint_scissors(encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>, scissors: impl IntoIterator<Item = Option<[u32; 4]>>,
    draws: &[(&wgpu::RenderPipeline, Option<&wgpu::BindGroup>)]) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("bounded transcript strokes"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view, depth_slice: None, resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })], ..Default::default()
    });
    for scissor in scissors {
        if let Some([x, y, w, h]) = scissor { pass.set_scissor_rect(x, y, w, h); }
        for &(pipeline, group) in draws {
            pass.set_pipeline(pipeline);
            if let Some(group) = group { pass.set_bind_group(0, group, &[]); }
            pass.draw(0..3, 0..1);
        }
    }
}

#[derive(Debug, PartialEq)]
struct Pixel {
    hdr: [u16; 4], reflected: [u16; 4], guide: [u32; 4], display: [u8; 4],
}

fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((bits >> 10) & 31);
    let mantissa = f32::from(bits & 1023);
    assert!(exponent < 31, "unexpected non-finite half: {bits:#06x}");
    sign * if exponent == 0 { mantissa * 2.0f32.powi(-24) }
        else { (1.0+mantissa/1024.0)*2.0f32.powi(exponent-15) }
}

impl Pixel {
    fn rgb(&self) -> [f32; 3] { [self.hdr[0], self.hdr[1], self.hdr[2]].map(half) }
    fn key(&self) -> f32 { half(self.hdr[3]) }
    fn owner(&self) -> f32 { f32::from_bits(self.guide[3]) }
}

fn read_frame(r: &Renderer, target: &wgpu::Texture) -> Vec<Pixel> {
    let frame = &r.optics.as_ref().expect("optical frame").frame;
    assert_eq!(frame.size, SIZE);
    let images = [&frame.hdr, &frame.reflected, &frame.guide, target];
    let mut size = 0u64;
    let layout = images.map(|t| {
        let pixel = t.format().block_copy_size(None).unwrap();
        let row = (SIZE.0 * pixel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let offset = size;
        size += u64::from(row) * u64::from(SIZE.1);
        (offset, row, pixel)
    });
    let buffer = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("test HDR/R/guide/display"), size, mapped_at_creation: false,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
    });
    let mut encoder = r.device.create_command_encoder(&Default::default());
    for (texture, &(offset, row, _)) in images.iter().zip(&layout) {
        encoder.copy_texture_to_buffer(texture.as_image_copy(), wgpu::TexelCopyBufferInfo {
            buffer: &buffer, layout: wgpu::TexelCopyBufferLayout {
                offset, bytes_per_row: Some(row), rows_per_image: None,
            },
        }, texture.size());
    }
    let submission = r.queue.submit([encoder.finish()]);
    let (tx, rx) = mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| { let _ = tx.send(result); });
    r.device.poll(wgpu::PollType::Wait {
        submission_index: Some(submission), timeout: Some(Duration::from_secs(45)),
    }).expect("bounded offscreen submission");
    rx.try_recv().expect("readback callback").expect("map readback");
    r.check_error().unwrap();
    let mapped = buffer.get_mapped_range(..).unwrap();
    let mut out = Vec::with_capacity((SIZE.0 * SIZE.1) as usize);
    for y in 0..SIZE.1 {
        for x in 0..SIZE.0 {
            let [hdr, reflected, guide, display] = layout.map(|(offset, row, pixel)| {
                let start = (offset + u64::from(y * row + x * pixel)) as usize;
                &mapped[start..start + pixel as usize]
            });
            let h = |b: &[u8]| std::array::from_fn(|i| u16::from_le_bytes(b[2*i..2*i+2].try_into().unwrap()));
            out.push(Pixel { hdr: h(hdr), reflected: h(reflected),
                guide: std::array::from_fn(|i| u32::from_le_bytes(guide[4*i..4*i+4].try_into().unwrap())),
                display: display.try_into().unwrap() });
        }
    }
    drop(mapped);
    buffer.unmap();
    out
}

fn surface(x: f32, y: f32, width: f32, height: f32, corner_radius: f32) -> GlassSurface {
    GlassSurface { x, y, width, height, corner_radius, viewport_width: VIEWPORT[0], viewport_height: VIEWPORT[1] }
}

fn same_frame(where_: &str, a: &[Pixel], b: &[Pixel]) {
    assert_eq!(a.len(), b.len());
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        assert_eq!(a, b, "{where_} at {},{}", i as u32 % SIZE.0, i as u32 / SIZE.0);
    }
}

fn compare_sources(label: &str, clear: &[Pixel], a: &[Pixel], b: &[Pixel], blurred: bool) {
    let mut count = [0; 3];
    let mut excited = [0; 3];
    let mut negative_controls = [0; 2];
    let mut foreground_mix = 0;
    let mut spread = 0.0f32;
    let mut signs = [false; 2];
    for (i, ((clear, a), b)) in clear.iter().zip(a).zip(b).enumerate() {
        let (x, y) = (i as u32 % SIZE.0, i as u32 / SIZE.0);
        let at = || format!("{label} at {x},{y}");
        assert_eq!(a.guide, clear.guide, "wallpaper geometry {}", at());
        assert_eq!(clear.guide[..3], b.guide[..3], "geometry changed {}", at());
        assert_eq!(clear.owner().floor(), b.owner().floor(), "paint owner changed {}", at());
        let lower_count = (256.0 * b.owner().fract()).round() as u32;
        assert!(lower_count <= 4, "Composer-only frame encoded another source: {}", at());
        assert_eq!(a.hdr[3], b.hdr[3], "optical key {}", at());
        assert_eq!(clear.reflected, b.reflected, "R/area {}", at());
        assert_eq!(a.reflected, b.reflected, "wallpaper R/area {}", at());
        assert_eq!(b.reflected[..3], [0; 3], "transmission-only RGB reflection {}", at());

        // Flat 3000 plus its top-left bevel/partial footprint (where the
        // uncovered taps see the same sharp stroke in both arms). Other owners intentionally
        // see different sources in A and B. The mixed metadata is checked globally.
        let diagonal = (24..35).contains(&x) && (21..32).contains(&y);
        let region = if b.key() == 2.0 { Some(0) }
            else if diagonal && b.key() < -4.0 && b.key() > -5.0 { Some(1) }
            else if diagonal && b.key() == 0.0 && b.owner().floor() == 3000.0 { Some(2) }
            else { None };
        if let Some(region) = region {
            count[region] += 1;
            let ar = a.rgb();
            let br = b.rgb();
            let cr = clear.rgb();
            for c in 0..3 {
                assert!((ar[c]-br[c]).abs() <= 0.002, "HDR lane {c} {}: A={ar:?} B={br:?}", at());
                assert!(a.display[c].abs_diff(b.display[c]) <= 2,
                    "resolved BGRA lane {c} {}: A={:?} B={:?}", at(), a.display, b.display);
                if region == 0 && ar[c]-cr[c] > 0.02 { signs[0] = true; }
                if region == 0 && ar[c]-cr[c] < -0.02 { signs[1] = true; }
            }
            if (0..3).any(|c| (ar[c]-cr[c]).abs() > 0.004) { excited[region] += 1; }
            // Past the stroke and its offset shadow, but comfortably inside
            // the planar slab: clear stays sharp, the preset must spread ink.
            if region == 0 && (50..60).contains(&x) && (43..49).contains(&y) {
                spread = spread.max((ar[1]-cr[1]).abs());
            }
        }
        if b.key() == 1.0 || b.key() >= 6.0 {
            assert_eq!(b, clear, "ink/shadow leaked to an unrelated source {}", at());
            if a.hdr[..3] != clear.hdr[..3] {
                negative_controls[(b.key() >= 6.0) as usize] += 1;
            }
        }
        if b.key() < -4.0 && b.key() > -5.0 && (0.0..1.0).contains(&half(b.reflected[3]))
            && half(b.reflected[3]) > 0.0 {
            foreground_mix += 1;
        }
    }
    assert!(count[0] > 100 && count[1] >= 3 && count[2] >= 3 && foreground_mix > 0
        && negative_controls.iter().all(|&n| n >= 10),
        "missing material/coverage controls: {label} {count:?} {negative_controls:?} foreground={foreground_mix}");
    assert!(signs == [true, true] && excited[0] > 20 && excited[2] > 0,
        "fixture did not excite signed/finite-bevel transmission: {label} {excited:?} {signs:?}");
    if blurred {
        assert!(excited[1] > 0 && spread > 0.01,
            "preset Frost did not reach mixed and neighbouring samples: {excited:?}, spread={spread}");
    } else {
        assert!(spread < 0.001, "zero-blur path spread the source: {spread}");
    }
}

#[test]
#[ignore = "isolated CPU SwiftShader Vulkan only, with the private runner's exclusive lock"]
fn composer_callback_matches_pristine_wallpaper_through_path() {
    let (_instance, mut r) = swiftshader_renderer();
    let device = r.device.clone();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    // Moderate linear RGB leaves room for both cyan ink and shadow, and for
    // the lamp's fractional red coverage. Include straight-alpha SVG color.
    const WARM: [u8; 4] = [165, 163, 112, 255];
    const COOL: [u8; 4] = [136, 168, 193, 232];
    let rgba: Vec<u8> = (0..32).flat_map(|y| (0..48).flat_map(move |x|
        if (x / 4 + y / 5) % 3 == 0 { WARM } else { COOL })).collect();
    r.set_svg_dot_background(48, 32, &rgba, DotAnimation::Dawn).unwrap();
    r.set_oneiron_ui(true).unwrap();
    // Fractional silhouette with an angled corner, an ordinary chat slab and
    // an overlapping foreground slab. The peer's flat patch is a source canary.
    r.set_glass_surface(surface(22.25, 19.25, 54.5, 38.25, 13.0)).unwrap();
    let patch = |s| ChatGlassSurface { surface: s, clip: [0.25, 0.5, VIEWPORT[0]-0.25, VIEWPORT[1]-0.5] };
    r.set_oneiron_layout_glass(&[patch(surface(6.5, 31.25, 11.0, 20.0, 2.0))],
        &[(patch(surface(69.25, 32.25, 21.25, 20.0, 1.5)), 0.42)], &[]).unwrap();
    let composer_target = crate::appearance::UI_TARGETS.iter().position(|&(id, _)| id == 3000).unwrap();
    r.apply_panel_edit(PanelEdit::scalar(Control::Target, composer_target as f32)).unwrap();
    r.apply_panel_edit(PanelEdit::scalar(Control::EdgeWidth, 0.048)).unwrap();
    let lamp = UiLight { id: 9000, center: [53.5, 39.25], viewport: VIEWPORT, color: [1.0, 0.24, 0.02],
        power: 1.5, shape: UiLightShape::RoundedTrapezoid { top_width: 7.0, bottom_width: 10.0, height: 3.0, radius: 0.55 } };
    r.set_ui_lights(&[lamp]).unwrap();

    let target = frame_texture(&device, "composer test target", SIZE, DISPLAY,
        Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING | Usage::COPY_SRC | Usage::COPY_DST);
    let view = target.create_view(&Default::default());
    let ordinary = |r: &mut Renderer| {
        r.render_into(false, false, &view).unwrap();
        assert!(r.transcript_planes().is_none(), "ordinary frame retained transcript planes");
        read_frame(r, &target)
    };
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("transcript source strokes only"), source: wgpu::ShaderSource::Wgsl(PAINT.into()),
    });
    let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
    let shadow = pipeline(&device, &shader, "fill_shadow", BACKGROUND_FORMAT, blend);
    let ink = pipeline(&device, &shader, "fill_ink", BACKGROUND_FORMAT, blend);
    let strokes = || [(&shadow, None), (&ink, None)];
    let through_callback = |r: &mut Renderer| {
        let mut calls = 0;
        r.render_into_with_transcript(false, false, &target, &view, RECT, |encoder, source| {
            calls += 1;
            assert_eq!((source.texture().width(), source.texture().height()), SIZE);
            assert_eq!(source.texture().format(), BACKGROUND_FORMAT);
            paint(encoder, source, wgpu::LoadOp::Load, Some(RECT), &strokes());
            Ok(())
        }).unwrap();
        assert_eq!(calls, 1, "transcript callback admission");
        let (hdr, guide, reflected) = r.transcript_planes().expect("active transcript planes");
        let frame = &r.optics.as_ref().unwrap().frame;
        assert_eq!(hdr.texture(), &frame.hdr);
        assert_eq!(guide.texture(), &frame.guide);
        assert_eq!(reflected.texture(), &frame.reflected);
        assert_eq!(hdr, frame.hdr_view);
        assert_eq!(guide, frame.guide_view);
        assert_eq!(reflected, frame.reflected_view);
        assert_eq!(r.transcript_planes(), Some((hdr, guide, reflected)), "accepted planes must reuse their view handles");
        read_frame(r, &target)
    };
    let set_blur = |r: &mut Renderer, blurred: bool| {
        r.apply_panel_edit(if blurred { PanelEdit::inherit(Control::BackgroundBlur) }
            else { PanelEdit::scalar(Control::BackgroundBlur, 0.0) }).unwrap();
        assert_eq!(r.panel_values(false).background_blur, if blurred { 0.40 } else { 0.0 });
    };

    let b = [false, true].map(|blurred| {
        set_blur(&mut r, blurred);
        let clear = ordinary(&mut r);
        // (12, 10) is unobstructed and its four contained source taps are
        // all COOL. Check that decoded, alpha-covered RGB reached the HDR plane.
        let probe = &clear[10 * SIZE.0 as usize + 12];
        assert_eq!(probe.key(), 1.0);
        let expected = COOL[..3].iter().map(|&c| pion_ui::color::srgb_to_linear(f32::from(c) / 255.0)
            * (f32::from(COOL[3]) / 255.0));
        assert!(probe.rgb().into_iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.005),
            "authored SVG color did not reach the unobstructed HDR plane: {:?}", probe.rgb());
        let painted = through_callback(&mut r);
        // Next frame, same renderer and target, retained static background,
        // same layout: no transcript callback or stale Frost contribution.
        let removed = ordinary(&mut r);
        same_frame("after transcript removal", &clear, &removed);
        if blurred {
            r.set_ui_lights(&[]).unwrap();
            let dark = through_callback(&mut r);
            for (lit, unlit) in painted.iter().zip(&dark) {
                assert_eq!((&lit.hdr, &lit.reflected, &lit.guide), (&unlit.hdr, &unlit.reflected, &unlit.guide),
                    "direct source entered the optical planes");
            }
            // At x=53 the trapezoid top is y=37.75. Row 37 covers a
            // quarter pixel; row 39 is fully lit, row 36 lies outside.
            use pion_ui::color::{linear_to_srgb, srgb_to_linear};
            let red = |pixels: &[Pixel], y: usize| pixels[y*SIZE.0 as usize+53].display[2];
            let unlit = srgb_to_linear(f32::from(red(&dark, 37)) / 255.0);
            let quarter_lit = (255.0 * linear_to_srgb(0.75 * unlit + 0.25)).round() as u8;
            assert_eq!(red(&painted, 36), red(&dark, 36), "outside direct light");
            assert_eq!(red(&painted, 39), 255, "full direct light");
            assert!(red(&painted, 37).abs_diff(quarter_lit) <= 2 && quarter_lit > red(&dark, 37) + 8,
                "partial direct light: baseline={}, lit={}, expected={quarter_lit}",
                red(&dark, 37), red(&painted, 37));
            r.set_ui_lights(&[lamp]).unwrap();
            same_frame("after retiring lit/unlit transcript inputs", &clear, &ordinary(&mut r));
        }
        (clear, painted)
    });

    // A: flatten the same GPUI-style strokes over the *raw* SVG background
    // raster, pixel for pixel, before any glass or display conversion. Treat it
    // as an ordinary wallpaper in an otherwise pristine no-transcript frame.
    // Inject only the wallpaper binding to preserve exact RGBA16F source bytes
    // (no sRGB upload round-trip, no synthetic optical shader or override).
    let wallpaper = frame_texture(&device, "A: opaque composited wallpaper", SIZE, BACKGROUND_FORMAT,
        Usage::RENDER_ATTACHMENT | Usage::TEXTURE_BINDING);
    let wallpaper_view = wallpaper.create_view(&Default::default());
    let copy = pipeline(&device, &shader, "copy_wallpaper", BACKGROUND_FORMAT, None);
    let optics = r.optics.as_mut().unwrap();
    let copy_group = bind(&device, &copy.get_bind_group_layout(0),
        vec![wgpu::BindingResource::TextureView(&optics.frame.background_view)]);
    let mut encoder = device.create_command_encoder(&Default::default());
    paint(&mut encoder, &wallpaper_view, wgpu::LoadOp::Clear(wgpu::Color::BLACK), None,
        &[(&copy, Some(&copy_group))]);
    paint(&mut encoder, &wallpaper_view, wgpu::LoadOp::Load, Some(RECT), &strokes());
    r.queue.submit([encoder.finish()]);
    let (source, lens) = optics.background_bindings(&device, Some(&wallpaper_view));
    optics.frame.frost.source = source;
    optics.frame.frost_valid = false;
    optics.frame.lens_optics = lens;
    optics.frame.lens_valid = false;
    for (blurred, (clear, painted)) in [false, true].into_iter().zip(b) {
        set_blur(&mut r, blurred);
        let a = ordinary(&mut r);
        compare_sources(if blurred { "preset blur" } else { "zero blur" }, &clear, &a, &painted, blurred);
    }
    if let Some(error) = pollster::block_on(scope.pop()) { panic!("fixture GPU validation: {error}"); }
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn topbar_local_crop_full_height_preserves_the_composer_and_popup_slots() {
    let (_, mut r, _) = tests::lens_hardware_fixture_with_options(DISPLAY,
        RenderOptions { glass_reflections: false, ..Default::default() });
    r.resize(SIZE.0, SIZE.1).unwrap();
    r.set_svg_dot_background(1, 1, &[41, 63, 87, 255], DotAnimation::Dawn).unwrap();
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_panels(None, Some(surface(8., 0., VIEWPORT[0] - 8., 20., 0.))).unwrap();
    r.set_glass_surface(surface(22.25, 29.25, 54.5, 34.25, 8.)).unwrap();
    r.set_composer_visible(true);
    for control in [Control::BackgroundBlur, Control::AntiAlias, Control::Sharpen] {
        r.apply_panel_edit(PanelEdit::scalar(control, 0.)).unwrap();
    }
    for (control, value) in [(Control::Opacity, 0.0), (Control::GlassBrightness, 1.0)] {
        r.apply_panel_edit(PanelEdit::scalar(control, value)).unwrap();
    }
    let bar = [8, 0, 13, 24]; // All 20 rows of glass plus four donor rows.
    let lower = [5, 29, 87, 35];
    let target = frame_texture(&r.device, "shared replay test", SIZE, DISPLAY, Usage::RENDER_ATTACHMENT | Usage::COPY_SRC);
    let view = target.create_view(&Default::default());
    let shader = r.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None, source: wgpu::ShaderSource::Wgsl(PAINT.into()),
    });
    let ink = pipeline(&r.device, &shader, "fill_atlas_ink", BACKGROUND_FORMAT, Some(wgpu::BlendState::ALPHA_BLENDING));
    let at = |x, y| x + y * SIZE.0 as usize;
    let under_bar = [at(14, 3), at(14, 10), at(14, 16)];
    let donor = at(14, 22);
    let bottom = at(54, 37);
    let patch = |s| ChatGlassSurface { surface: s, clip: [0., 0., VIEWPORT[0], VIEWPORT[1]] };
    let body = patch(surface(4., 1., 24., 26., 0.));
    let popup_pane = patch(surface(30., 30., 42., 24., 0.));
    let over_bar = patch(surface(10., 6., 9., 7., 0.));
    for (transcript, popup) in [(true, false), (false, false), (false, true)] {
        let (mut front, history) = if transcript { (vec![], vec![(body, 0.36, true)]) }
            else { (vec![(body, 0.36, true)], vec![]) };
        if popup {
            front.push((over_bar, 0.62, false));
            front.push((popup_pane, 0.62, false));
        }
        r.set_oneiron_layout_glass_body_scoped(&[], &front, &[], &history).unwrap();
        let owner = if popup { r.foreground_transcript_owner(3).unwrap() } else { 0 };
        assert!(r.admits_topbar_transcript_source(bar, Some((lower, owner))));
        assert!(r.admits_topbar_transcript_source(bar, Some(([5, 23, 87, 35], owner))),
            "independent Topbar and Lower sources admit overlapping crops");
        assert!(r.admits_topbar_transcript_source(bar, None));
        let draw = |r: &mut Renderer, upper| {
            let mut calls = 0;
            r.render_into_with_glass_sources(false, false, &target, &view,
                (owner==0).then_some(lower),upper,(owner!=0).then_some((lower,owner)),
                |encoder, source, band| {
                    calls += 1;
                    let rect=if band==2 {upper.unwrap()} else {lower};
                    paint(encoder,source,wgpu::LoadOp::Load,Some(rect),&[(&ink,None)]);
                    Ok(())
                }).unwrap();
            assert_eq!(calls, 1+usize::from(upper.is_some()));
            read_frame(r, &target)
        };
        let lower_only = draw(&mut r, None);
        let both = draw(&mut r, Some(bar));
        for sample in under_bar {
            if popup && sample == at(14, 10) {
                assert_eq!(both[sample].owner().floor(),3101.,"true popup stays above 3003");
                assert!(both[sample].rgb()[1]>lower_only[sample].rgb()[1]+0.10,
                    "transparent popup retains the shaded Topbar beneath it");
            } else {
                assert_eq!(lower_only[sample].owner(), 3003.);
                assert_eq!(both[sample].owner(), 3003. + 20. / 256.);
                assert_ne!(both[sample].key(), lower_only[sample].key(), "AA distinguishes replay from wall");
                assert!(both[sample].rgb()[1] > lower_only[sample].rgb()[1] + 0.10);
            }
        }
        for sample in [at(6, 10), donor] {
            assert_eq!(both[sample].owner(), 3100., "both sides outside the finite mask keep Raised");
            assert!((f32::from_bits(both[sample].guide[2]) - (2.5 - 0.36)).abs() < 1e-5);
            assert_eq!(both[sample], lower_only[sample]);
        }
        assert_eq!(both[bottom], lower_only[bottom]);
        same_frame("retire just 3003", &lower_only, &draw(&mut r, None));
        // Neighboring flat 3003 samples straddle the crop, with the same
        // integer guide ID. AA/sharpen must reject the replay donor.
        for (control, value) in [(Control::AntiAlias, 1.), (Control::Sharpen, 2.)] {
            r.apply_panel_edit(PanelEdit::scalar(control, value)).unwrap();
        }
        let aa_wall = draw(&mut r, None);
        let aa_replay = draw(&mut r, Some(bar));
        // The four layer taps can straddle x=21's crop edge. The next
        // texel is fully outside every replay sample and keeps its baseline.
        let first_wall = at(22, 15);
        assert_eq!(aa_wall[first_wall],aa_replay[first_wall]);
        assert_ne!(aa_replay[first_wall - 1].key(), aa_replay[first_wall].key());
        for control in [Control::AntiAlias, Control::Sharpen] {
            r.apply_panel_edit(PanelEdit::scalar(control, 0.)).unwrap();
        }
    }
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn topbar_frost_is_independent_and_transmits_through_popup() {
    topbar_frost_pixels(RenderOptions::default());
}

#[test]
#[ignore = "explicit transmission-only headless readback on a hardware Vulkan GPU"]
fn topbar_frost_is_independent_and_transmits_through_popup_transmission_only() {
    topbar_frost_pixels(RenderOptions { glass_reflections: false, ..Default::default() });
}

fn topbar_frost_pixels(options: RenderOptions) {
    let (_, mut r, errors) = tests::lens_hardware_fixture_with_options(DISPLAY, options);
    r.resize(SIZE.0, SIZE.1).unwrap();
    r.set_svg_dot_background(1, 1, &[41, 63, 87, 255], DotAnimation::Dawn).unwrap();
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_panels(None, Some(surface(0., 0., VIEWPORT[0], 22.5, 0.))).unwrap();
    r.set_glass_surface(surface(22.25, 27.25, 54.5, 35.25, 8.)).unwrap();
    r.set_composer_visible(true);
    for id in [3000, 3003] {
        assert_eq!(r.element_values(id).background_blur, 0.40, "Oneiron defaults for {id}");
    }
    assert!(r.foreground_transcript_sigma() > 0.0);
    let lower = [22, 27, 55, 36];
    let bar = [8, 0, 70, 24];
    let target = frame_texture(&r.device, "separate Frost bands", SIZE, DISPLAY, Usage::RENDER_ATTACHMENT | Usage::COPY_SRC);
    let view = target.create_view(&Default::default());
    let shader = r.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None, source: wgpu::ShaderSource::Wgsl(PAINT.into()),
    });
    let ink = pipeline(&r.device, &shader, "fill_frost_atlas_ink", BACKGROUND_FORMAT, Some(wgpu::BlendState::ALPHA_BLENDING));
    let ordinary = |r: &mut Renderer| {
        r.render_into(false, false, &view).unwrap();
        assert!(!r.had_transcript_source() && r.transcript_planes().is_none());
        read_frame(r, &target)
    };
    let draw = |r: &mut Renderer, lower_source: Option<([u32; 4], u32)>, upper_source: Option<[u32; 4]>| {
        let mut calls = 0;
        r.render_into_with_glass_sources(false, false, &target, &view,
            lower_source.filter(|(_,owner)|*owner==0).map(|(rect,_)|rect),upper_source,
            lower_source.filter(|(_,owner)|*owner!=0),|encoder,source,band| {
                calls += 1;
                let rect=if band==2 {upper_source.unwrap()} else {lower_source.unwrap().0};
                paint(encoder,source,wgpu::LoadOp::Load,Some(rect),&[(&ink,None)]);
                Ok(())
            }).unwrap();
        assert_eq!(calls, usize::from(lower_source.is_some())+usize::from(upper_source.is_some()));
        let expected = u32::from(lower_source.is_some()) + u32::from(upper_source.is_some());
        assert_eq!(r.optics.as_ref().unwrap().frame.transcript.as_ref().unwrap().frost_layers(), expected);
        read_frame(r, &target)
    };
    let patch = |s| ChatGlassSurface { surface: s, clip: [0., 0., VIEWPORT[0], VIEWPORT[1]] };
    let at = |x, y| x + y * SIZE.0 as usize;
    // Compare every Lower pixel, including its beveled edges and the AA guard
    // row. The three-row crop gap is within the default Frost kernel's support.
    let lower_rows = at(0, 26)..;
    let upper_rows = ..at(0, 24);
    for popup in [false, true] {
        let owner = if popup {
            let over_bar = patch(surface(10., 5., 10., 10., 0.));
            let selected = patch(surface(30., 28.25, 42., 27., 0.));
            r.set_oneiron_layout_glass_body_scoped(&[], &[(over_bar, 0.62, false), (selected, 0.62, false)], &[], &[]).unwrap();
            r.foreground_transcript_owner(2).unwrap()
        } else { 0 };
        let source = Some((lower, owner));
        assert!(r.admits_topbar_transcript_source(bar, source));
        assert!(r.admits_topbar_transcript_source(bar, None));
        let wall = ordinary(&mut r);
        let lone_lower = draw(&mut r, source, None);
        let both = draw(&mut r, source, Some(bar));
        let lone_bar = draw(&mut r, None, Some(bar));
        if !popup {
            assert_eq!(&both[lower_rows.clone()],&lone_lower[lower_rows.clone()],"independent Composer Frost");
            assert_eq!(&both[upper_rows],&lone_bar[upper_rows],"independent Topbar Frost");
            assert_eq!(&lone_bar[lower_rows.clone()],&wall[lower_rows.clone()],"Topbar keeps distant Composer unchanged");
        } else {
            // The Popup samples already shaded Topbar; its blur may transport
            // that contribution. An exterior witness stays exactly untouched.
            assert_eq!(both[at(85,60)],lone_lower[at(85,60)]);
            assert!(both[at(14,10)].rgb()[1]>wall[at(14,10)].rgb()[1]+0.01,
                "transparent Popup must transmit its current Topbar donor");
        }
        let upper = at(41, 12);
        assert_eq!(both[upper].owner().floor(),3003.);
        assert!(both[upper].owner()>3003.,"Topbar replay coverage remains recorded");
        assert!(both[upper].rgb()[1] > wall[upper].rgb()[1] + 0.05, "Topbar Frost fills the clear gap between its ink stripes");
        assert_ne!(both[upper].display, wall[upper].display, "resolved Topbar ink");
        let bottom = at(43, 38);
        assert!(both[bottom].rgb()[1] > wall[bottom].rgb()[1] + 0.01, "live Lower ink");
        assert_eq!(both[bottom].owner(), if popup { owner as f32 + 100. / 256. } else { 3000. + 4. / 256. });
        if popup {
            let overlap = at(14, 10);
            assert_eq!(both[overlap].owner().floor(),3100.,"unselected popup stays above Topbar");
            assert!(both[overlap].rgb()[1]>wall[overlap].rgb()[1]+0.01,
                "unselected transparent Popup retains Topbar optical contribution");
        }
        same_frame("retire Topbar", &lone_lower, &draw(&mut r, source, None));
        same_frame("retire both replay bands", &wall, &ordinary(&mut r));
    }
    let bar_target = crate::appearance::UI_TARGETS.iter().position(|&(id, _)| id == 3003).unwrap();
    r.apply_panel_edit(PanelEdit::scalar(Control::Target, bar_target as f32)).unwrap();
    r.apply_panel_edit(PanelEdit::scalar(Control::BackgroundBlur, 0.)).unwrap();
    let body = patch(surface(10., 5., 10., 10., 0.));
    r.set_oneiron_layout_glass_body_scoped(&[], &[(body, 0.36, true)], &[], &[]).unwrap();
    assert_eq!(r.element_values(3003).background_blur, 0.);
    assert_eq!(r.element_values(3000).background_blur, 0.40);
    assert_eq!(r.replay_frost(ReplayCrops { lower, topbar: bar, foreground: [0; 4] }, 0) as u32, ReplayFrost::Lower as u32,
        "Raised behind clear Topbar contributes no extra Frost layer");
    tests::finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn foreground_replay_pixels() { check_foreground_replay(false); }

#[test]
#[ignore = "explicit headless Vulkan readback with screen reflections enabled"]
fn foreground_replay_pixels_with_reflections() { check_foreground_replay(true); }

fn check_foreground_replay(glass_reflections: bool) {
    let (_, mut r, errors) = tests::lens_hardware_fixture_with_options(DISPLAY,
        RenderOptions { glass_reflections, ..Default::default() });
    r.resize(SIZE.0, SIZE.1).unwrap();
    r.set_svg_dot_background(1, 1, &[41, 63, 87, 255], DotAnimation::Dawn).unwrap();
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_surface(surface(22.25, 19.25, 54.5, 38.25, 13.0)).unwrap();
    r.set_composer_visible(false);
    let patch = |s| ChatGlassSurface { surface: s, clip: [0.0, 0.0, VIEWPORT[0], VIEWPORT[1]] };
    let lower = patch(surface(28.0, 21.0, 26.0, 29.0, 0.0));
    // Its authored pane reaches the topbar; only the clipped owner can replay.
    let upper = ChatGlassSurface { clip: [38.6, 17.25, 72.25, 53.0],
        ..patch(surface(31.0, 1.0, 44.0, 55.0, 0.0)) };
    let topbar = surface(0.0, 0.0, VIEWPORT[0], 4.0, 0.0);
    let peers = [patch(surface(73.0, 33.0, 19.0, 22.0, 0.0)); 62];
    r.set_oneiron_layout_glass(&peers, &[(lower, 0.36), (upper, 0.62)], &[]).unwrap();
    let id = r.foreground_transcript_owner(2).expect("live popup");
    assert_eq!(id, 3163);
    assert!(r.foreground_transcript_owner(1).is_none());
    assert!(!r.admits_foreground_transcript_source(1024, id - 1));
    assert!(r.admits_foreground_transcript_source(16 * 1024 * 1024 + 1, id));
    let bytes = u64::from(RECT[2]) * u64::from(RECT[3]) * 16;
    r.set_glass_panels(None, Some(surface(0.0, 0.0, VIEWPORT[0], 27.0, 0.0))).unwrap();
    assert!(r.admits_foreground_transcript_source(bytes, id),
        "independent foreground source admits Topbar overlap");
    r.set_glass_panels(None, Some(topbar)).unwrap();
    assert!(r.admits_foreground_transcript_source(bytes, id));

    let edit = |r: &mut Renderer, c, v| { r.apply_panel_edit(PanelEdit::scalar(c, v)).unwrap(); };
    for (c, v) in [(Control::GlassDispersion, 0.0), (Control::AntiAlias, 0.0),
        (Control::Sharpen, 0.0), (Control::Opacity, 0.8), (Control::GlassGreen, 1.0),
        (Control::GlassBrightness, 1.0),(Control::ReflectionStrength,0.4)] {
        edit(&mut r, c, v);
    }
    let device = r.device.clone();
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let target = frame_texture(&device, "popup test target", SIZE, DISPLAY,
        Usage::RENDER_ATTACHMENT | Usage::COPY_SRC);
    let view = target.create_view(&Default::default());
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("synthetic lower ink"), source: wgpu::ShaderSource::Wgsl(PAINT.into()),
    });
    let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
    let ink = pipeline(&device, &shader, "fill_ink", BACKGROUND_FORMAT, blend);
    let at = |x: u32, y: u32| (x + y * SIZE.0) as usize;
    let full = at(54, 37);
    let edge = at(38, 37); // Two of four Screen AA taps own the popup; center stays lower.
    let earlier = at(37, 37);
    let peer = at(79, 41);
    let spread = at(52, 42);
    let ordinary = |r: &mut Renderer| {
        r.render_into(false, false, &view).unwrap();
        assert!(r.transcript_planes().is_none());
        read_frame(r, &target)
    };
    let prior_rgb=std::cell::Cell::new([0.;3]);
    let prior_buffer=r.device.create_buffer(&wgpu::BufferDescriptor {label:Some("same-frame pre-ink donor witness"),
        size:256,usage:wgpu::BufferUsages::COPY_DST|wgpu::BufferUsages::MAP_READ,mapped_at_creation:false});
    let replay_as = |r: &mut Renderer, owner: u32, frost: bool| {
        let mut calls = 0;
        r.render_into_with_glass_sources(false,false,&target,&view,
            (owner==0).then_some(RECT),None,(owner!=0).then_some((RECT,owner)),|encoder,source,_band| {
                calls+=1;
                encoder.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo {origin:wgpu::Origin3d {x:54,y:37,z:0},
                    ..source.texture().as_image_copy()},wgpu::TexelCopyBufferInfo {buffer:&prior_buffer,
                    layout:wgpu::TexelCopyBufferLayout {offset:0,bytes_per_row:Some(256),rows_per_image:None}},
                    wgpu::Extent3d {width:1,height:1,depth_or_array_layers:1});
                paint(encoder,source,wgpu::LoadOp::Load,Some(RECT),&[(&ink,None)]);
                Ok(())
            }).unwrap();
        assert_eq!(calls, 1);
        assert!(r.transcript_planes().is_some());
        assert_eq!(r.last_accepted_optics_dispatch(), Some(true));
        assert_eq!(r.optics.as_ref().unwrap().frame.transcript.as_ref().unwrap().has_frost(), frost);
        let frame=read_frame(r,&target);
        let (tx,rx)=mpsc::channel();
        prior_buffer.map_async(wgpu::MapMode::Read,..,move |result|{let _=tx.send(result);});
        r.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        rx.recv().unwrap().unwrap();
        let bytes=prior_buffer.get_mapped_range(..).unwrap();
        prior_rgb.set(std::array::from_fn(|c|half(u16::from_le_bytes(bytes[2*c..2*c+2].try_into().unwrap()))));
        drop(bytes);prior_buffer.unmap();
        frame
    };
    let replay = |r: &mut Renderer, frost| replay_as(r, id, frost);
    // A foreground source may cross the Topbar: its independent binding keeps
    // ownership and sampling separate from the other two replay bands.
    let mut overlap_calls = 0;
    r.render_into_with_glass_replay(false, false, &target, &view,
        [5, 0, RECT[2], RECT[3]], id, |_, _| { overlap_calls += 1; Ok(()) }).unwrap();
    assert_eq!(overlap_calls, 1);
    let background = ordinary(&mut r);
    let frosted = replay(&mut r, true); // default even with no composer
    assert_eq!(frosted[full].owner(), 3163. + 100. / 256.);
    assert_eq!(frosted[edge].owner(), 3162. + 50. / 256., "{:#?}; local guides {:?}", frosted[edge],
        (35..43).map(|x| frosted[at(x,37)].owner()).collect::<Vec<_>>());
    assert_eq!(frosted[earlier], background[earlier]);
    assert_eq!(frosted[peer], background[peer]);
    assert!(frosted[spread].rgb()[1] > background[spread].rgb()[1] + 0.01);
    assert!(frosted.iter().zip(&background).all(|(a,b)| a.hdr[3] == b.hdr[3] &&
        a.guide[..3] == b.guide[..3] && a.owner().floor() == b.owner()));
    assert!(frosted.iter().all(|p|p.reflected[..3]==[0;3]),
        "layered reflection is already captured in the composed HDR");
    if glass_reflections {
        edit(&mut r,Control::ReflectionStrength,0.);
        let no_reflection=replay(&mut r,true);
        assert!(frosted[full].rgb()[1]>no_reflection[full].rgb()[1]+0.00001,
            "same-source composed reflection witness missing");
        edit(&mut r,Control::ReflectionStrength,0.4);
        same_frame("same-source reflection restore",&frosted,&replay(&mut r,true));
    }
    same_frame("retire popup replay", &background, &ordinary(&mut r));

    // The return-to-bottom control floats over transcript ink and raised
    // content. Only the circle may replace the sharp copy of that ink.
    let button = patch(surface(32., 15., 44., 44., 22.));
    r.set_oneiron_layout_glass_body_scoped(&peers, &[(lower, 0.36, true), (button, 0.62, false)], &[], &[]).unwrap();
    assert_eq!(r.foreground_transcript_owner(2), Some(id));
    let base = ordinary(&mut r);
    let round = replay(&mut r, true);
    assert!(round[spread].rgb()[1] > base[spread].rgb()[1] + 0.01);
    let corner = at(32, 23); // Diagonal ink inside the box but outside the circle.
    assert_eq!(round[corner], base[corner]);
    check_replay_mask(&r, &target, &view, id, &round, [(corner, 0.), (full, 1.), (at(42, 42), 1.), (peer, 0.)]);
    r.set_oneiron_layout_glass(&peers, &[(lower, 0.36), (upper, 0.62)], &[]).unwrap();

    edit(&mut r, Control::BackgroundBlur, 0.0);
    let clear_background=ordinary(&mut r);
    let clear = replay(&mut r, false);
    assert!(clear[full].rgb()[1] > frosted[full].rgb()[1] + 0.2*(1.-0.8_f32.powi(2)),
        "clear ink contrast must survive the receiver's 0.64 coating opacity");
    if !glass_reflections { assert_eq!(clear[spread].rgb(),clear_background[spread].rgb()); }
    assert_eq!(clear[spread].hdr[3], background[spread].hdr[3]);
    assert_eq!(clear[spread].guide[..3], background[spread].guide[..3]);
    assert!(clear[edge].rgb()[1] > background[edge].rgb()[1] + 0.04);
    check_replay_mask(&r, &target, &view, id, &clear, [(earlier, 0.0), (edge, 0.5), (full, 1.0), (peer, 0.0)]);

    // Layered coating is captured in HDR at this seat. The same opacity law
    // still holds after display encoding, with the integer guide owner retained.
    edit(&mut r, Control::Opacity, 0.0);
    let uncoated = replay(&mut r, false);
    assert_eq!(uncoated[full].hdr[3],clear[full].hdr[3]);
    assert!(uncoated[full].rgb()[1]>clear[full].rgb()[1],"coating now belongs to linear seat capture");
    use pion_ui::color::{linear_to_srgb, srgb_to_linear};
    let green = srgb_to_linear(f32::from(uncoated[full].display[1]) / 255.0);
    let coated = (255.0 * linear_to_srgb(0.36 * green + 0.64 * 0.08)).round() as u8;
    assert!(clear[full].display[1].abs_diff(coated) <= 1 && coated.abs_diff(uncoated[full].display[1]) > 3,
        "coating: {:?} vs {:?}, expected G={coated}", clear[full], uncoated[full]);

    // Popup ink is source-over the same-frame shaded Composer/Raised donor.
    // The donor's local brightness therefore contributes through clear ink.
    r.set_composer_visible(true);
    let target_slot = crate::appearance::UI_TARGETS.iter().position(|&(id, _)| id == 3000).unwrap();
    edit(&mut r, Control::Target, target_slot as f32);
    edit(&mut r, Control::GlassBrightness, 0.55);
    edit(&mut r, Control::BackgroundBlur, 0.30);
    let stack_base = ordinary(&mut r);
    let stack = replay(&mut r, true);
    assert_eq!(stack[earlier], stack_base[earlier]);
    assert_eq!(stack[full].owner(), uncoated[full].owner());
    assert_eq!(stack[full].hdr[3], uncoated[full].hdr[3]);
    if !glass_reflections {
        // Preserve all four subpixel taps and bilinear atlas donors: x=55's
        // bright checker owns 1/8, and the two half-covered y rows own 1/4.
        let alpha=0.83*(0.55*0.875+0.125)*0.875;
        for c in 0..3 {
            let expected=prior_rgb.get()[c]*(1.-alpha)+[0.04,0.92,0.76][c]*alpha;
            assert!((stack[full].rgb()[c]-expected).abs()<0.001,
                "Popup must source-over the current shaded donor, channel {c}: {} vs {expected}, baseline {}",stack[full].rgb()[c],stack_base[full].rgb()[c]);
        }
    }
    assert_ne!(stack[full].rgb(),uncoated[full].rgb(),"Composer's shaded donor was discarded");
    assert!(stack[full].rgb()[1] > stack_base[full].rgb()[1] + 0.06);
    same_frame("retire stacked replay", &stack_base, &ordinary(&mut r));

    // Reuse the same frame slot for Composer 3000 after the popup closes.
    r.set_oneiron_layout_glass(&peers, &[], &[]).unwrap();
    r.set_glass_panels(None, Some(surface(0.0, 0.0, VIEWPORT[0], 27.0, 0.0))).unwrap();
    assert!(r.admits_transcript_source(bytes), "independent Composer source admits Topbar overlap");
    r.set_glass_panels(None, Some(topbar)).unwrap();
    assert!(r.admits_transcript_source(bytes));
    let composer_base = ordinary(&mut r);
    let composer = replay_as(&mut r, 0, true);
    assert_eq!(composer[full].owner(), 3000. + 4. / 256.);
    assert!(composer[full].rgb()[1] > composer_base[full].rgb()[1] + 0.06);
    assert_eq!(composer[peer], composer_base[peer]);

    // A clipped Raised receives Lower. The transparent Popup above it also
    // retains that composed contribution, so the inherited Lower digit stays full.
    let raised = patch(surface(30.0, 24.0, 40.0, 26.0, 0.0));
    let popup = ChatGlassSurface { clip: [56.6, 24.0, 72.25, 49.0], ..upper };
    r.set_oneiron_layout_glass(&[], &[(raised, 0.36), (popup, 0.62)], &[]).unwrap();
    let dry = ordinary(&mut r);
    let nested = replay_as(&mut r, 0, true);
    let (mixed, other) = (at(56, 37), at(57, 37));
    assert_eq!(nested[full].owner(), 3100. + 4. / 256.);
    assert_eq!(nested[mixed].owner(),3100.+4./256.,"Lower contribution remains under transparent Popup");
    assert_eq!(nested[other].owner().floor(),dry[other].owner());
    assert!(nested[other].rgb()[1]>dry[other].rgb()[1]+0.01,
        "transparent Popup must retain the replayed Lower contribution");
    assert!(nested[full].rgb()[1] > dry[full].rgb()[1] + 0.04);
    assert_ne!(nested[full].rgb(),composer[full].rgb(),
        "the additional Raised optical seat must contribute to current Lower");
    assert_eq!(nested[full].guide[..3], dry[full].guide[..3]);
    assert_eq!(nested[full].hdr[3], dry[full].hdr[3]);
    if glass_reflections {
        edit(&mut r,Control::Target,0.);
        edit(&mut r,Control::ReflectionStrength,0.);
        let no_reflection=replay_as(&mut r,0,true);
        assert!(nested[full].rgb()[1]>no_reflection[full].rgb()[1]+0.00001,
            "Raised composed reflection uses its current Composer environment");
        edit(&mut r,Control::ReflectionStrength,0.4);
    } else {assert_eq!(nested[full].reflected,dry[full].reflected);}
    check_replay_mask(&r,&target,&view,0,&nested,[(full,1.),(mixed,1.),(other,1.),(peer,0.)]);
    same_frame("retire Raised Composer replay", &dry, &ordinary(&mut r));
    if let Some(error) = pollster::block_on(scope.pop()) { panic!("popup GPU validation: {error}"); }
    tests::finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit 96×68 headless Vulkan transmission readback"]
fn raised_transmits_each_clipped_base_optical_seat() {
    let (_, mut r, errors) = tests::lens_hardware_fixture_with_options(DISPLAY,
        RenderOptions { glass_reflections: false, ..Default::default() });
    r.resize(SIZE.0, SIZE.1).unwrap();
    r.set_svg_dot_background(1, 1, &[115, 153, 180, 255], DotAnimation::Dawn).unwrap();
    r.set_oneiron_ui(true).unwrap();
    r.set_composer_visible(false);
    for (control, value) in [(Control::BackgroundBlur, 0.0), (Control::GlassBrightness, 0.65),
        (Control::Opacity, 0.5), (Control::GlassRed, 0.2), (Control::GlassGreen, 0.4),
        (Control::GlassBlue, 0.6), (Control::GlassDispersion, 0.0)] {
        r.apply_panel_edit(PanelEdit::scalar(control, value)).unwrap();
    }
    let target = frame_texture(&r.device, "Raised + Base test", SIZE, DISPLAY,
        Usage::RENDER_ATTACHMENT | Usage::COPY_SRC);
    let view = target.create_view(&Default::default());
    let pane = surface(16.0, 12.0, 64.0, 44.0, 0.0);
    let base = ChatGlassSurface { surface: pane, clip: [16.0, 12.0, 60.0, 56.0] };
    let raised = (ChatGlassSurface { surface: pane, clip: [16.0, 12.0, 80.0, 56.0] }, 0.36);
    let mut render = |bases: &[ChatGlassSurface], raised: &[(ChatGlassSurface, f32)]| {
        r.set_oneiron_layout_glass(bases, raised, &[]).unwrap();
        r.render_into(false, false, &view).unwrap();
        read_frame(&r, &target)
    };
    let (inside, outside) = ((33 * SIZE.0 + 44) as usize, (33 * SIZE.0 + 68) as usize);
    let wall = render(&[], &[]);
    let lower = render(&[base], &[]);
    let upper = render(&[], &[raised]);
    let pair = render(&[base], &[raised]);
    let duplicate = render(&[base, base], &[raised]);
    assert_eq!(pair[inside].owner(), 3101.0); // nearer owner survives the chord
    // Single-face output defers coating to resolve; layered HDR has already
    // captured it. Compare their final display outside the clipped Base.
    for c in 0..3 { assert!(pair[outside].display[c].abs_diff(upper[outside].display[c]) <= 1); }
    assert_eq!(pair[inside].hdr[..3], duplicate[inside].hdr[..3]); // same-Z paint alternatives
    for c in 0..3 {
        let single = upper[inside].rgb()[c];
        // The single path keeps uncoated HDR. Each overlapping seat now
        // applies its own gain and coating before the next pane samples it.
        assert!((single - wall[inside].rgb()[c] * 0.65).abs() < 0.001);
        assert!((lower[inside].rgb()[c] - single).abs() < 0.001);
        let coating = pion_ui::color::srgb_to_linear([0.2, 0.4, 0.6][c]) * 0.08 * 0.5_f32.powi(2);
        let expected = (single * 0.75 + coating) * 0.65 * 0.75 + coating;
        assert!(pair[inside].rgb()[c] < single * 0.8, "second seat attenuation missing");
        assert!((pair[inside].rgb()[c] - expected).abs() < 0.0003,
            "each clipped optical seat transmits and coats once, channel {c}: {} vs {expected}",pair[inside].rgb()[c]);
    }
    tests::finish_hardware_fixture(&r, &errors);
}

#[test]
#[ignore = "explicit 96×68 headless Vulkan optics readback"]
fn transcript_raised_keeps_optical_donor_under_live_composer_owner() {
    let (_, mut r, errors) = tests::lens_hardware_fixture_with_options(DISPLAY,
        RenderOptions { glass_reflections: false, ..Default::default() });
    r.resize(SIZE.0, SIZE.1).unwrap();
    r.set_svg_dot_background(1, 1, &[115, 153, 180, 255], DotAnimation::Dawn).unwrap();
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_surface(surface(28.5, 25.5, 40.0, 30.0, 10.0)).unwrap();
    for (control,value) in [(Control::UiBrightness,1.),(Control::GlassBrightness,0.65),(Control::Opacity,0.),
        (Control::BackgroundBlur,0.),(Control::GlassDispersion,0.)] {
        r.apply_panel_edit(PanelEdit::scalar(control,value)).unwrap();
    }
    let target = frame_texture(&r.device, "TranscriptRaised scope test", SIZE, DISPLAY,
        Usage::RENDER_ATTACHMENT | Usage::COPY_SRC);
    let view = target.create_view(&Default::default());
    let draw = |r: &mut Renderer| {
        r.render_into(false, false, &view).unwrap();
        read_frame(r, &target)
    };
    let at = |x, y| (y * SIZE.0 + x) as usize;
    let mid = at(48, 40);
    let diagonal = at(32, 31); // One of four Screen AA sites lies outside this cut.
    let side = at(28, 40); // Two of four Screen AA sites lie outside this side.
    let exposed = [at(22, 40), at(75, 40), at(29, 26), at(67, 26)];
    let plate = ChatGlassSurface { surface: surface(15.0, 16.0, 66.0, 44.0, 1.0),
        clip: [0.0, 20.0, 96.0, 68.0] };
    let raised = (plate, 0.36);
    let plain = draw(&mut r);
    r.set_oneiron_layout_glass_scoped(&[], &[], &[], &[raised]).unwrap();
    let scoped = draw(&mut r);
    for i in [mid,at(40,30)] { for c in 0..3 {
        assert!((scoped[i].rgb()[c]-plain[i].rgb()[c]*0.65).abs()<0.001,
            "scoped Raised must remain an optical donor under Composer");
    }}
    assert_eq!(scoped[mid].owner(), 3000.0);
    for i in exposed { assert_eq!(scoped[i].owner(), 3100.0, "exposed plate at {i}"); }
    for i in [side,diagonal] {
        assert_eq!(scoped[i].owner(),3000.0);
        assert!(scoped[i].rgb().iter().all(|v|v.is_finite()));
    }
    assert_eq!(scoped[at(48, 18)].owner(), 0.0); // inherited scroll clip

    // Model/thinking Raised still takes the original front stack.
    r.set_oneiron_layout_glass(&[], &[raised], &[]).unwrap();
    let model = draw(&mut r);
    assert_eq!(model[mid].owner(), 3100.0);
    assert_ne!(model[mid].rgb(), plain[mid].rgb());

    // Popup replay counts all surviving foreground, with the popup last.
    r.set_oneiron_layout_glass_scoped(&[], &[raised, (plate, 0.62)], &[], &[raised]).unwrap();
    assert_eq!(r.foreground_transcript_owner(3), Some(3102));
    assert_eq!(r.foreground_transcript_owner(2), None);
    r.set_oneiron_layout_glass_scoped(&[], &[], &[], &[raised]).unwrap();
    assert_eq!(r.foreground_transcript_owner(1), None);

    r.set_oneiron_ui(false).unwrap();
    let rounded = draw(&mut r);
    assert_eq!(scoped[at(32, 29)].owner(), 3100.0);
    assert_eq!(rounded[at(32, 29)].owner(), 3000.0);
    r.set_oneiron_ui(true).unwrap();
    r.set_composer_visible(false);
    let no_composer = draw(&mut r);
    assert_eq!(no_composer[mid].owner(), 3100.0);
    for i in exposed { assert_eq!(no_composer[i], scoped[i]); }
    r.set_composer_visible(true);

    // At this small viewport the Composer mount sits at Z=.395. Move only
    // the probe slab to .45 to exercise direct blocking of that same lamp.
    let lamp = UiLight { id: 9000, center: [20.0, 40.5], viewport: VIEWPORT, color: [1.0, 0.0, 0.0],
        power: 0.5, shape: UiLightShape::ComposerCorner { end: [58.0, 40.5], stroke: 3.0, clip: None } };
    r.set_oneiron_layout_glass_scoped(&[], &[], &[], &[(plate, 0.45)]).unwrap();
    let scoped_dark = draw(&mut r);
    r.set_ui_lights(&[lamp]).unwrap();
    let lit = draw(&mut r);
    assert!(lit[mid].display[2] > scoped_dark[mid].display[2] + 8);
    assert!(lit[side].display[2] > scoped_dark[side].display[2] + 8);
    assert!(lit[exposed[0]].rgb()[0]>scoped_dark[exposed[0]].rgb()[0]+0.3,
        "transparent scoped pane must retain the direct lamp");
    r.set_oneiron_layout_glass(&[], &[(plate, 0.45)], &[]).unwrap();
    let blocked = draw(&mut r);
    r.set_ui_lights(&[]).unwrap();
    let dark = draw(&mut r);
    let lamp_delta=blocked[mid].rgb()[0]-dark[mid].rgb()[0];
    assert!((lamp_delta-0.5*0.65).abs()<0.003,
        "transparent Raised transmits the earlier mounted lamp once: {lamp_delta}");
    r.set_oneiron_layout_glass(&[], &[], &[]).unwrap();
    same_frame("retire scoped glass", &plain, &draw(&mut r));
    tests::finish_hardware_fixture(&r, &errors);
}

// Model the two local display snapshots around GPUI's ordinary lower-span draw.
// Run the actual GPUI mask WGSL against the just-resolved optics planes.
fn check_replay_mask(r: &Renderer, target: &wgpu::Texture, view: &wgpu::TextureView,
    id: u32, before_pixels: &[Pixel], probes: [(usize, f32); 4]) {
    use wgpu::util::DeviceExt;
    let device = &r.device;
    let [x, y, w, h] = RECT;
    let snapshot = || frame_texture(device, "local display snapshot", (w,h), DISPLAY,
        Usage::COPY_DST | Usage::TEXTURE_BINDING);
    let (before, after) = (snapshot(), snapshot());
    let (before_view, after_view) = (before.create_view(&Default::default()), after.create_view(&Default::default()));
    let (hdr, guide, reflected) = r.transcript_planes().unwrap();
    let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None, contents: bytemuck::cast_slice(&[x, y, 0, id, 0, if id == 0 { 1 } else { 4 }, 0, 0]), usage: wgpu::BufferUsages::UNIFORM,
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None, entries: &(0..6).map(|binding| wgpu::BindGroupLayoutEntry {
            binding, visibility: wgpu::ShaderStages::FRAGMENT, count: None,
            ty: if binding == 0 { wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None,
            } } else { wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2, multisampled: false,
            } },
        }).collect::<Vec<_>>(),
    });
    let group = bind(device, &layout, std::iter::once(params.as_entire_binding()).chain(
        [&before_view, &after_view, &hdr, &guide, &reflected].map(wgpu::BindingResource::TextureView)).collect());
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None, bind_group_layouts: &[Some(&layout)], immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("actual GPUI replay mask"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../../gpui-wgpu/src/transcript_glass.wgsl").into()),
    });
    let mask = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None, layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_glass"), buffers: &[], compilation_options: Default::default() },
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs_glass"), compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format: DISPLAY, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
        primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview_mask: None, cache: None,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    let snapshot = |encoder: &mut wgpu::CommandEncoder, dst: &wgpu::Texture| {
        encoder.copy_texture_to_texture(wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d { x, y, z: 0 }, ..target.as_image_copy()
        }, dst.as_image_copy(), dst.size());
    };
    snapshot(&mut encoder, &before);
    let paint_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None, source: wgpu::ShaderSource::Wgsl(PAINT.into()),
    });
    let ink = pipeline(device, &paint_shader, "fill_ink", DISPLAY, Some(wgpu::BlendState::ALPHA_BLENDING));
    paint(&mut encoder, view, wgpu::LoadOp::Load, Some(RECT), &[(&ink, None)]);
    snapshot(&mut encoder, &after);
    r.queue.submit([encoder.finish()]);
    let sharp = read_frame(r, target);
    let mut encoder = device.create_command_encoder(&Default::default());
    paint(&mut encoder, view, wgpu::LoadOp::Load, Some(RECT), &[(&mask, Some(&group))]);
    r.queue.submit([encoder.finish()]);
    let masked = read_frame(r, target);
    use pion_ui::color::{linear_to_srgb, srgb_to_linear};
    for (i, coverage) in probes {
        let a = before_pixels[i].display;
        let b = sharp[i].display;
        assert_ne!(a, b, "mask canary {i}");
        for c in 0..3 {
            let linear = |v: u8| srgb_to_linear(f32::from(v) / 255.0);
            let expected = (255.0 * linear_to_srgb(linear(a[c]) * coverage + linear(b[c]) * (1.0 - coverage))).round() as u8;
            assert!(masked[i].display[c].abs_diff(expected) <= 1, "mask at {i}/{c}: {:?}, expected {expected}", masked[i]);
        }
        assert_eq!(masked[i].display[3], 255);
    }
}
