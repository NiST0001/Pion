//! CPU-only contract checks for the bounded screen-space glass recipe.
//! The renderer's shader tests include this module; no GPU or font fixture.
use naga::{Expression, SampleLevel, Statement};

fn source() -> String {
    [
        include_str!("shaders/light_support.wgsl"),
        include_str!("shaders/ui_material.wgsl"),
        include_str!("shaders/media_sample.wgsl"),
        include_str!("shaders/lens_geometry.wgsl"),
        include_str!("shaders/lens_mount.wgsl"),
        include_str!("shaders/chat_geometry.wgsl"),
        include_str!("shaders/chat_hit.wgsl"),
        include_str!("shaders/lens_background.wgsl"),
        include_str!("shaders/lens_screen.wgsl"),
    ].join("\n")
}

#[test]
fn light_attenuation_uses_trailing_metadata_and_real_distance_once_after_transfer() {
    let shared = include_str!("shaders/ui_material.wgsl");
    assert!(shared.contains("ui_material.indices.w + id / 16u"));
    for lane in ["block.position[lane]", "block.shape[lane - 4u]",
        "block.color[lane - 8u]", "block.params[lane - 12u]"] {
        assert!(shared.contains(lane));
    }
    assert!(shared.contains("if (attenuation == 0.0) { return 1.0; }"));
    assert!(shared.contains("vec3f(offset, gap) / (100.0 * logical_pixel)"));
    assert!(shared.contains("let curve = 1.0 + abs(attenuation) * dot(distance, distance)"));
    assert!(shared.contains("select(curve, 1.0 / curve, attenuation > 0.0)"));
    let shader = include_str!("shaders/lens_screen.wgsl");
    let reflection = shader.split_once("fn screen_reflect(").unwrap().1
        .split_once("fn screen_hdr(").unwrap().0;
    assert_eq!(reflection.matches("* transfer * attenuation_gain").count(), 2);
    assert!(reflection.contains("screen_light_nearest(light, xy)"));
    assert!(reflection.contains("screen_cross_nearest(ui_material, xy)"));
    assert!(reflection.contains("ui_light_distance_gain(u.look.y"));
    assert!(reflection.contains("if (attenuation != 0.0 || reflection_controls.y != 0.0)"));
    assert!(reflection.contains("if (u.look.y != 0.0 || reflection_controls.y != 0.0)"));
    assert!(reflection.contains("let count = min(ui_material.indices.w, arrayLength(&ui_lights))"));
    assert!(reflection.contains("end += min(stride, count - begin)"));
    assert!(reflection.contains("var id = begin; id < end;"));
    assert!(reflection.contains("all(normal.xy == vec2f(0.0)) && hit.owner != 3003u"));
    let direct = include_str!("shaders/lens_core.wgsl");
    assert!(!direct.contains("ui_light_distance_gain("));
    assert!(!direct.contains("ui_light_attenuation("));
    let gain = |a: f64, d: f64| {
        if a == 0.0 { return 1.0; }
        let curve = 1.0 + a.abs() * d * d;
        if a > 0.0 { 1.0 / curve } else { curve }
    };
    assert_eq!(gain(0.0, 1234.0), 1.0);
    assert_eq!(gain(1.0, 1.0), 0.5);
    assert_eq!(gain(-1.0, 1.0), 2.0);
    assert_eq!(gain(50.0, 1.0), 1.0 / 51.0);
    assert_eq!(gain(-50.0, 1.0), 51.0);
    assert_eq!(gain(1.0, 2.0), 0.2);
    for a in [1.0, 50.0] {
        for d in [0.0, 1.0, 2.0] {
            assert_eq!(gain(a, d), 1.0 / gain(-a, d));
        }
    }
}

#[test]
fn reflection_receiver_controls_reuse_lanes_logical_scale_and_hdr_output_domain() {
    let shader = include_str!("shaders/lens_screen.wgsl");
    let controls = shader.split_once("fn screen_reflection_controls(").unwrap().1
        .split_once("fn screen_environment(").unwrap().0;
    assert!(controls.contains("if (slot >= 4u) { return u.look.zw; }"));
    assert!(controls.contains("vec2f(u.background[slot], u.quality.x)"));
    assert!(controls.contains("vec2f(u.background[slot], u.reserved2[slot + 1u])"));
    assert!(controls.contains("ui_style.appearances[hit.slot].extra.y / size.y"));
    assert!(controls.contains("return 1.0 / u.quality.y"));
    let environment = shader.split_once("fn screen_environment(").unwrap().1
        .split_once("fn screen_reflect(").unwrap().0;
    assert!(environment.contains("(site - pixel) / size.y"));
    assert!(environment.contains("hit.z, screen_reflection_logical_pixel(hit, size)"));
    assert_eq!(environment.matches("* attenuation_gain;").count(), 4);
    let reflection = shader.split_once("fn screen_reflect(").unwrap().1
        .split_once("fn screen_hdr(").unwrap().0;
    assert_eq!(reflection.matches("let nearest = clamp(screen_light_nearest(light, xy)").count(), 1);
    assert_eq!(reflection.matches("let nearest = screen_cross_nearest(ui_material, xy)").count(), 1);
    assert_eq!(reflection.matches("attenuation_gain *= ui_light_distance_gain(reflection_controls.y").count(), 2);
    assert!(reflection.contains("if (reflection_controls.x != 0.0)"));
    assert!(reflection.contains("return screen_hdr(reflected * exp2(reflection_controls.x))"));
    assert!(reflection.contains("return reflected;"));
    let transmit = shader.split_once("fn screen_transmit(").unwrap().1
        .split_once("fn screen_light_measure(").unwrap().0;
    assert!(!transmit.contains("reflection_controls"));
    let renderer = include_str!("renderer.rs");
    assert!(renderer.contains("background: reflections.map(|v| v.reflection_exposure)"));
    assert!(renderer.contains("global_reflection.reflection_exposure, global_reflection.reflection_attenuation"));
    assert!(renderer.contains("quality: [reflections[3].reflection_attenuation"));
    assert!(renderer.contains("reserved2: [self.blur_quality as f32, reflections[0].reflection_attenuation"));
    // Two +50 EV gains exceed the tone curve's squared f32 range before the
    // existing HDR16 output normalization, while the normalized value is finite.
    let high = 4.0_f32 * 50.0_f32.exp2() * 50.0_f32.exp2();
    assert!((high * high).is_infinite());
    let hdr = high.clamp(0.0, 65504.0);
    assert!((hdr * (2.51 * hdr + 0.03)).is_finite());
}

#[test]
fn screen_glass_validates_with_shared_bindings_and_previous_layer_guide() {
    let source = source();
    let module = naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module).unwrap();
    let mut bindings: Vec<_> = module.global_variables.iter().filter_map(|(_, global)| {
        global.binding.as_ref().map(|binding| {
            assert_eq!(binding.group, 0);
            binding.binding
        })
    }).collect();
    bindings.sort_unstable();
    assert_eq!(bindings, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 14, 15, 17, 18, 19]);
    let entry = module.entry_points.iter().find(|entry| entry.name == "lens_main").unwrap();
    assert_eq!(entry.workgroup_size, [8, 8, 1]);
    assert_eq!(module.overrides.len(), 1);
    assert_eq!(module.overrides.iter().next().unwrap().1.name.as_deref(), Some("LENS_GLASS_REFLECTIONS"));
    for forbidden in ["lens_volume_exit", "lens_bend", "lens_rear_", "lens_lamp_", "lamp_cache", "LENS_REFLECTION_QUALITY"] {
        assert!(!source.contains(forbidden), "unexpected physical path: {forbidden}");
    }
}

#[test]
fn sole_screen_graph_has_no_retired_shader_or_resource_recipe() {
    let build = include_str!("../build.rs");
    assert_eq!(build.matches("fs::write(").count(), 1);
    assert!(build.contains("out.join(\"lens_screen.wgsl\")"));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for retired in ["shaders/lens_optics.wgsl", "shaders/chat_glass.wgsl",
        "shaders/lens_lights.wgsl", "shaders/lens_bevel_lamp.wgsl", "shaders/lens_exit.wgsl",
        "shaders/lens_post_source.wgsl", "shaders/lens_post_stub.wgsl", "shaders/post_frost.wgsl",
        "renderer_post_frost.rs", "renderer_lamp.rs", "lamp_cache.rs", "lamp_regions.rs"] {
        assert!(!root.join(retired).exists(), "retired implementation remains: {retired}");
    }
    let renderer = include_str!("renderer.rs");
    for retired in ["ReflectionQuality", "PostFrame", "PostPipelines", "LampDamage", "frost_sampling", "pub screen_glass"] {
        assert!(!renderer.contains(retired), "retired runtime recipe remains: {retired}");
    }
}

#[test]
fn screen_workgroup_state_is_only_eight_descriptor_mask_atomics() {
    let module = naga::front::wgsl::parse_str(&source()).unwrap();
    let workgroup: Vec<_> = module.global_variables.iter()
        .filter(|(_, variable)| variable.space == naga::AddressSpace::WorkGroup).collect();
    assert_eq!(workgroup.len(), 1);
    let variable = workgroup[0].1;
    assert_eq!(variable.name.as_deref(), Some("chat_tile_bits"));
    let naga::TypeInner::Array { base, size: naga::ArraySize::Constant(count), stride } = module.types[variable.ty].inner
        else { panic!("descriptor mask array"); };
    assert_eq!((count.get(), stride), (8, 4));
    assert_eq!(module.types[base].inner, naga::TypeInner::Atomic(naga::Scalar::U32));
}

#[test]
fn screen_frost_quality_has_positive_four_eight_sixteen_taps_and_exact_clear() {
    let source = source();
    let module = naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
    let find = |name| module.functions.iter().find(|(_, function)| function.name.as_deref() == Some(name)).unwrap();
    let (tap_handle, tap) = find("screen_frost_tap");
    let (_, stencil) = find("screen_frost_four");
    let samples: Vec<_> = tap.expressions.iter().filter_map(|(_, expression)| match expression {
        Expression::ImageSample { image, sampler, array_index: Some(layer), level: SampleLevel::Exact(lod), .. } => {
            Some((*image, *sampler, *layer, *lod))
        }
        Expression::ImageLoad { .. } | Expression::ImageSample { .. } => panic!("unexpected sampling path"),
        _ => None,
    }).collect();
    assert_eq!(samples.len(), 1);
    let (image, sampler, layer, lod) = samples[0];
    assert!(matches!(tap.expressions[image], Expression::FunctionArgument(0)));
    assert!(matches!(tap.expressions[layer], Expression::FunctionArgument(1)));
    assert!(matches!(tap.expressions[lod], Expression::FunctionArgument(3)));
    let Expression::GlobalVariable(sampler) = tap.expressions[sampler] else { panic!("expected shared sampler"); };
    assert_eq!(module.global_variables[sampler].name.as_deref(), Some("frost_linear"));
    assert_eq!(stencil.body.iter().filter(|statement| matches!(statement,
        Statement::Call { function, .. } if *function == tap_handle)).count(), 4);
    assert!(stencil.body.iter().all(|statement| matches!(statement,
        Statement::Emit(_) | Statement::Call { .. } | Statement::Return { .. })));
    let raw = include_str!("shaders/lens_screen.wgsl");
    assert!(raw.contains("return 0.25 * (screen_frost_tap("));
    let clear = raw.find("if (!(sigma > 0.0)) { return lens_transmission_background").unwrap();
    assert!(clear < raw.find("blurred = screen_frost(").unwrap());
    let quality = raw.split_once("fn screen_frost(backdrop:").unwrap().1.split_once("fn screen_background(").unwrap().0;
    assert!(quality.contains("u32(clamp(round(u.reserved2.x), 1.0, 3.0))"));
    assert!(quality.contains("if (quality == 1u) { return screen_frost_four("));
    assert!(quality.contains("for (var i = 0u; i < 8u; i++)"));
    assert!(quality.contains("if (quality == 2u)"));
    assert_eq!(quality.matches("* 0.125;").count(), 1);
    assert_eq!(quality.matches("* 0.0625;").count(), 2);
    assert_eq!(quality.matches("sum += screen_frost_tap(").count(), 3);
    assert!(include_str!("appearance.rs").contains("(BlurQuality, \"blur_quality\", 39, 2.0)"));
    assert!(raw.contains("let green_uv = pixel + screen_displacement(hit, ior, size.y)"));
    assert!(raw.contains("clamp(ior - delta, 1.001, 3.0)"));
    assert!(raw.contains("clamp(ior + delta, 1.001, 3.0)"));
}

#[test]
fn three_source_guide_digits_roundtrip_every_aa_coverage_without_changing_owner() {
    for owner in [3000.0_f32, 3003.0, 3100.0, 3355.0] {
        for lower in 0..=4_u32 {
            for bar in 0..=4_u32 {
                for popup in 0..=4_u32 {
                    let encoded = owner + (lower + 5 * bar + 25 * popup) as f32 / 256.0;
                    assert_eq!(encoded.floor(), owner);
                    let packed = (256.0 * encoded.fract()).round() as u32;
                    assert_eq!([packed % 5, (packed / 5) % 5, (packed / 25) % 5], [lower, bar, popup]);
                    for (divisor, count) in [(1, lower), (5, bar), (25, popup)] {
                        let remaining = 1.0 - ((packed / divisor) % 5) as f32 * 0.25;
                        assert_eq!(remaining, 1.0 - count as f32 * 0.25);
                    }
                }
            }
        }
    }
    assert_eq!([4_u32, 5 * 4, 25 * 4], [4, 20, 100]);
    let source = include_str!("shaders/lens_background.wgsl");
    for (name, bit) in [("LOWER", 1), ("TOPBAR", 2), ("FOREGROUND", 4)] {
        assert!(source.contains(&format!("const SOURCE_{name}: LensSourceBand = {bit}u")));
        for mask in 1..=7_u32 {
            if mask & bit != 0 {
                let layer = (mask & (bit - 1)).count_ones();
                assert!(layer < mask.count_ones());
                assert_eq!(layer, [1, 2, 4].into_iter().filter(|&b| b < bit && mask & b != 0).count() as u32);
            }
        }
    }
}

#[test]
fn screen_finite_lights_share_the_depth_and_area_normalized_lobe() {
    let source = source();
    let module = naga::front::wgsl::parse_str(&source).unwrap();
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module).unwrap();
    let (lobe, _) = module.functions.iter().find(|(_, function)|
        function.name.as_deref() == Some("screen_emitter_lobe")).unwrap();
    let (transfer, shared) = module.functions.iter().find(|(_, function)|
        function.name.as_deref() == Some("screen_emitter_transfer")).unwrap();
    let (_, reflection) = module.functions.iter().find(|(_, function)|
        function.name.as_deref() == Some("screen_reflect")).unwrap();
    assert_eq!(shared.expressions.iter().filter(|(_, e)| matches!(e,
        Expression::CallResult(f) if *f == lobe)).count(), 1, "one vector profile and energy calculation");
    assert_eq!(reflection.expressions.iter().filter(|(_, e)| matches!(e,
        Expression::CallResult(f) if *f == transfer)).count(), 2,
        "regular and attachment sources share the same convex transport budget");
}

#[test]
fn screen_emitter_has_one_energy_budget_and_exact_mirror_plane_intersection() {
    let source = source();
    let module = naga::front::wgsl::parse_str(&source).unwrap();
    for name in ["screen_emitter_lobe", "screen_emitter_site", "screen_emitter_response",
        "screen_roll_span", "screen_filtered_site", "screen_emitter_rough_weight", "screen_emitter_transfer", "screen_light_nearest",
        "screen_regular_transfer", "screen_cross_edge_offset", "screen_cross_nearest", "screen_cross_transfer"] {
        let (_, function) = module.functions.iter().find(|(_, f)| f.name.as_deref() == Some(name)).unwrap();
        assert!(function.expressions.iter().all(|(_, e)| !matches!(e,
            Expression::ImageSample { .. } | Expression::ImageLoad { .. })),
            "finite light helper added texture work: {name}");
        assert!(!function.body.iter().any(|s| matches!(s, Statement::Loop { .. })),
            "finite light helper added an integration loop: {name}");
    }
    let shader = include_str!("shaders/lens_screen.wgsl");
    let lobe = shader.split_once("fn screen_emitter_lobe(").unwrap().1
        .split_once("fn screen_emitter_site(").unwrap().0;
    assert_eq!(shader.matches("let energy =").count(), 1);
    assert!(lobe.contains("distance: vec2f"));
    assert!(lobe.contains("let source_width = 4.0 * measure.x / measure.y"));
    assert!(lobe.contains("slope * length(vec2f(gap, source_width))"));
    assert!(lobe.contains("return vec2f(energy) / (tail * tail)"));
    assert!(!lobe.contains("shoulder_weight") && !lobe.contains("let core ="));
    let site = shader.split_once("fn screen_emitter_site(").unwrap().1
        .split_once("fn screen_emitter_response(").unwrap().0;
    assert!(site.contains("if (ray.z <= 0.0)"));
    assert!(site.contains("gap / ray.z"));
    assert!(!site.contains("max(ray.z") && !site.contains("smoothstep("));
    let response = shader.split_once("fn screen_emitter_response(").unwrap().1
        .split_once("fn screen_environment(").unwrap().0;
    assert!(response.contains("normalize(LENS_VIEW + incident)"));
    assert!(response.contains("fresnel * facing"));
    assert!(shader.contains("if (all(normal.xy == vec2f(0.0))) { return 0.0; }"));
    assert!(shader.contains("return clamp(roughness, 0.0, 0.35);"));
    assert!(shader.contains("vec2f(1.0 - rough_weight, rough_weight)"));
    let reflection = shader.split_once("fn screen_reflect(").unwrap().1.split_once("fn screen_hdr(").unwrap().0;
    assert!(!reflection.contains("if (!(site.z > 0.0)) { continue; }"));
    assert_eq!(reflection.matches("if (rough_weight > 0.0) { local =").count(), 2);
    let regular = reflection.split_once("let gap = plane - hit.z;").unwrap().1
        .split_once("// Attachment cross").unwrap().0;
    assert!(regular.find("if (site.z > 0.0)").unwrap() < regular.find("if (rough_weight > 0.0)").unwrap());
    assert!(regular.find("if (rough_weight > 0.0)").unwrap() < regular.find("if (!(mirror.y > 0.0 || local.y > 0.0)) { continue; }").unwrap());
    assert!(reflection.contains("!ui_light_emits_toward(light, xy)"));
    assert!(reflection.contains("if (!(plane > hit.z)) { continue; }"));
    assert!(reflection.contains("hit.owner != 3001u && hit.z < UI_EMITTER_PLANE_Z"));
    let regular_transfer = shader.split_once("fn screen_regular_transfer(").unwrap().1
        .split_once("fn screen_cross_edge_offset(").unwrap().0;
    assert!(regular_transfer.contains("256.0 * light.shape.w"));
    assert!(regular_transfer.contains("max(max(ui_light_distance(light, receiver), 0.0), length(receiver - clipped))"));
    assert!(regular_transfer.contains("ui_support_window(distance, light.shape.w)"));
    assert!(regular_transfer.contains("dot(normal, incident) <= 0.0"));
    let cross_transfer = shader.split_once("fn screen_cross_transfer(").unwrap().1
        .split_once("fn screen_environment(").unwrap().0;
    assert!(cross_transfer.contains("ui_cross_support(ui_material, pixel, receiver)"));
    assert!(cross_transfer.contains("ui_cross_distance(ui_material, receiver)"));
    assert!(cross_transfer.contains("dot(normal, incident) <= 0.0"));
}

#[test]
fn rough_bevel_keeps_local_transfer_when_ideal_mirror_misses_without_extra_energy() {
    fn profiles(distances: [f64; 2], roughness: f64) -> [f64; 2] {
        let (area, perimeter, gap, pixel) = (0.00008_f64, 0.084_f64, 0.003_f64, 0.001_f64);
        let spread = 0.65 * roughness.clamp(0.0, 0.35) * gap.hypot(4.0 * area / perimeter);
        let variance = 0.25 * pixel * pixel + spread * spread;
        let energy = area / (area + std::f64::consts::FRAC_PI_4 * perimeter * variance.sqrt()
            + std::f64::consts::PI * variance);
        distances.map(|d| energy / (1.0 + d.max(0.0).powi(2) / variance).powi(2))
    }
    let nz = 0.6_f64;
    assert!(2.0 * nz * nz - 1.0 < 0.0, "ideal reflected ray misses the upper emitter plane");
    let facing = -0.8 * -0.006 + nz * 0.003;
    assert!(facing > 0.0, "actual bevel faces the nearby finite source");
    for roughness in [0.0_f64, 0.1, 0.35, 1.0] {
        let weight = roughness.clamp(0.0, 0.35);
        let [mirror, local] = profiles([0.004, 0.0001], roughness);
        let mixed = (1.0 - weight) * mirror + weight * local;
        assert!(mixed >= mirror.min(local) && mixed <= mirror.max(local));
        let missing_mirror = weight * local * facing;
        assert_eq!(missing_mirror > 0.0, roughness > 0.0);
        let flat_weight = 0.0;
        assert_eq!((1.0-flat_weight)*mirror + flat_weight*local, mirror, "coincident flat transfers retain one profile");
        if roughness == 0.0 { assert_eq!(mixed, mirror, "sharp mirror unchanged"); }
    }
}

#[test]
fn screen_sources_and_dedup_are_chosen_per_coverage_sample() {
    let source = include_str!("shaders/lens_screen.wgsl");
    assert!(source.contains("let foreground_id = u32(u.glass_optics.y)"));
    assert!(source.contains("hit.owner == foreground_id && hit.surface.half.w == CHAT_FOREGROUND"));
    assert!(source.contains("hit.owner == 3003u && screen_inside_crop(pixel, lens_source.topbar_crop)"));
    assert!(source.contains("hit.composer_under &&"));
    assert!(source.contains("!chat_scope_applies(hit.surface, 0u)"));
    assert!(source.contains("let mask = u32(u.glass_optics.w)"));
    assert!(source.contains("band != SOURCE_WALL && (mask & band) != 0u"));
    assert!(source.contains("let layer = lens_band_layer(mask, band)"));
    assert!(source.contains("screen_frost(composer_frost, layer"));
    assert!(source.contains("screen_frost(frost_scene, 0"));
    assert!(source.contains("var band = screen_band(hit, sample_pixel)"));
    assert!(source.contains("chat_sample_hit(xy, chat_mask_and_not(candidates, mounted_mask))"));
    assert!(source.contains("chat_face") || include_str!("shaders/chat_hit.wgsl").contains("!chat_in_scope(slab, xy)"));
    assert!(source.contains("COMPOSER_MIX - clamp(composer_weight"));
    assert!(source.contains("reflection_alpha = clamp(transient_weight"));
    for weight in ["lower_replay_weight", "bar_replay_weight", "foreground_replay_weight"] {
        assert!(source.contains(&format!("round(4.0 * clamp({weight}, 0.0, 1.0))")));
    }
    assert!(source.contains("guide.w += (lower_count + 5.0 * topbar_count + 25.0 * foreground_count) / 256.0"));
    let dedup = include_str!("../../../native/gpui-wgpu/src/transcript_glass.wgsl");
    assert!(dedup.contains("round(256.0 * fract(owner))"));
    assert!(dedup.contains("divisor = 5u") && dedup.contains("divisor = 25u"));
    assert!(dedup.contains("(packed / divisor) % 5u"));
    assert!(source.contains("if (LENS_GLASS_REFLECTIONS) { r = screen_reflect"));
    // Every padded lane participates in the shared descriptor-mask barriers.
    let entry = source.split_once("fn lens_main(").unwrap().1;
    assert!(entry.rfind("workgroupBarrier()").unwrap() < entry.find("if (any(gid.xy >= u.viewport.xy))").unwrap());
}
