// Included by renderer::tests::lens_preview.
#[test]
#[ignore = "explicit bounded headless readback on hardware Vulkan"]
fn real_gpu_lens_silhouette_footprint() {
    use crate::glass_surface::ChatGlassSurface;
    const WIDTH: u32 = 1714;
    const HEIGHT: u32 = 1382;
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(WIDTH, HEIGHT).unwrap();
    for (control, value) in [(Control::EdgeWidth, 0.054), (Control::ReflectionRoughness, 0.05),
        (Control::BackgroundBlur, 0.4), (Control::ReflectionStrength, 0.4),
        (Control::Opacity, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 0.0),
        (Control::AntiAlias, 1.0), (Control::AaStrength, 1.0)] {
        edit(&mut r, control, value);
    }
    let surface = |x, y, width, height, corner_radius| GlassSurface {
        x, y, width, height, corner_radius, viewport_width: WIDTH as f32, viewport_height: HEIGHT as f32,
    };
    r.set_glass_surface(surface(330.35, 1190.25, 650.0, 142.0, 41.0)).unwrap();
    r.set_ui_materials(UiMaterialSnapshot {
        glass: Some(surface(365.15, 1205.8, 92.5, 72.4, 36.2)), emission: None,
    }).unwrap();
    r.set_glass_panels(Some(surface(0.0, 0.0, 155.25, HEIGHT as f32, 0.0)), None).unwrap();
    edit(&mut r, Control::Target, 3.0);
    edit(&mut r, Control::BackgroundBlur, 1.0);
    edit(&mut r, Control::Target, 0.0);
    r.set_chat_glass(&[
        ChatGlassSurface { surface: surface(460.35, 350.8, 76.4, 76.4, 38.2), clip: [0.0, 0.0, WIDTH as f32, HEIGHT as f32] },
        ChatGlassSurface { surface: surface(680.0, 330.0, 600.0, 250.0, 17.0), clip: [0.0, 400.75, WIDTH as f32, HEIGHT as f32] },
    ]).unwrap();
    let target = |w,h| r.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("silhouette bounded readback"), size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
        format: FORMAT, view_formats: &[], usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    });
    let native = target(WIDTH, HEIGHT);
    let scaled = target(1286, 1037);
    let read = |r: &Renderer, texture: &wgpu::Texture, rect: [u32;4], bpp: u32| {
        let [x,y,w,h] = rect;
        let stride = (w*bpp).div_ceil(256)*256;
        readback(r, (stride*h) as usize, |encoder, dst| {
            encoder.copy_texture_to_buffer(wgpu::TexelCopyTextureInfo {
                texture, mip_level: 0, origin: wgpu::Origin3d { x, y, z: 0 }, aspect: wgpu::TextureAspect::All,
            }, wgpu::TexelCopyBufferInfo {
                buffer: dst, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(stride), rows_per_image: Some(h) },
            }, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
        }).chunks_exact(stride as usize).flat_map(|row| row[..(w*bpp) as usize].iter().copied()).collect::<Vec<_>>()
    };
    let half = |data: &[u8], i: usize| {
        let v = u16::from_le_bytes([data[i*2], data[i*2+1]]);
        let mantissa = f32::from(v & 1023) / 1024.0;
        let e = i32::from((v >> 10) & 31);
        let m = if e == 0 { mantissa * 2.0_f32.powi(-14) } else if e == 31 { f32::NAN }
            else { (1.0 + mantissa) * 2.0_f32.powi(e - 15) };
        if v & 0x8000 != 0 { -m } else { m }
    };
    let observe = std::env::var_os("PION_FOOTPRINT_OBSERVE").is_some();
    let wallpaper = reference_rgba("PION_FOOTPRINT_RGBA");
    // Media dimensions and source are fixed per fixture. Run the optional
    // reference image in a separate invocation from the procedural trio.
    let sources: &[&str] = if wallpaper.is_some() { &["wallpaper"] } else { &["white", "black", "split"] };
    for (serial, &source) in sources.iter().enumerate() {
        if let Some(rgba) = &wallpaper {
            r.set_image_background(2880, 2880, rgba).unwrap();
        } else {
            let rgba = media_at(WIDTH, HEIGHT, |x,_| match source {
                "white" => [255;4], "black" => [0,0,0,255],
                _ if x < 495 => [235,20,0,255], _ => [0,55,215,255],
            });
            r.update_media_background(1902, serial as u64 + 1, WIDTH, HEIGHT, &rgba).unwrap();
        }
        let draw = |r: &mut Renderer, t: &wgpu::Texture| {
            let result = r.render_into(false, &PanelDraw::default(), 1.0, false, t, &t.create_view(&Default::default()));
            if let Err(e) = result {
                if r.finish().is_err() { unknown(&e); }
                panic!("silhouette fixture: {e}");
            }
        };
        draw(&mut r, &native);
        // Pixel rectangles in native 1714x1382 storage. Read HDR and R separately to classify T.
        for (name, rect) in [("rail", [151, 640, 12, 64]), ("avatar", [458, 348, 82, 82]),
            ("chat clip", [890, 399, 4, 4]), ("composer/attachment", [328, 1188, 132, 148])] {
            let hdr = read(&r, &r.frame.hdr, rect, 8);
            let reflected = read(&r, &r.frame.reflected, rect, 8);
            let rgb = read(&r, &native, rect, 4);
            let mut black = 0;
            let mut t_black = 0;
            for ((h,re), display) in hdr.chunks_exact(8).zip(reflected.chunks_exact(8)).zip(rgb.chunks_exact(4)) {
                assert!((0..4).all(|i| half(h,i).is_finite() && half(re,i).is_finite()));
                black += usize::from(display[..3] == [0;3]);
                t_black += usize::from((0..3).all(|i| (half(h,i)-half(re,i)).abs() < 1e-6));
            }
            eprintln!("SILHOUETTE {source} {name} {rect:?}: display black={black} T black={t_black}");
            if !observe && source == "black" { assert_eq!(black, (rect[2]*rect[3]) as usize); }
            if name == "rail" && source == "white" {
                let t = |x: usize| half(&hdr[x*8..], 0) - half(&reflected[x*8..], 0);
                eprintln!("SILHOUETTE white rail y=640 x=151..163 T={:?}", (0..12).map(t).collect::<Vec<_>>());
                if !observe {
                    assert_eq!(t(5), 1.0, "wholly exterior x=156");
                    assert!(t(4) >= 0.749, "x=155 has 75% exterior even if the glass interval is fully dark");
                }
            }
            if name == "chat clip" {
                let code = |row: usize, channel| half(&hdr[(4*row)*8..],channel);
                eprintln!("SILHOUETTE {source} clip x=890 y=399..403 T+R={:?}",
                    (0..4).map(|row| [code(row, 0), code(row, 1), code(row, 2)]).collect::<Vec<_>>());
                if !observe && matches!(source, "white" | "split") {
                    if source == "white" { assert_eq!(code(0, 0), 1.0, "uncovered exterior"); }
                    for c in 0..3 {
                        assert!((code(1,c) - (0.75*code(0,c) + 0.25*code(2,c))).abs() < 0.002,
                            "clipped y=400 pixel has 25% glass, channel {c}");
                    }
                }
            }
        }
        if source == "white" {
            draw(&mut r, &scaled);
            let rect = [343, 260, 62, 62];
            let rgb = read(&r, &scaled, rect, 4);
            let black = rgb.chunks_exact(4).filter(|p| p[..3] == [0;3]).count();
            eprintln!("SILHOUETTE {source} scaled avatar {rect:?}: display black={black}");
            if !observe { assert_eq!(&rgb[..4], &[255;4], "scaled exterior"); }
        }
    }
    finish_hardware_fixture(&r, &errors);
}
