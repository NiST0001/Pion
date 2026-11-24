// Included by renderer::tests::lens_preview. Numeric samples from the
// silhouette fixture, selected by an independent f64 receiver-area trace.
#[test]
#[ignore = "explicit bounded headless readback on hardware Vulkan"]
fn real_gpu_lens_critical_roll_footprint() {
    use crate::glass_surface::ChatGlassSurface;
    const WIDTH: u32 = 1714;
    const HEIGHT: u32 = 1382;
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(WIDTH, HEIGHT).unwrap();
    r.set_ui_lights(&[]).unwrap();
    for (control, value) in [(Control::ReflectionRoughness, 0.05), (Control::BackgroundBlur, 0.4),
        (Control::ReflectionStrength, 0.4), (Control::Opacity, 0.0), (Control::Sharpen, 0.0)] {
        edit(&mut r, control, value);
    }
    let target = r.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("critical roll headless target"), size: r.frame.hdr.size(), mip_level_count: 1,
        sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[],
    });
    let wallpaper = reference_rgba("PION_CRITICAL_ROI_RGBA");
    let points = [(474,365), (474,364), (473,365), (475,365), (474,366), (439,1218), (389,1211), (499,389)];
    let decode = |b: &[u8], c: usize| {
        let bits = u16::from_le_bytes([b[2*c], b[2*c+1]]);
        let e = i32::from((bits >> 10) & 31);
        let m = f32::from(bits & 1023) / 1024.0;
        let v = if e == 0 { m * 2.0_f32.powi(-14) } else if e == 31 { f32::NAN }
            else { (1.0 + m) * 2.0_f32.powi(e - 15) };
        if bits & 32768 != 0 { -v } else { v }
    };
    let (mw, mh) = if wallpaper.is_some() { (2880, 2880) } else { (WIDTH, HEIGHT) };
    let white = vec![255; (mw * mh * 4) as usize];
    let mut failures = Vec::new();
    for (source, sequence, rgba) in [("white", 1, Some(white.as_slice())), ("wallpaper", 2, wallpaper.as_deref())] {
        let Some(rgba) = rgba else { continue; };
        assert_eq!(r.update_media_background(1903, sequence, mw, mh, rgba), Ok(true));
        for (width, offset) in [(0.054, 0.0), (0.054, 0.25), (0.005, 0.0), (0.005, 0.25)] {
            let surface = |x: f32, y: f32, width, height, corner_radius| GlassSurface {
                x: x + offset, y: y + offset, width, height, corner_radius,
                viewport_width: WIDTH as f32, viewport_height: HEIGHT as f32,
            };
            edit(&mut r, Control::EdgeWidth, width);
            r.set_glass_surface(surface(330.35,1190.25,650.0,142.0,41.0)).unwrap();
            r.set_ui_materials(UiMaterialSnapshot { glass: Some(surface(365.15,1205.8,92.5,72.4,36.2)), emission: None }).unwrap();
            r.set_glass_panels(Some(surface(0.0,0.0,155.25,HEIGHT as f32,0.0)), None).unwrap();
            r.set_chat_glass(&[ChatGlassSurface { surface: surface(460.35,350.8,76.4,76.4,38.2),
                clip: [0.0,0.0,WIDTH as f32,HEIGHT as f32] }]).unwrap();
            if let Err(e) = r.render_into(false, &PanelDraw::default(), 1.0, false, &target, &target.create_view(&Default::default())) {
                if r.finish().is_err() { unknown(&e); }
                panic!("critical roll: {e}");
            }
            let samples = readback(&r, 16 * points.len(), |encoder, dst| {
                for (i, &(x,y)) in points.iter().enumerate() {
                    for (j, texture) in [&r.frame.hdr, &r.frame.reflected].into_iter().enumerate() {
                        encoder.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo {
                            texture, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All,
                        }, wgpu::TexelCopyBufferInfo { buffer: dst, layout: wgpu::TexelCopyBufferLayout {
                            offset: (i * 16 + j * 8) as u64, bytes_per_row: None, rows_per_image: None,
                        } }, wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 });
                    }
                }
            });
            for (i, data) in samples.chunks_exact(16).enumerate() {
                let reflected: [f32;3] = std::array::from_fn(|c| decode(&data[8..], c));
                let through: [f32;3] = std::array::from_fn(|c| decode(data, c) - reflected[c]);
                eprintln!("CRITICAL {source} edge={width} shift={offset} {:?} T={through:?} R={reflected:?}", points[i]);
                let selected = (width == 0.054 && (i == 0 || i == 5)) || (width == 0.005 && i == 6);
                let min = if source == "white" { 0.005 } else { 0.00002 };
                if !through.iter().chain(&reflected).all(|v| v.is_finite()) || (selected && through[2] < min) {
                    failures.push((source, width, offset, points[i], through, reflected));
                }
            }
        }
    }
    finish_hardware_fixture(&r, &errors);
    assert!(failures.is_empty(), "covered finite receiver-area samples: {failures:?}");
}
