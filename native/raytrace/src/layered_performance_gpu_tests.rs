// Opt-in renderer-only receipts, sharing the local source fixture above.
// Digest the last frame outside the timed loop. Hash actual texels only;
// fractional-width viewports can leave padding at the end of a row.
fn workspace_pixels(r: &Renderer, texture: &wgpu::Texture) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let row = texture.width() * texture.format().block_copy_size(None).unwrap();
    let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let bytes = readback(r, (stride * texture.height()) as usize, |encoder, dst|
        super::copy_display(encoder, dst, texture, stride));
    let mut hash = DefaultHasher::new();
    for pixels in bytes.chunks_exact(stride as usize) { hash.write(&pixels[..row as usize]); }
    hash.finish()
}

// Keep the canvas, scene time step and replay ink identical when comparing
// effects. The wait is for measurement only, outside the production renderer.
#[test]
#[ignore = "explicit headless Vulkan moving workspace timings"]
fn moving_workspace_cost_receipt() {
    use crate::ui_material::{UiLight, UiLightShape};
    use std::time::Instant;
    let options = RenderOptions { glass_reflections: false, ui_lights: false, ..Default::default() };
    let (adapter, mut r, errors) = lens_hardware_fixture_with_options(FORMAT, options);
    assert!(r.device.features().contains(wgpu::Features::TIMESTAMP_QUERY));
    r.gpu_timings = Some(crate::gpu_timings::GpuTimings::new(&r.device, &r.queue));
    r.set_oneiron_ui(true).unwrap();
    let ink = ink_pipeline(&r, [0.2, 0.08, 0.03]);
    eprintln!("workspace {:?} warmup=10 samples=40 ms p50/p95", adapter.get_info().name);
    for (width, height) in [(1280, 720), (1714, 1382), (2560, 1440), (3440, 1440)] {
        let target = r.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("moving workspace"), size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT,
            view_formats: &[], usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        });
        let view = target.create_view(&Default::default());
        let (w, h) = (width as f32, height as f32);
        let surface = |[x, y, a, b]: [u32; 4]| GlassSurface {
            x: x as f32, y: y as f32, width: a as f32, height: b as f32, corner_radius: 10.,
            viewport_width: w, viewport_height: h,
        };
        let pane = |rect| {
            let s = surface(rect);
            ChatGlassSurface { surface: s, clip: [s.x, s.y, s.x + s.width, s.y + s.height] }
        };
        let bar = [360, 0, width - 360, 91];
        let composer = [400, height - 196, width - 440, 168];
        let cards: Vec<_> = (0..(height - 136) / 52).map(|i| pane([12, 96 + i * 52, 326, 46])).collect();
        let body = [pane([384, 60, width - 420, height - 160])];
        let chips: Vec<_> = (0..6).map(|i| (pane([432 + i * 112, height - 178, 100, 32]), 0.36)).collect();
        let lamps: Vec<_> = (0..12).map(|i| {
            let x = 446. + i as f32 * 56.;
            UiLight { id: 100 + i, center: [x, h - 150.], viewport: [w, h], color: [1., 0.22, 0.03], power: 1.,
                shape: UiLightShape::Segment { end: [x + 24., h - 150.], stroke: 3. } }
        }).collect();
        r.resize(width, height).unwrap();
        r.set_composer_visible(true);
        r.set_glass_surface(surface(composer)).unwrap();
        r.set_glass_panels(None, Some(surface(bar))).unwrap();
        r.set_dawn_procedural_background(619).unwrap();
        for (name, moving, chat, replay, reflection, lights) in [
            ("cached", false, false, false, false, false),
            ("shell", true, false, false, false, false),
            ("layers", true, true, false, false, false),
            ("replay", true, true, true, false, false),
            ("paused-replay", false, true, true, false, false),
            ("reflections", true, true, true, true, false),
            ("lights", true, true, true, false, true),
            ("lit", true, true, true, true, true),
            ("arcane-city", true, true, true, false, false),
        ] {
            if name == "arcane-city" { r.set_landscape_background(crate::landscape::Landscape::Watch).unwrap(); }
            edit(&mut r, Control::GlassReflections, u8::from(reflection) as f32);
            edit(&mut r, Control::UiLights, u8::from(lights) as f32);
            r.set_ui_lights(&lamps).unwrap();
            if chat { r.set_oneiron_layout_glass(&body, &chips, &cards).unwrap(); }
            else { r.set_oneiron_layout_glass(&[], &[], &[]).unwrap(); }
            let mut samples = Vec::new();
            for i in 0..50 {
                if moving { r.set_scene_time(r.source_seconds + 1. / 60.); }
                let start = Instant::now();
                if replay {
                    r.render_into_with_glass_sources(moving, false, &target, &view, Some(composer), Some(bar), None,
                        |encoder, target, band| {
                            let [x, y, w, h] = if band == 1 { composer } else { bar };
                            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                    view: target, resolve_target: None, depth_slice: None,
                                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                                })], ..Default::default()
                            });
                            pass.set_pipeline(&ink);
                            pass.set_scissor_rect(x, y, w, h);
                            pass.draw(0..3, 0..1);
                            Ok(())
                        }).unwrap();
                } else { r.render_into(moving, false, &view).unwrap(); }
                let submit = start.elapsed().as_secs_f64() * 1000.;
                r.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                let wall = start.elapsed().as_secs_f64() * 1000.;
                let timer = r.gpu_timings.as_mut().unwrap();
                timer.poll();
                let intervals = timer.test_take_intervals();
                let [(mask, gpu)] = intervals.as_slice() else { panic!("missing GPU timing for {name}"); };
                // The first frame populates the caches even for a paused backdrop.
                if i < 10 { continue; }
                assert_eq!(mask & 8 != 0, moving, "background pass: {name}");
                assert_eq!(mask & 2 != 0, moving || replay, "optics pass: {name}");
                samples.push([submit, wall, gpu[3], gpu[0], gpu[1], gpu[2], gpu.iter().sum()]);
            }
            let mut row = format!("workspace {width}x{height} {name} layers={}", r.layered_seats().len());
            for (column, label) in ["submit", "wall", "background", "frost", "optics", "resolve", "gpu"].iter().enumerate() {
                samples.sort_by(|a, b| a[column].total_cmp(&b[column]));
                row.push_str(&format!(" {label}={:.3}/{:.3}", samples[19][column], samples[37][column]));
            }
            eprintln!("{row}");
            let pixels = [&target, &r.frame.hdr, &r.frame.guide, &r.frame.reflected].map(|t| workspace_pixels(&r, t));
            eprintln!("pixels {width}x{height} {name} display/hdr/guide/reflected={pixels:x?}");
        }
    }
    finish_hardware_fixture(&r, &errors);
}

// Vary the real Composer and its replay rect, with both body and picker glass.
#[test]
#[ignore = "explicit headless Vulkan drawer cost receipt"]
fn composer_drawer_cost_receipt() {
    use std::{hash::{DefaultHasher, Hasher}, time::Instant};
    let (adapter, mut r, errors) = lens_hardware_fixture_with_options(FORMAT,
        RenderOptions { glass_reflections: true, ui_lights: true, ..Default::default() });
    let (width, height) = (1728, 1382);
    r.resize(width, height).unwrap();
    r.set_oneiron_ui(true).unwrap();
    let surface = |x, y, w, h| GlassSurface { x, y, width:w, height:h, corner_radius:10.,
        viewport_width:width as f32, viewport_height:height as f32 };
    let pane = |s:GlassSurface| ChatGlassSurface { surface:s, clip:[s.x,s.y,s.x+s.width,s.y+s.height] };
    r.set_glass_panels(None,Some(surface(400.,0.,1328.,91.))).unwrap();
    for (c,v) in [(Control::Opacity,0.), (Control::BackgroundBlur,0.3), (Control::BlurQuality,3.),
        (Control::ReflectionStrength,4.), (Control::Sharpen,0.), (Control::GlassBrightness,1.)] { edit(&mut r,c,v); }
    let pixels = media_at(width,height,|x,y|[(30+x%90) as u8,(50+y%90) as u8,100,255]);
    r.set_svg_dot_background(width,height,&pixels,crate::dot_matrix::DotAnimation::Dawn).unwrap();
    let target = r.device.create_texture(&wgpu::TextureDescriptor { label:Some("drawer cost"),
        size:wgpu::Extent3d {width,height,depth_or_array_layers:1}, mip_level_count:1,sample_count:1,
        dimension:wgpu::TextureDimension::D2,format:FORMAT,view_formats:&[],
        usage:wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC });
    let view = target.create_view(&Default::default());
    let ink = ink_pipeline(&r,[0.1,0.03,0.02]);
    let mut times = Vec::new();
    let mut previous = None;
    let mut changed = 0;
    let mut partial = None;
    for cycle in 0..3 {
        for step in (0..=8).chain((1..8).rev()) {
            let start = Instant::now();
            let h = 140 + step*36;
            let y = 1350-h;
            r.set_glass_surface(surface(520.,y as f32,1088.,h as f32)).unwrap();
            let cards:Vec<_> = (0..5).filter_map(|i| {
                let mut card = pane(surface(555.,925.+i as f32*56.,1018.,50.));
                card.clip[1] = card.clip[1].max(y as f32+38.);
                (card.clip[1]<card.clip[3]).then_some((card,0.36))
            }).collect();
            r.set_oneiron_layout_glass_scoped(&[pane(surface(490.,750.,800.,470.))],&cards,&[],&[]).unwrap();
            let lower = [520,y,1088,h];
            let bar = [400,0,1328,91];
            r.render_into_with_glass_sources(false,false,&target,&view,Some(lower),Some(bar),None,
                |encoder, target, band| {
                    let [x,y,w,h] = if band==1 {lower} else {bar};
                    let mut pass=encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments:&[Some(wgpu::RenderPassColorAttachment {view:target,resolve_target:None,depth_slice:None,
                            ops:wgpu::Operations {load:wgpu::LoadOp::Load,store:wgpu::StoreOp::Store}})],..Default::default()});
                    pass.set_pipeline(&ink); pass.set_scissor_rect(x,y,w,h); pass.draw(0..3,0..1); Ok(())
                }).unwrap();
            r.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            if cycle>0 { times.push(start.elapsed().as_secs_f64()*1000.); }
            let crop = &r.frame.transcript.as_ref().unwrap().crop;
            if previous.as_ref()!=Some(crop) { changed+=1; previous=Some(crop.clone()); }
            if cycle==0 && [0,3,8].contains(&step) {
                let pixels = readback(&r,(width*height*4) as usize,|encoder,dst|
                    encoder.copy_texture_to_buffer(target.as_image_copy(),wgpu::TexelCopyBufferInfo {buffer:dst,
                        layout:wgpu::TexelCopyBufferLayout {offset:0,bytes_per_row:Some(width*4),rows_per_image:None}},target.size()));
                let mut hash = DefaultHasher::new();
                hash.write(&pixels);
                if step == 3 {
                    assert_eq!(*partial.get_or_insert(hash.finish()), hash.finish(), "same opening and closing pose");
                }
                eprintln!("drawer step={step} hash={:x}",hash.finish());
            }
        }
    }
    assert!(changed <= 13, "reallocated {changed} crops for 48 drawer frames");
    times.sort_by(f64::total_cmp);
    eprintln!("drawer {:?} crops={changed} median={:.3}ms p90={:.3}ms",adapter.get_info().name,times[16],times[28]);
    finish_hardware_fixture(&r,&errors);
}

#[test]
#[ignore = "explicit bounded offline hardware layered cost receipt"]
fn layered_renderer_cost_receipt() {
    use std::time::Instant;
    for (width,height) in [(1280,720),(1714,1382)] {
        let (adapter,mut r,errors)=lens_hardware_fixture_with_options(FORMAT,
            RenderOptions {glass_reflections:true,ui_lights:true,..Default::default()});
        r.resize(width,height).unwrap();
        r.set_oneiron_ui(true).unwrap();
        r.set_glass_panels(None,None).unwrap();
        let surface=|x,y,w,h| GlassSurface {x,y,width:w,height:h,corner_radius:20.,viewport_width:width as f32,viewport_height:height as f32};
        let w=width as f32; let h=height as f32;
        let composer=surface(w*0.2,h*0.64,w*0.72,h*0.32);
        r.set_glass_surface(composer).unwrap();
        let pane=|s:GlassSurface| ChatGlassSurface {surface:s,clip:[s.x,s.y,s.x+s.width,s.y+s.height]};
        let base=pane(surface(w*0.15,h*0.15,w*0.8,h*0.8));
        let history=pane(surface(w*0.2,h*0.3,w*0.72,h*0.6));
        let popup=pane(surface(w*0.55,h*0.55,w*0.25,h*0.25));
        r.set_oneiron_layout_glass_scoped(&[base],&[(popup,0.62)],&[],&[(history,0.36)]).unwrap();
        for (c,v) in [(Control::Opacity,0.35),(Control::BackgroundBlur,0.5),(Control::ReflectionStrength,0.4),
            (Control::AntiAlias,1.),(Control::Sharpen,2.),(Control::GlassBrightness,1.)] {edit(&mut r,c,v);}
        r.set_ui_lights(&[crate::ui_material::UiLight {id:91,center:[w*0.2,h*0.65],viewport:[w,h],
            color:[1.,0.22,0.03],power:1.,shape:crate::ui_material::UiLightShape::Segment {end:[w*0.3,h*0.65],stroke:3.}}]).unwrap();
        let pixels=media_at(width,height,|x,y|[(30+x%90) as u8,(50+y%90) as u8,100,255]);
        r.set_svg_dot_background(width,height,&pixels,crate::dot_matrix::DotAnimation::Dawn).unwrap();
        let target=r.device.create_texture(&wgpu::TextureDescriptor {label:Some("bounded cost target"),
            size:wgpu::Extent3d {width,height,depth_or_array_layers:1},mip_level_count:1,sample_count:1,
            dimension:wgpu::TextureDimension::D2,format:FORMAT,view_formats:&[],usage:wgpu::TextureUsages::RENDER_ATTACHMENT});
        let view=target.create_view(&Default::default());
        let rect=|s:GlassSurface| [s.x as u32,s.y as u32,s.width as u32,s.height as u32];
        let lower=rect(composer); let upper=rect(popup.surface);
        let owner=r.foreground_transcript_owner(2).unwrap();
        let inks=[ink_pipeline(&r,[0.1,0.03,0.02]),ink_pipeline(&r,[0.03,0.1,0.02])];
        let timestamps=r.device.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        if timestamps {r.gpu_timings=Some(crate::gpu_timings::GpuTimings::new(&r.device,&r.queue));}
        eprintln!("COST adapter={:?} size={width}x{height} timestamps={timestamps} warmup=2 samples=6",adapter.get_info());
        for single in [true,false] {
            let _single=single.then(super::super::super::layered::SingleApproximation::enter);
            r.frame.lens_valid=false;
            for dirty in [false,true] {
                let mut wall=Vec::new(); let mut gpu=Vec::new(); let mut lens=Vec::new(); let mut masks=Vec::new();
                for sample in 0..8 {
                    if let Some(t)=&mut r.gpu_timings { t.test_take_intervals(); }
                    let start=Instant::now();
                    if dirty {
                        assert!(r.admits_glass_sources(Some(lower),None,Some((upper,owner))));
                        r.render_into_with_glass_sources(false,false,&target,&view,
                            Some(lower),None,Some((upper,owner)),|encoder,target,band| {
                            let (scissor,pipeline)=if band==1 {(lower,&inks[0])} else {(upper,&inks[1])};
                            let mut p=encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                                color_attachments:&[Some(wgpu::RenderPassColorAttachment {view:target,resolve_target:None,depth_slice:None,
                                    ops:wgpu::Operations {load:wgpu::LoadOp::Load,store:wgpu::StoreOp::Store}})],..Default::default()});
                            p.set_pipeline(pipeline); p.set_scissor_rect(scissor[0],scissor[1],scissor[2],scissor[3]);p.draw(0..3,0..1);Ok(())
                        }).unwrap();
                    } else {r.render_into(false,false,&view).unwrap();}
                    r.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                    let elapsed=start.elapsed().as_secs_f64()*1000.;
                    if let Some(t)=&mut r.gpu_timings {
                        t.poll();
                        let samples=t.test_take_intervals();
                        assert_eq!(samples.len(),1,"one completed query sample per accepted frame");
                        if sample>=2 {for (mask,values) in samples {masks.push(mask);gpu.push(values.iter().sum::<f64>());lens.push(values[1]);}}
                    }
                    if sample>=2 {wall.push(elapsed); if !dirty {assert!(!r.last_optical_passes[2]);}}
                }
                let stats=|v:&[f64]| {let mut v=v.to_vec();v.sort_by(f64::total_cmp);if v.is_empty(){return (0.,0.,0.);} (v.iter().sum::<f64>()/v.len() as f64,v[v.len()/2],v[v.len()-1])};
                eprintln!("COST size={width}x{height} old_nearest_approximation={single} source_dirty={dirty} wall_cpu_plus_gpu_mean_median_max_ms={:?} gpu_recorded_intervals_sum_mean_median_max_ms={:?} lens_graph_mean_median_max_ms={:?} masks={masks:?} static_mode=wallpaper_only_no_replay_cache",stats(&wall),stats(&gpu),stats(&lens));
            }
        }
        finish_hardware_fixture(&r,&errors);
    }
}

#[test]
#[ignore = "explicit hardware multilayer reflection composite witness"]
fn layered_reflection_uses_composite_same_frame_baseline() {
    let (_,mut r,errors)=lens_hardware_fixture_with_options(FORMAT,
        RenderOptions {glass_reflections:true,ui_lights:true,..Default::default()});
    setup(&mut r);
    let pane=ChatGlassSurface {surface:slab(20.,30.,90.,55.),clip:[20.,30.,110.,85.]};
    r.set_oneiron_layout_glass(&[pane],&[(pane,0.36),(pane,0.62)],&[]).unwrap();
    r.set_ui_lights(&[crate::ui_material::UiLight {id:88,center:[60.,45.],viewport:[W as f32,H as f32],
        color:[0.2,0.06,0.01],power:1.,shape:crate::ui_material::UiLightShape::Segment {end:[85.,45.],stroke:3.}}]).unwrap();
    edit(&mut r,Control::Opacity,0.35);
    let probe=Probe::new(&r);
    let baseline=probe.draw(&mut r,"same lamps, zero reflected response");
    edit(&mut r,Control::ReflectionStrength,0.4);
    let low=probe.draw(&mut r,"composited default reflection");
    edit(&mut r,Control::ReflectionStrength,4.);
    let high=probe.draw(&mut r,"composited reflection headroom");
    assert!(high.reflected.iter().all(|p|p[..3]==[0.;3]),"layered reflection has already been folded into HDR");
    let peak=low.hdr.iter().zip(&baseline.hdr).enumerate().map(|(i,(a,b))|(i,a[0]-b[0]))
        .max_by(|a,b|a.1.total_cmp(&b.1)).unwrap();
    assert!(peak.1>0.001,"composited reflection witness missing: {peak:?}");
    assert!(high.hdr[peak.0][0]-baseline.hdr[peak.0][0]>peak.1*5.,"reflection strength lost headroom");
    edit(&mut r,Control::ReflectionStrength,0.);
    let off=probe.draw(&mut r,"same-frame exact reflection bypass restored");
    assert_eq!(off.bytes,baseline.bytes);
    finish_hardware_fixture(&r,&errors);
}
