// SPDX-License-Identifier: MIT
// Include from renderer::tests::lens_preview for the production readback helpers.

// Cartesian receiver footprint and numerical emitter quadrature, with the
// BRDF evaluated in directions. Independent of the shader's projected shape
// integrals, its choice of representative light point and its lobe solve.
fn finite_lamp_rough_reference(g: RearGeometry, pixel: [u32; 2], source: &[[f64; 3]], roughness: f64) -> f64 {
    let alpha2 = roughness.powi(4);
    let smith = |c: f64| 2.0*c / (c + (alpha2 + (1.0-alpha2)*c*c).sqrt());
    let mut out = 0.0;
    for j in 0..4 {
        for i in 0..16 {
            let p = [pixel[0] as f64 + (i as f64+0.5)/16.0 - 0.5,
                pixel[1] as f64 + (j as f64+0.5)/4.0 - 0.5];
            let a = std::array::from_fn::<_, 2, _>(|k| p[k]-g.center[k]);
            let q = g.q(a.map(f64::abs));
            let d = g.distance(q);
            if d > 0.0 { continue; }
            let t = (1.0+d/g.edge).max(0.0);
            let lift = (1.0-t.powi(4)).powf(0.25);
            let mut normal = [0.0, 0.0, lift.powi(3)];
            let qpos = q.map(|v| v.max(0.0));
            let len = qpos[0].hypot(qpos[1]);
            for k in 0..2 {
                let side = if qpos[k] > 0.0 { qpos[k]/len } else if len == 0.0 && q[k] >= q[1-k] { 1.0 } else { 0.0 };
                normal[k] = t.powi(3)*side*a[k].signum()/g.scale[k];
            }
            let l = normal[0].hypot(normal[1]).hypot(normal[2]);
            let n = normal.map(|v| v/l);
            let nv = n[2];
            if !(nv > 0.0) { continue; }
            let dz = (0.495-g.top)*1382.0 + (1.0-lift)*g.edge;
            for &[sx, sy, area] in source {
                let delta = [sx-p[0]-0.5, sy-p[1]-0.5, dz];
                let distance = delta[0].hypot(delta[1]).hypot(dz);
                let wi = delta.map(|v| v/distance);
                let ni = n[0]*wi[0]+n[1]*wi[1]+nv*wi[2];
                if !(ni > 0.0) { continue; }
                let hlen = (2.0+2.0*wi[2]).sqrt();
                let nh = (ni+nv)/hlen;
                let fresnel = 0.04+0.96*(1.0-0.5*hlen).powi(5);
                let ggx = alpha2 / (std::f64::consts::PI * (1.0-nh*nh*(1.0-alpha2)).powi(2));
                out += (fresnel/0.04) * ggx * smith(nv)*smith(ni)/(4.0*nv) * dz*area/distance.powi(3);
            }
        }
    }
    out/64.0
}

#[test]
#[ignore = "explicit hardware Vulkan site-scale finite-source readback"]
fn site_scale_single_finite_lamp_lobe() {
    const X: u32 = 1714;
    const Y: u32 = 1382;
    let viewport = [X as f32, Y as f32];
    let (_, mut r, errors) = lens_hardware_fixture(FORMAT);
    r.resize(X,Y).unwrap();
    rear_controls(&mut r,0.054);
    r.set_composer_visible(false);
    let surface = |x, width, height| GlassSurface { x, y: 0.0, width, height,
        viewport_width: viewport[0], viewport_height: viewport[1], corner_radius: 0.0 };
    let rail = surface(0.0,117.333336,Y as f32);
    let bar = surface(rail.width,X as f32-rail.width,91.0);
    let probe = Probe::new(&r);
    assert!(r.update_media_background(1,1,1,1,&[0,0,0,255]).unwrap());
    r.set_glass_panels(Some(rail),Some(bar)).unwrap();
    let g = rear_geometry(&r,X,Y);
    let bar_g = g.into_iter().find(|g| (g.half[1]-45.5).abs() < 0.01).unwrap();
    let at = |x: u32,y: u32| (y*X+x) as usize;
    let tab = UiLight { id: 9000, center: [171.33334,83.0], viewport, color: [0.0,0.0,1.0], power: 2.7,
        shape: UiLightShape::Trapezoid { top_width: 48.0, bottom_width: 80.0, height: 12.0 } };
    let make_ring = |id, y, radius, stroke, power| UiLight { id, center: [58.666668,y], viewport,
        color: [0.0,1.0,0.0], power, shape: UiLightShape::Ring { radius, stroke } };
    let bot = make_ring(100,90.0,23.125,1.75,1.0);
    let footer = make_ring(400,1307.0,8.0,1.0,1.6);
    let segment = UiLight { id: 200, center: [58.666668,132.0], viewport, color: [0.0,1.0,0.0], power: 1.0,
        shape: UiLightShape::Segment { end: [58.666668,270.0], stroke: 0.6 } };
    r.set_ui_lights(&[tab]).unwrap();
    edit(&mut r,Control::ReflectionStrength,0.0);
    let core = probe.draw(&mut r,"direct tall trapezoid");
    for y in 78..89 { assert!(core.rgba[4*at(171,y)+2] > 200); }
    assert_eq!(core.rgba[4*at(171,75)+2],0);
    drop(core);
    edit(&mut r,Control::ReflectionStrength,1.0);
    let source: Vec<_> = (0..48).flat_map(|j| (0..192).map(move |i| {
        let t = (j as f64+0.5)/48.0;
        let width = 48.0+32.0*t;
        [f64::from(tab.center[0])+width*((i as f64+0.5)/192.0-0.5),77.0+12.0*t,
            f64::from(tab.power)*12.0*width/(48.0*192.0)]
    })).collect();
    let reference: Vec<_> = (51..92).map(|y| finite_lamp_rough_reference(bar_g,[171,y],&source,0.05)).collect();
    for rough in [0.0,0.05] {
        edit(&mut r,Control::ReflectionRoughness,rough);
        let frame = probe.draw(&mut r,"finite trapezoid reflected in joined bar");
        let read = |x,y| frame.reflected[at(x,y)][2];
        let actual: Vec<_> = (51..92).map(|y| read(171,y)).collect();
        let peak = actual.iter().enumerate().max_by(|a,b| a.1.total_cmp(b.1)).unwrap().0;
        let expected = reference.iter().enumerate().max_by(|a,b| a.1.total_cmp(b.1)).unwrap().0;
        eprintln!("LAMP tab rough={rough} peak={} ref={} exterior={:.5} core R={:.5} seam={:?}",51+peak,51+expected,read(171,92),read(171,83),
            (108..125).map(|x| read(x,83)).collect::<Vec<_>>());
        assert_eq!(read(171,92),0.0);
        assert!(peak.abs_diff(expected) <= 1 && actual[peak] > 0.5 && frame.rgba[4*at(171,51+peak as u32)+2] > 140);
        if rough > 0.0 {
            let energy = actual.iter().map(|x| f64::from(*x)).sum::<f64>();
            let target = reference.iter().sum::<f64>();
            eprintln!("LAMP off-core row sum={energy:.6}, directional reference={target:.6}");
            assert!((0.80..1.20).contains(&(energy/target)), "reflected energy {energy} vs {target}");
        }
        // The light is 12 px tall; the off-core peak is real, while the
        // strongest point of its direct core has a different receiver ray.
        assert!(read(171,83) < 0.02*actual[peak]);
    }
    let mut seq = 1;
    for lamp in [bot,segment,footer] {
        // Repeat a moved source with/without a differently colored rear plane.
        let moved = if lamp.id == 400 { lamp } else { UiLight { center: [lamp.center[0],lamp.center[1]+14.0],
            shape: match lamp.shape { UiLightShape::Segment { end, stroke } => UiLightShape::Segment { end: [end[0],end[1]+14.0], stroke }, shape => shape }, ..lamp } };
        let mut previous = None;
        for (source, wall) in [(lamp,false),(moved,false),(moved,true)] {
            seq += 1;
            assert!(r.update_media_background(1,seq,1,1,&[if wall { 128 } else { 0 },0,0,255]).unwrap());
            let clip = [0.0,source.center[1]-18.0,rail.width,1200.0];
            let effective = if source.id == 100 { source.clipped_to(clip).unwrap() } else { source };
            r.set_ui_lights(&[effective]).unwrap();
            let frame = probe.draw(&mut r,"isolated rail source");
            let y = source.center[1].floor() as u32 + if source.id == 200 { 40 } else { 0 };
            let line: Vec<_> = (15..118).map(|x| frame.reflected[at(x,y)][1].to_bits()).collect();
            let sample = |x| frame.reflected[at(x,y)][1];
            let rs = (15..118).filter(|&x| sample(x) > 0.05).collect::<Vec<_>>();
            let core = (15..118).filter(|&x| frame.rgba[4*at(x,y)+1] > 180).collect::<Vec<_>>();
            eprintln!("LAMP id={} y={y} wall={wall} R>0.05={rs:?} resolved>180={core:?}",source.id);
            assert!(!rs.is_empty());
            assert_eq!(frame.reflected[at(118,y.max(92))][1],0.0,"green reflection escaped the receiving glass");
            if wall || source.id == 400 && previous.is_some() { assert_eq!(previous.as_ref(),Some(&line)); }
            previous = Some(line);
        }
    }
    finish_hardware_fixture(&r,&errors);
}
