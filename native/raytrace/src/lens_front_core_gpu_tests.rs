// Finite direct-light/pane shared-footprint AA, independent of Screen optics.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn mounted_oneiron_tab_keeps_orange_surface_over_black_and_white() {
    use super::{lens_hardware_fixture_with_options, RenderOptions};
    use crate::glass_surface::ChatGlassSurface;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: false, ui_lights: true, ..Default::default() });
    let viewport = [W as f32,H as f32];
    let bounds = |x,y,width,height| GlassSurface { x,y,width,height,corner_radius: 0.,
        viewport_width: viewport[0],viewport_height: viewport[1] };
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_surface(bounds(8.,40.,112.,20.)).unwrap();
    r.set_glass_panels(None,Some(bounds(8.,0.,112.,24.))).unwrap();
    for (control,value) in [(Control::Glass,1.),(Control::GlassBrightness,1.),
        (Control::Opacity,0.7),(Control::BackgroundBlur,0.),(Control::ReflectionStrength,0.),
        (Control::Exposure,0.),(Control::AntiAlias,1.),(Control::Sharpen,2.)] { edit(&mut r,control,value); }
    let tab = UiLight::graded_segment(9044,[32.,23.],[80.,23.],viewport,
        [1.,0.23,0.025],2.,[2.;2]).unwrap().upward();
    let mut endpoints = Vec::new();
    let mut frame = 0;
    for single in [true,false] {
        let _single = single.then(super::super::layered::SingleApproximation::enter);
        // The overlapping popup engages the real multilayer/direct interval
        // path, while leaving the sampled center of the source unobstructed.
        r.set_oneiron_layout_glass(&[],&[(ChatGlassSurface {
            surface: bounds(100.,4.,16.,28.),clip: [0.,0.,viewport[0],viewport[1]],
        },0.62)],&[]).unwrap();
        let probe = Probe::new(&r);
        for background in [0,255] {
            frame += 1;
            r.update_media_background(733,frame,W,H,
                &media(|_,_| [background,background,background,255])).unwrap();
            r.set_ui_lights(&[]).unwrap();
            let off = probe.draw(&mut r,"mounted tab: background endpoint");
            r.set_ui_lights(&[tab]).unwrap();
            let on = probe.draw(&mut r,"mounted tab: opaque orange endpoint");
            // Find the actual mounted lip instead of duplicating mount math.
            let y = (8..26).max_by_key(|&y| {
                let c = linear_pixel(&on,W,56,y);
                ((c[0]-c[2])*10000.) as i32
            }).unwrap();
            let color = linear_pixel(&on,W,56,y);
            assert!(color[0] > 0.9 && color[1] < 0.30 && color[2] < 0.08,
                "single={single} background={background} y={y}: {color:?}");
            endpoints.push(color);
            let mut zero = tab; zero.power = 0.;
            r.set_ui_lights(&[zero]).unwrap();
            let zero = probe.draw(&mut r,"mounted tab: exact zero bypass");
            assert_eq!(zero.rgba,off.rgba);
            let mut faint = tab; faint.power *= 0.125;
            r.set_ui_lights(&[faint]).unwrap();
            let faint = probe.draw(&mut r,"mounted tab: continuous power fade");
            let a = linear_pixel(&off,W,56,y);
            let b = linear_pixel(&faint,W,56,y);
            for channel in 0..3 {
                assert!(b[channel] >= a[channel].min(color[channel])-0.012 &&
                    b[channel] <= a[channel].max(color[channel])+0.012);
            }
        }
        let detached = UiLight::graded_segment(9045,[32.,32.],[80.,32.],viewport,
            [1.,0.23,0.025],2.,[2.;2]).unwrap();
        r.set_ui_lights(&[detached]).unwrap();
        let detached_plain = probe.draw(&mut r,"unmounted ordinary segment");
        r.set_ui_lights(&[detached.upward()]).unwrap();
        let detached_up = probe.draw(&mut r,"unmounted upward segment keeps additive endpoint");
        assert_eq!(detached_plain.rgba,detached_up.rgba);
    }
    for channel in 0..3 { assert!((endpoints[0][channel]-endpoints[1][channel]).abs() < 0.012,
        "single black/white surface endpoints: {endpoints:?}"); }
    // Layered final AA still filters its already composited HDR endpoint.
    // Both routes retain the authored RGB ratio through that existing filter.
    for color in &endpoints {
        assert!((color[1]/color[0]-0.23).abs() < 0.01);
        assert!((color[2]/color[0]-0.025).abs() < 0.01);
    }
    finish_hardware_fixture(&r,&errors);
}

#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn single_approximation_menu_masks_shared_footprint_without_transmission() {
    // Historical nearest-face baseline only. Current transparent multilayer
    // transmission is checked by layered_screen_direct_lamp_is_composed_once_and_transmitted_by_popup.
    let _single = super::super::layered::SingleApproximation::enter();
    use super::{lens_hardware_fixture_with_options, RenderOptions};
    use crate::glass_surface::ChatGlassSurface;

    const TW: u32 = 160;
    const TH: u32 = 80;
    let (_, mut r, errors) = lens_hardware_fixture_with_options(FORMAT, RenderOptions {
        glass_reflections: false, ..RenderOptions::default()
    });
    let viewport = [W as f32, H as f32];
    let bounds = |x, y, width, height, corner_radius| GlassSurface { x, y, width, height,
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius };
    r.set_oneiron_ui(true).unwrap();
    r.set_glass_surface(bounds(20.0, 24.0, 94.0, 30.0, 6.0)).unwrap();
    for (c, v) in [(Control::Glass, 1.0), (Control::GlassBrightness, 1.0), (Control::Opacity, 0.0), (Control::UiBrightness, 1.0),
        (Control::BackgroundBlur, 0.0), (Control::Exposure, 0.0)] { edit(&mut r, c, v); }
    r.update_media_background(345, 1, W, H, &media(|_, _| [32, 32, 32, 255])).unwrap();
    let probe = Probe::with_target(&r, TW, TH);
    let draw = |r: &mut Renderer, label| probe.draw(r, label);
    let rgb = |f: &Frame, x, y| linear_pixel(f, TW, x, y);
    let red = |off: &Frame, on: &Frame, x, y| rgb(on,x,y)[0] - rgb(off,x,y)[0];
    let card = ChatGlassSurface { surface: bounds(25.0, 22.0, 76.0, 34.0, 0.0),
        clip: [0.0, 0.0, viewport[0], viewport[1]] };
    let menu = ChatGlassSurface { surface: bounds(48.0, 16.0, 52.0, 35.0, 16.0),
        clip: [56.4, 0.0, 86.4, viewport[1]] };
    let light = UiLight { id: 1, center: [32.0, 32.4], viewport,
        color: [0.5, 0.2, 0.05], power: 1.0, shape: UiLightShape::Segment { end: [96.0, 32.4], stroke: 3.2 } };
    let corner = UiLight { id: 2, center: [57.2, 16.4], shape: UiLightShape::Disc { radius: 0.8 }, ..light };

    // No transcript source is admitted. The pane owns fully covered pixels;
    // an independent clip cuts through the center of the target pixel.
    r.set_oneiron_layout_glass(&[], &[(menu, 0.62)], &[card]).unwrap();
    let menu_only = draw(&mut r, "menu without light");
    r.set_ui_lights(&[light, corner]).unwrap();
    let behind = draw(&mut r, "card light behind menu");
    assert_eq!(behind.guide[idx(65, 32)][3], 3101.0);
    assert_eq!(rgb(&behind, 80, 40), rgb(&menu_only, 80, 40));
    assert!((red(&menu_only, &behind, 69, 40) - 0.5).abs() < 0.009);
    assert!((red(&menu_only, &behind, 70, 40) - 0.25).abs() < 0.009);
    assert_eq!(rgb(&behind, 71, 40), rgb(&menu_only, 71, 40));
    assert!((red(&menu_only, &behind, 109, 40) - 0.5).abs() < 0.009);
    assert!((red(&menu_only, &behind, 71, 20) - 0.5).abs() < 0.009, "light outside the rounded silhouette");
    assert_eq!(behind.hdr, menu_only.hdr, "direct layer touched transmission");
    no_reflection(&behind, "transmission recipe");
    // The same menu at the last descriptor must still block the lamp. This
    // exercises the highest mask word and the expanded foreground guide range.
    r.set_oneiron_layout_glass(&[], &[(menu, 0.62)], &[card; Renderer::MAX_LAYOUT_GLASS - 1]).unwrap();
    let high_menu = draw(&mut r, "last-word foreground hides the same finite light");
    assert_eq!(high_menu.guide[idx(65, 32)][3], 3355.0);
    assert_eq!(high_menu.rgba, behind.rgba);
    r.set_oneiron_layout_glass(&[], &[(menu, 0.62)], &[card]).unwrap();

    // A subpixel source wholly inside the pane must vanish even when both
    // shapes have only partial coverage of this pixel.
    let tiny = UiLight { center: [56.6, 32.4], shape: UiLightShape::Disc { radius: 0.12 }, ..light };
    r.set_ui_lights(&[tiny]).unwrap();
    let hidden = draw(&mut r, "subpixel source inside half-covered pixel");
    assert_eq!(rgb(&hidden, 70, 40), rgb(&menu_only, 70, 40));

    let [x, y] = [56.4, 32.4];
    let a = 0.56418958_f32 / 1.25;
    let thin = UiLight { center: [x-100.0*a, y-a], color: [1.0, 0.0, 0.0], power: 8.0,
        shape: UiLightShape::Segment { end: [x+100.0*a, y+a], stroke: 0.032*a }, ..light };
    let diag = (5.0-0.0002)*a*std::f32::consts::FRAC_1_SQRT_2;
    let ring = UiLight { center: [x+diag, y-diag], power: 10_000.0,
        shape: UiLightShape::Ring { radius: (4.0-0.00005)*a, stroke: 0.0001*a }, ..thin };
    let clear_ring = UiLight { center: [x-diag, y-diag], ..ring };
    let slant = std::f32::consts::SQRT_2*(1.0-0.00018);
    let tab = UiLight { center: [x+5.0*a, y], shape: UiLightShape::Trapezoid {
        top_width: 2.0*a*(2.0-slant), bottom_width: 2.0*a*(8.0-slant), height: 6.0*a,
    }, ..ring };

    r.set_oneiron_layout_glass(&[], &[], &[card]).unwrap();
    r.set_ui_lights(&[]).unwrap();
    let open_only = draw(&mut r, "open reference without source");
    for (label, source, visible) in [("thin sloped capsule", thin, 0.5), ("thin ring cap", ring, 0.0),
        ("ring cap outside menu", clear_ring, 1.0), ("slanting trapezoid cap", tab, 0.0)] {
        r.set_oneiron_layout_glass(&[], &[], &[card]).unwrap();
        r.set_ui_lights(&[source]).unwrap();
        let open = draw(&mut r, label);
        let whole = red(&open_only, &open, 70, 40);
        assert!(whole > 0.005 && whole < 0.8, "{label}: source must be measurable and unsaturated ({whole})");
        r.set_oneiron_layout_glass(&[], &[(menu, 0.62)], &[card]).unwrap();
        let clipped = draw(&mut r, label);
        let remaining = red(&menu_only, &clipped, 70, 40);
        if visible == 0.0 {
            assert_eq!(remaining, 0.0, "{label}: leaked through foreground");
        } else {
            // Two independently rounded sRGB8 samples bound this small cap.
            let quantization = |frame: &Frame| {
                let value = frame.rgba[(4 * (40 * TW + 70)) as usize] as f32;
                let center = rgb(frame, 70, 40)[0];
                [(value-0.5).max(0.0)/255.0, (value+0.5).min(255.0)/255.0].into_iter()
                    .map(|v| (pion_ui::color::srgb_to_linear(v)-center).abs()).fold(0.0, f32::max)
            };
            let error = quantization(&menu_only) + quantization(&clipped)
                + visible * (quantization(&open_only) + quantization(&open));
            assert!((remaining-whole*visible).abs() <= error + whole*0.01,
                "{label}: expected remaining fraction {visible}, got {remaining}/{whole}, RGB8 bound {error}");
        }
    }

    // Z=.45 sits between the ordinary .495 source and Composer mount .395.
    r.set_oneiron_layout_glass(&[], &[(menu, 0.45)], &[card]).unwrap();
    let mounted = UiLight { shape: UiLightShape::ComposerCorner { end: [96.0, 32.4], stroke: 3.2, clip: None }, ..light };
    r.set_ui_lights(&[mounted]).unwrap();
    let mounted_behind = draw(&mut r, "mounted source behind shallower pane");
    r.set_ui_lights(&[]).unwrap();
    let shallow = draw(&mut r, "shallower pane without lights");
    assert_eq!(rgb(&mounted_behind, 80, 40), rgb(&shallow, 80, 40));
    r.set_ui_lights(&[light]).unwrap();
    let in_front = draw(&mut r, "ordinary source in front of shallower pane");
    assert!((red(&shallow, &in_front, 80, 40) - 0.5).abs() < 0.009);

    r.set_oneiron_layout_glass(&[], &[], &[card]).unwrap();
    let retired = draw(&mut r, "menu retired with card and light still present");
    assert!(rgb(&retired, 80, 40)[0] > 0.49);
    finish_hardware_fixture(&r, &errors);
}
