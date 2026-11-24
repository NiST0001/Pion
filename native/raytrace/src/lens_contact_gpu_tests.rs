// Included by lens_seam_gpu_tests.rs; uses production optics and measured layout.
#[test]
#[ignore = "explicit headless readback on a hardware Vulkan GPU"]
fn struck_rail_neighbors_return_finite_wall() {
    const W: u32 = 1714;
    const H: u32 = 1382;
    let (adapter, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(W, H).unwrap();
    r.set_ui_lights(&[]).unwrap();
    let surface = |x, y, width, height, corner_radius| GlassSurface {
        x, y, width, height, viewport_width: W as f32, viewport_height: H as f32, corner_radius,
    };
    let seam = 117.0 + 1.0 / 3.0;
    let rail = surface(0.0, 0.0, seam, H as f32, 0.0);
    let bar = surface(seam, 0.0, W as f32 - seam, 91.0, 0.0);
    let input = surface(seam + 24.0, 1256.0, W as f32 - seam - 48.0, 102.0, 51.0);
    let attach = surface(seam + 48.0, 1278.5, 57.0, 57.0, 28.5);
    let target = |id| crate::appearance::UI_TARGETS.iter().position(|&(key, _)| key == id).unwrap() as f32;
    for (key, value) in [(Control::Glass, 1.0), (Control::EdgeWidth, 0.005),
        (Control::ReflectionStrength, 0.0), (Control::ReflectionRoughness, 0.1),
        (Control::Opacity, 0.0), (Control::BackgroundBlur, 0.0),
        (Control::AntiAlias, 0.0), (Control::Sharpen, 0.0), (Control::Exposure, 0.0)] {
        edit(&mut r, key, value);
    }
    edit(&mut r, Control::Target, target(3002));
    edit(&mut r, Control::ReflectionStrength, 1.0);
    let set_opacity = |r: &mut Renderer, opacity| {
        for id in [3000, 3003] {
            edit(r, Control::Target, target(id));
            edit(r, Control::Opacity, opacity);
        }
    };
    r.set_glass_panels(Some(rail), Some(bar)).unwrap();
    r.set_glass_surface(input).unwrap();
    r.set_composer_visible(true);
    r.set_ui_materials(UiMaterialSnapshot { glass: Some(attach), emission: None }).unwrap();
    let probe = Probe::new(&r);
    let points = [(115,30),(116,30),(117,30),(118,30),(119,30),(116,89),(116,90),(116,91),
        (116,1255),(116,1256),(116,1257),(116,1283),(116,1307),(117,1307),
        (116,1357),(116,1358),(116,1381),(0,30)];
    let draw = |r: &mut Renderer, name| {
        let frame = probe.draw(r, name);
        let result = points.map(|(x,y)| {
            let i = (y * W + x) as usize;
            (frame.reflected[i], frame.guide[i], frame.hdr[i])
        });
        eprintln!("CONTACT {name} {:?}", result.map(|v| v.0));
        result
    };
    eprintln!("CONTACT adapter={}", adapter.get_info().name);
    let mut sequence = 0;
    let mut supply = |r: &mut Renderer, image: &[u8], width, height| {
        sequence += 1;
        assert!(r.update_media_background(1, sequence, width, height, image).unwrap());
    };
    let wallpaper = reference_rgba("PION_CONTACT_RGBA");
    if let Some(decoded) = &wallpaper {
        supply(&mut r, decoded, 2880, 2880);
        let wall = draw(&mut r, "same measured wallpaper/layout");
        set_opacity(&mut r, 1.0);
        supply(&mut r, decoded, 2880, 2880);
        let occluded = draw(&mut r, "same wallpaper with opaque neighbor coats");
        let luma = |rgb: [f32;4]| rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
        eprintln!("CONTACT wall x116 y1255→1256 clear {:.8}→{:.8}, opaque {:.8}→{:.8}",
            luma(wall[8].0), luma(wall[9].0), luma(occluded[8].0), luma(occluded[9].0));
        set_opacity(&mut r, 0.0);
    }
    // The texture extent is fixed for a media source. Match the explicit
    // wallpaper's extent when it is supplied; derive bands in cover space.
    let dim = if wallpaper.is_some() { 2880 } else { W };
    let marker = media_at(dim, if dim == W { H } else { dim }, |x,_| {
        let wall_x = x as f32 * W as f32 / dim as f32;
        if wall_x < 110.0 { [0, 255, 0, 255] } else if wall_x < 450.0 { [255, 0, 0, 255] }
        else { [0, 0, 255, 255] }
    });
    let marker_h = if dim == W { H } else { dim };
    supply(&mut r, &marker, dim, marker_h);
    let clear = draw(&mut r, "signed colored markers, clear neighbors");
    set_opacity(&mut r, 1.0);
    // A new media revision ensures this fixture tests the shader, independent
    // of the host's optical invalidation policy for coating edits.
    supply(&mut r, &marker, dim, marker_h);
    let opaque = draw(&mut r, "signed colored markers, opaque neighbors");
    set_opacity(&mut r, 0.0);
    r.set_glass_surface(GlassSurface { y: input.y + 0.375, ..input }).unwrap();
    let moved = draw(&mut r, "composer moved by a fractional pixel");
    r.set_composer_visible(false);
    let disabled = draw(&mut r, "composer disabled");
    r.set_glass_panels(Some(rail), None).unwrap();
    let bare = draw(&mut r, "without either neighbor");
    r.set_glass_panels(Some(rail), Some(bar)).unwrap();
    r.set_glass_surface(GlassSurface { x: W as f32 + 24.0, ..input }).unwrap();
    r.set_composer_visible(true);
    let absent = draw(&mut r, "composer beyond the finite wall");
    let rgb = |sample: ([f32;4], [f32;4], [f32;4])| -> [f32;3] { sample.0[..3].try_into().unwrap() };
    let zero = [0.0; 3];
    assert_eq!(clear[1].1[3], 3002.0);
    assert_eq!(clear[2].1[3], 3003.0, "the pixel center is on the cut bar");
    assert_eq!(clear[2].1[..2], [0.0; 2], "bar left bevel stays absent");
    assert_eq!(clear[2].2[3], opaque[2].2[3], "unchanged fractional coat ownership");
    assert!(clear[2].0[0] > 0.01, "finite rail footprint returns color even where the center owns the bar");
    assert!(clear[1].0[0] > 0.01, "upper rail bevel has an actual wall return");
    for i in [0,3,4,17] { assert_eq!(rgb(clear[i]), zero, "no stripe/halo/miss at {:?}", points[i]); }
    for i in [1,2,9,10,11,12] { assert_eq!(rgb(opaque[i]), zero, "opaque neighbor at {:?}", points[i]); }
    assert!(clear[9].0[0] > 0.01, "lower contact returns the finite red wall region");
    assert_eq!(rgb(clear[12]), zero, "a full-depth side strike with no finite return remains dark");
    assert!(moved[9].0[0] > clear[9].0[0] && moved[9].0[0] < disabled[9].0[0], "partial composer coverage");
    assert_eq!(clear[1].0, disabled[1].0);
    assert_eq!(disabled, absent, "disabled composer matches a real spatial miss with the join still lifted");
    assert!(clear[13].0[1] > 0.1 && opaque[13].0[1] < 0.003 && bare[13].0[1] < 0.003,
        "a real side strike returns the negative-X green marker; no unoccluded wallpaper substitution");
    assert!(clear[2].0[2] < 0.003 && clear[1].0[2] > 0.1, "actual transmitted marker changes across rail bevel depth");
    finish_hardware_fixture(&r, &errors);
}
