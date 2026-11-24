include!("lens_moving_reflection_gpu_tests.rs");

// Private numeric ROI; the wallpaper is supplied explicitly and never bundled.
// Reference SHA-256: 60e5bd75b7689f500f130b2c8d60d98f6b44abc1e77a72a5cf0364e0f2a1b032.
#[test]
#[ignore = "explicit headless Vulkan ROI; set PION_REFLECTION_RGBA to the decoded 2880x2880 RGBA8 reference fixture"]
fn rear_wallpaper_reflection_dynamics() {
    const WIDTH: u32 = 1714;
    const HEIGHT: u32 = 1382;
    const X: u32 = 116;
    const START: u32 = 104;
    const ROWS: u32 = 1248;
    // The caller owns decoding. The opt-in test only consumes a bounded
    // local RGBA fixture (or /dev/stdin); it never opens a media helper.
    use std::io::Read;
    let path = std::env::var_os("PION_REFLECTION_RGBA").expect("local raw RGBA fixture");
    const BYTES: usize = 2880 * 2880 * 4;
    let mut decoded = vec![0u8; BYTES];
    let mut input = std::fs::File::open(path).unwrap();
    input.read_exact(&mut decoded).unwrap();
    assert_eq!(input.read(&mut [0u8; 1]).unwrap(), 0, "unexpected trailing fixture data");

    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(WIDTH, HEIGHT).unwrap();
    r.set_image_background(2880, 2880, &decoded).unwrap();
    drop(decoded);
    edit(&mut r, Control::Target, 1.0);
    assert_eq!(r.selected_target(), 3000);
    edit(&mut r, Control::Glass, 0.0);
    edit(&mut r, Control::Target, 3.0);
    assert_eq!(r.selected_target(), 3002);
    for (control, value) in [(Control::Glass, 1.0), (Control::EdgeWidth, 0.005),
        (Control::ReflectionRoughness, 0.1), (Control::BackgroundBlur, 0.45),
        (Control::Opacity, 0.0), (Control::Target, 0.0), (Control::AntiAlias, 1.0),
        (Control::AaStrength, 1.0), (Control::AaThreshold, 0.01), (Control::AaRadius, 2.0),
        (Control::Sharpen, 0.0), (Control::Exposure, 0.0)] {
        edit(&mut r, control, value);
    }
    r.set_glass_panels(Some(GlassSurface { x: 0.0, y: 0.0, width: 88.0 * 4.0 / 3.0,
        height: HEIGHT as f32, viewport_width: WIDTH as f32, viewport_height: HEIGHT as f32,
        corner_radius: 0.0 }), None).unwrap();
    let target = r.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("rear reflection ROI"),
        size: wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
        format: FORMAT, view_formats: &[],
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    });
    let view = target.create_view(&Default::default());
    let mut draw = |strength| {
        edit(&mut r, Control::Target, 3.0);
        edit(&mut r, Control::ReflectionStrength, strength);
        edit(&mut r, Control::Target, 0.0);
        if let Err(error) = r.render_into(false, &PanelDraw::default(), 1.0, false, &target, &view) {
            if r.finish().is_err() { unknown(&error); }
            panic!("wallpaper ROI: {error}");
        }
        let stride = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        readback(&r, (stride * ROWS) as usize, |encoder, dst| {
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo { texture: &target, mip_level: 0,
                    origin: wgpu::Origin3d { x: X, y: START, z: 0 }, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyBufferInfo { buffer: dst, layout: wgpu::TexelCopyBufferLayout {
                    offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(ROWS) } },
                wgpu::Extent3d { width: 1, height: ROWS, depth_or_array_layers: 1 });
        }).chunks_exact(stride as usize).map(|p| {
            0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])
        }).collect::<Vec<_>>()
    };
    let off = draw(0.0);
    let on = draw(0.4);
    finish_hardware_fixture(&r, &errors);
    let signal: Vec<_> = on.iter().zip(&off).map(|(a, b)| a - b).collect();
    let mean = signal.iter().sum::<f64>() / f64::from(ROWS);
    // Remove broad wallpaper brightness and reject single-pixel slopes;
    // this band measures local highlight/trough modulation in display codes.
    let mut band: Vec<_> = signal.windows(25).map(|p| {
        p[10..15].iter().sum::<f64>() / 5.0 - p.iter().sum::<f64>() / 25.0
    }).collect();
    let rms = (band.iter().map(|v| v * v).sum::<f64>() / band.len() as f64).sqrt();
    band.sort_by(f64::total_cmp);
    let low = band[band.len() / 100];
    let high = band[99 * band.len() / 100];
    eprintln!("REAR WALL y={START}..{} x={X}: mean={mean:.4} mediumRMS={rms:.4} p01/p99={low:.4}/{high:.4}", START + ROWS);
    // Frozen 827: mean 38.5530, RMS 0.8488, p01/p99 −3.9499/2.8696.
    assert!((0.95..=1.05).contains(&(mean / 38.5530)), "rear display level drifted");
    assert!(rms > 1.04 && low < -3.8 && high > 3.6 && high - low > 7.5,
        "missing supported peaks/troughs at window resolution");
}
