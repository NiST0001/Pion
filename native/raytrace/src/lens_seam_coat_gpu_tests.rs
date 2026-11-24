// Included by lens_preview_gpu_tests.rs; use production optics and resolve.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn joined_panel_coating_uses_fractional_owners() {
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    eprintln!("LENS joined coating adapter={}", adapter.get_info().name);
    r.set_composer_visible(false);
    r.set_ui_lights(&[]).unwrap();
    for (key, value) in [
        (Control::Glass, 1.0), (Control::EdgeWidth, 0.004),
        (Control::ReflectionStrength, 0.0), (Control::BackgroundBlur, 0.0),
        (Control::Opacity, 0.0), (Control::Exposure, 0.0),
        (Control::AntiAlias, 1.0), (Control::AaStrength, 1.0), (Control::Sharpen, 6.0),
    ] { edit(&mut r, key, value); }
    let target = |id| crate::appearance::UI_TARGETS.iter().position(|&(key, _)| key == id).unwrap() as f32;
    let coat = |r: &mut Renderer, id, rgb: [f32; 3], opacity| {
        edit(r, Control::Target, target(id));
        for (key, v) in [Control::GlassRed, Control::GlassGreen, Control::GlassBlue].into_iter().zip(rgb) {
            edit(r, key, v);
        }
        edit(r, Control::Opacity, opacity);
    };
    assert!(r.update_media_background(1, 1, W, H, &media(|_, _| [180, 180, 180, 255])).unwrap());
    let probes = [(W, H), (W/2, H/2), (W*2, H*2)].map(|(w,h)| Probe::with_target(&r,w,h));
    let viewport = [W as f32, H as f32];
    let surface = |x, y, width, height| GlassSurface {
        x, y, width, height, viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0,
    };
    let red = [1.0, 0.0, 0.0];
    let blue = [0.0, 0.0, 1.0];
    let mut previous = None;
    for phase in [0.49_f32, 0.51] {
        let seam = 63.0 + phase;
        let rail = surface(0.0, 0.0, seam, H as f32);
        let bar = surface(seam, 0.0, W as f32-seam, 45.0);
        r.set_glass_panels(Some(rail), Some(bar)).unwrap();
        coat(&mut r, 3002, red, 0.0);
        coat(&mut r, 3003, blue, 0.0);
        let bare = probes.each_ref().map(|p| p.draw(&mut r, "bare joined coating reference"));
        assert_eq!(bare[0].guide[idx(63,25)][3], if phase < 0.5 { 3003.0 } else { 3002.0 });
        assert!((-1.0-bare[0].hdr[idx(63,25)][3]-phase).abs() < 0.001);
        for (rail_op, bar_op) in [(1.0_f32, 1.0_f32), (0.0, 0.75), (0.65, 0.0)] {
            coat(&mut r, 3002, red, rail_op);
            coat(&mut r, 3003, blue, bar_op);
            for (i, p) in probes.iter().enumerate() {
                let frame = p.draw(&mut r, "distinct joined coats");
                assert_eq!(r.last_optical_passes, [false; 3], "coat edit invalidated cached optics");
                assert!(frame.hdr == bare[i].hdr && frame.reflected == bare[i].reflected && frame.guide == bare[i].guide);
                let w = p.target.width();
                let y = [25, 12, 50][i];
                let seam_column = [63, 31, 127][i];
                for x in seam_column-2..=seam_column+2 {
                    // Bilinear optics center mapping, with full weights on
                    // the pure texels and geometric strip width at col 63.
                    let px = (x as f32+0.5)*W as f32/w as f32-0.5;
                    let coverage = |q: f32| (seam-q).clamp(0.0,1.0);
                    let rail = coverage(px.floor())*(1.0-px.fract())+coverage(px.ceil())*px.fract();
                    let a = rail*rail_op.powi(2);
                    let b = (1.0-rail)*bar_op.powi(2);
                    let t = linear_pixel(&bare[i],w,x,y);
                    let expected = std::array::from_fn(|c| t[c]*(1.0-a-b)+0.08*(red[c]*a+blue[c]*b));
                    close_rgb(linear_pixel(&frame,w,x,y), expected, 0.005, "mapped seam coverage");
                    assert_eq!(frame.rgba[((y*w+x)*4+3) as usize], 255);
                }
                if i == 0 && rail_op == 1.0 && bar_op == 1.0 {
                    let rgb = linear_pixel(&frame,w,63,25);
                    eprintln!("LENS joined coating seam phase={phase} opaque={rgb:?}");
                    if let Some(old) = previous { close_rgb(rgb,old,0.004,"center owner flip"); }
                    previous = Some(rgb);
                }
            }
        }
        coat(&mut r, 3002, red, 1.0);
        coat(&mut r, 3003, blue, 1.0);
        let off = probes[0].draw(&mut r, "opaque seam without trapezoid");
        let light = UiLight { id: 42, center: [63.5, 25.5], viewport, color: [0.0, 1.0, 0.0], power: 0.25,
            shape: UiLightShape::Trapezoid { top_width: 12.0, bottom_width: 20.0, height: 12.0 } };
        r.set_ui_lights(&[light]).unwrap();
        let lit = probes[0].draw(&mut r, "opaque seam with real trapezoid core");
        assert_eq!(off.hdr, lit.hdr);
        for x in 62..=64 {
            for (y, green) in [(18,0.0), (19,0.125), (20,0.25), (25,0.25), (30,0.25), (31,0.125), (32,0.0)] {
                let mut expected = linear_pixel(&off,W,x,y);
                expected[1] += green;
                close_rgb(linear_pixel(&lit,W,x,y),expected,0.005,"sharp seam core");
            }
        }
        r.set_ui_lights(&[]).unwrap();

        if phase > 0.5 {
            let forced = probes[0].draw_with(&mut r, "forced colors over joined seam", 1.0, true);
            assert!(forced.rgba.chunks_exact(4).all(|pixel| pixel == [0, 0, 0, 255]));
            edit(&mut r, Control::Target, 0.0);
            edit(&mut r, Control::AntiAlias, 0.0);
            let hard = probes[0].draw(&mut r, "geometry-based seam with display AA off");
            close_rgb(linear_pixel(&hard,W,63,25), linear_pixel(&off,W,63,25), 0.001,
                "seam coverage independent of display AA");
            edit(&mut r, Control::AntiAlias, 1.0);

            coat(&mut r,3001,[0.0,1.0,0.0],1.0);
            // The attachment misses the center but takes the right strip.
            let partial = surface(63.67,15.5,20.0,20.0);
            r.set_ui_materials(UiMaterialSnapshot { glass: Some(partial), emission: None }).unwrap();
            let blocked = probes[0].draw(&mut r, "attachment over a seam strip only");
            assert_eq!(blocked.guide[idx(63,25)][3], 3002.0);
            assert_eq!(blocked.hdr[idx(63,25)][3], -3.0);

            let attachment = surface(53.5,15.5,20.0,20.0);
            r.set_ui_materials(UiMaterialSnapshot { glass: Some(attachment), emission: None }).unwrap();
            for (i, p) in probes.iter().enumerate() {
                let covered = p.draw(&mut r,"attachment occludes joined coats");
                assert_eq!(covered.guide[idx(63,25)][3],3001.0);
                close_rgb(linear_pixel(&covered,p.target.width(),[63,31,127][i],[25,12,50][i]),
                    [0.0,0.08,0.0],0.003,"external coat owns the seam");
            }
            edit(&mut r,Control::Glass,0.0);
            let disabled = probes[0].draw(&mut r,"registered but disabled attachment");
            assert!(disabled.bytes == off.bytes);
            edit(&mut r,Control::Target,target(3002));
            edit(&mut r,Control::Glass,0.0);
            let disabled = probes[0].draw(&mut r,"registered but disabled sidebar");
            r.set_glass_panels(None,Some(bar)).unwrap();
            let standalone = probes[0].draw(&mut r,"unjoined topbar");
            assert!(disabled.bytes == standalone.bytes && standalone.hdr.iter().all(|px| px[3] >= 0.0));
        }
    }
    finish_hardware_fixture(&r, &errors);
}
