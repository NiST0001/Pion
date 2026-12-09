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
fn screen_glass_validates_with_only_the_shared_original_bindings() {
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
    assert_eq!(bindings, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 14, 15, 17, 18]);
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
fn screen_workgroup_state_is_only_two_descriptor_mask_atomics() {
    let module = naga::front::wgsl::parse_str(&source()).unwrap();
    let workgroup: Vec<_> = module.global_variables.iter()
        .filter(|(_, variable)| variable.space == naga::AddressSpace::WorkGroup).collect();
    assert_eq!(workgroup.len(), 1);
    let variable = workgroup[0].1;
    assert_eq!(variable.name.as_deref(), Some("chat_tile_bits"));
    let naga::TypeInner::Array { base, size: naga::ArraySize::Constant(count), stride } = module.types[variable.ty].inner
        else { panic!("descriptor mask array"); };
    assert_eq!((count.get(), stride), (2, 4));
    assert_eq!(module.types[base].inner, naga::TypeInner::Atomic(naga::Scalar::U32));
}

#[test]
fn screen_frost_has_four_positive_taps_and_one_explicit_lod_lookup_per_tap() {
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
    assert!(clear < raw.find("blurred = screen_frost_four(").unwrap());
    assert!(raw.contains("let green_uv = pixel + screen_displacement(hit, ior, size.y)"));
    assert!(raw.contains("clamp(ior - delta, 1.001, 3.0)"));
    assert!(raw.contains("clamp(ior + delta, 1.001, 3.0)"));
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
    assert!(source.contains("band == SOURCE_TOPBAR && (mask & SOURCE_LOWER) != 0u"));
    assert!(source.contains("screen_frost_four(composer_frost, layer"));
    assert!(source.contains("screen_frost_four(frost_scene, 0"));
    assert!(source.contains("var band = screen_band(hit, sample_pixel)"));
    assert!(source.contains("chat_sample_hit(xy, candidates & ~mounted_mask)"));
    assert!(source.contains("chat_face") || include_str!("shaders/chat_hit.wgsl").contains("!chat_in_scope(slab, xy)"));
    assert!(source.contains("COMPOSER_MIX - clamp(composer_weight"));
    assert!(source.contains("reflection_alpha = clamp(transient_weight"));
    assert!(source.contains("band == SOURCE_TOPBAR || (band == SOURCE_LOWER && u.glass_optics.y != 0.0)"));
    assert!(source.contains("guide.w += 0.5 * clamp(foreground_replay_weight"));
    assert!(include_str!("../../../native/gpui-wgpu/src/transcript_glass.wgsl").contains("let coverage = 2.0 * fract(owner)"));
    assert!(source.contains("if (LENS_GLASS_REFLECTIONS) { reflected +="));
    // Every padded lane participates in the shared descriptor-mask barriers.
    let entry = source.split_once("fn lens_main(").unwrap().1;
    assert!(entry.rfind("workgroupBarrier()").unwrap() < entry.find("if (any(gid.xy >= u.viewport.xy))").unwrap());
}
