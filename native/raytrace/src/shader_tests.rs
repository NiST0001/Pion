// SPDX-License-Identifier: MIT

#[test]
fn gpui_transcript_dedup_shader_keeps_its_existing_bindings() {
    let module = validate_shader("gpui-transcript-dedup", include_str!("../../gpui-wgpu/src/transcript_glass.wgsl"));
    assert_struct_span(&module, "Params", 32);
    assert_eq!(module.global_variables.iter().filter(|(_, var)| var.binding.is_some()).count(), 6);
    assert_eq!(module.entry_points.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["vs_glass", "fs_glass"]);
}

#[test]
fn gpui_text_outline_keeps_one_uniform_for_both_glyph_scopes() {
    use naga::{AddressSpace, ResourceBinding, Scalar, TypeInner, valid::Capabilities};
    let outline = include_str!("../../gpui-wgpu/src/text_outline.wgsl");
    let shaders = include_str!("../../gpui-wgpu/src/shaders.wgsl");
    let storage = include_str!("../../gpui-wgpu/src/shaders_storage.wgsl");
    let webgl = include_str!("../../gpui-wgpu/src/shaders_webgl.wgsl");
    let lcd = include_str!("../../gpui-wgpu/src/shaders_subpixel.wgsl");
    for (prefix, transport, extra, caps) in [
        ("", storage, "", Capabilities::empty()),
        ("", webgl, "", Capabilities::empty()),
        ("enable dual_source_blending;", storage, lcd, Capabilities::DUAL_SOURCE_BLENDING),
    ] {
        let source = format!("{prefix}\n{outline}\n{shaders}\n{transport}\n{extra}");
        let module = validate_shader_with_caps("gpui-text-outline", &source, caps);
        let name = "TextOutlineParams";
        assert_struct_span(&module, name, 64);
        assert_float_lane(&module, name, "title_bounds", 16);
        assert_float_lane(&module, name, "sender_bounds", 48);
        let uniform = module.global_variables.iter().find(|(_, v)| v.name.as_deref() == Some("text_outline")).unwrap().1;
        assert_eq!(uniform.binding, Some(ResourceBinding { group: 0, binding: 2 }));
        assert_eq!(uniform.space, AddressSpace::Uniform);
        assert_eq!(module.types[uniform.ty].name.as_deref(), Some(name));
        let TypeInner::Struct { members, .. } = &module.types[uniform.ty].inner else { unreachable!() };
        for (lane, offset) in [("radius", 0), ("title_strength", 4), ("sender_strength", 8)] {
            let member = members.iter().find(|m| m.name.as_deref() == Some(lane)).unwrap();
            assert_eq!(member.offset, offset, "{lane}");
            assert_eq!(module.types[member.ty].inner, TypeInner::Scalar(Scalar::F32));
        }
        let color = members.iter().find(|m| m.name.as_deref() == Some("title_color")).unwrap();
        assert_eq!(color.offset, 32);
        assert_eq!(module.types[color.ty].inner, TypeInner::Vector { size: naga::VectorSize::Tri, scalar: Scalar::F32 });
    }
}

#[test]
fn authored_svg_is_one_contained_linear_background_pass() {
    let source = include_str!("shaders/dot_matrix.wgsl");
    let module = validate_shader("authored-svg", source);
    assert_struct_span(&module, "Params", 8);
    assert_eq!(module.entry_points.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["vs", "fs"]);
    assert!(source.contains("textureLoad(canvas, texel, 0)"));
    assert!(source.contains("return entry.rgb * entry.a"));
    assert!(source.contains("if any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))"));
    assert!(source.contains("let extent = source_size * min(size.x / source_size.x, size.y / source_size.y)"));
    assert!(source.contains("return (pixel - (size - extent) * 0.5) / extent"));
    assert!(source.contains("return vec4<f32>(color_at(uv), 1.0)"));
    assert!(!source.contains("textureStore") && !source.contains("p.time"));
    assert!(include_str!("renderer.rs").contains("let frost_dirty = background_dirty || !optics.frame.frost_valid"));
}

#[test]
fn dawn_procedural_has_only_the_32_byte_uniform() {
    let source = include_str!("shaders/dawn_procedural.wgsl");
    let module = validate_shader("dawn-procedural", source);
    assert_struct_span(&module, "Params", 32);
    let resources: Vec<_> = module.global_variables.iter().filter_map(|(_, var)|
        var.binding.as_ref().map(|b| (b.group, b.binding, var.space))).collect();
    assert_eq!(resources, [(0, 0, naga::AddressSpace::Uniform)]);

    let square = source.split_once("fn square_coverage(").unwrap().1.split_once('}').unwrap().0;
    let snapped = "pixel: vec2f, center: vec2f, side: f32) -> f32 {
        let extent = max(1.0, round(side));
        let lo = round(center - extent * 0.5);
        let hi = lo + extent;
        return select(0.0, 1.0, all(pixel >= lo) && all(pixel < hi));";
    assert!(square.split_whitespace().eq(snapped.split_whitespace()),
        "Dawn square coverage must use snapped half-open bounds and return only 0 or 1");

    // Water motion shades the already selected face; it must leave its footprint fixed.
    assert_eq!(source.matches("p.time").count(), 1);
    for name in ["fn breakers(", "fn open_water_ripples("] {
        let body = source.split_once(name).unwrap().1.split_once("\n}").unwrap().0;
        let (geometry, shading) = body.split_once("square_coverage(").expect("water uses hard squares");
        assert!(!geometry.contains("scene_turn(") && !geometry.contains("water_lift("),
            "Dawn water geometry remains independent of the clock");
        assert!(shading.contains("scene_turn(") || shading.contains("water_lift("),
            "Dawn water time only changes illumination");
    }
    let cloud_light = source.split_once("fn ribbon_tile_light(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(cloud_light.contains("vec2f(4.0, 2.0) * scene_turn()") && !cloud_light.contains("square_coverage("));
    let attenuation = source.split_once("fn sun_attenuation(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(attenuation.contains("let r2 = dx * dx + vec2f(y * y);"));
    assert!(attenuation.contains("let falloff = vec2f(1.0) / max(r2, vec2f(1.0));"));
    assert!(source.contains("let crest = max(srgb_to_linear(rgb + rim), skylight);"));
    assert!(source.contains("let weight = max(0.0, 1.0 - abs(f32(row) - height));"));
    assert!(source.contains("return mix(base, crest, weight);"));
    assert!(source.contains("let lit = color + sunlight + srgb_to_linear(SILVER * ripple);"));
    let resolve = include_str!("shaders/resolve.wgsl");
    assert!(resolve.contains("let hard_pixels = native_pixel && key == 1.0 && (u.counts.w & 4u) != 0u;"));
    assert!(resolve.contains("if (!hard_pixels && key > 0.0"));
}

#[test]
fn media_display_transform_preserves_sdr_grays() {
    let resolve = include_str!("shaders/resolve.wgsl");
    assert!(resolve.contains("if ((u.counts.w & 2u) != 0u) { return min(c,vec3f(1.0)); }"));
    assert!(resolve.contains("if ((u.counts.w & 1u) != 0u) { mapped = srgb(mapped); }"));
    for gray in [0u8, 32, 64, 128, 192, 255] {
        let encoded = f64::from(gray) / 255.0;
        let linear = if encoded <= 0.04045 { encoded / 12.92 } else { ((encoded + 0.055) / 1.055).powf(2.4) };
        let display = linear.clamp(0.0, 1.0);
        let output = if display <= 0.0031308 { display * 12.92 } else { 1.055 * display.powf(1.0 / 2.4) - 0.055 };
        assert!((output * 255.0 - f64::from(gray)).abs() < 0.001);
    }
}

fn validate_shader(name: &str, source: &str) -> naga::Module {
    validate_shader_with_caps(name, source, naga::valid::Capabilities::empty())
}

fn validate_shader_with_caps(name: &str, source: &str, caps: naga::valid::Capabilities) -> naga::Module {
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|error| panic!("{name}: {}", error.emit_to_string(source)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), caps)
    .validate(&module)
    .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    module
}

fn assert_struct_span(module: &naga::Module, name: &str, bytes: usize) {
    let ty = module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing shader type {name}")).1;
    assert!(matches!(ty.inner, naga::TypeInner::Struct { span, .. } if span as usize == bytes),
        "{name}: expected {bytes} bytes");
}

fn assert_float_lane(module: &naga::Module, name: &str, lane: &str, offset: usize) {
    let ty = module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some(name)).unwrap().1;
    let naga::TypeInner::Struct { members, .. } = &ty.inner else { panic!("{name}: expected struct"); };
    let member = members.iter().find(|m| m.name.as_deref() == Some(lane)).unwrap();
    assert_eq!(member.offset as usize, offset, "{name}.{lane}");
    assert_eq!(module.types[member.ty].inner,
        naga::TypeInner::Vector { size: naga::VectorSize::Quad, scalar: naga::Scalar::F32 });
}

#[test]
fn active_shaders_parse_and_validate() {
    use std::mem::{offset_of, size_of};
    use crate::{gpu_types::GpuUniforms, ui_material::{GpuUiLight, GpuUiMaterial}, ui_style::{GpuUiAppearance, GpuUiStyle}};

    let (lens, resolve) = crate::renderer::material_shader_sources();
    let module = validate_shader("lens", &lens);
    assert_struct_span(&module, "UiMaterial", size_of::<GpuUiMaterial>());
    assert_struct_span(&module, "UiLight", size_of::<GpuUiLight>());
    assert_struct_span(&module, "UiAppearance", size_of::<GpuUiAppearance>());
    assert_float_lane(&module, "UiAppearance", "extra", offset_of!(GpuUiAppearance, extra));
    assert_float_lane(&module, "Uniforms", "glass_optics", offset_of!(GpuUniforms, glass_optics));
    assert_struct_span(&module, "LensGradedSource", 112);
    assert_struct_span(&module, "UiStyle", size_of::<GpuUiStyle>());
    // Optics appends the measured descriptors immediately after the shared header.
    let lens_bytes = size_of::<GpuUniforms>() + 64 * 48;
    assert_eq!(crate::renderer::LENS_UNIFORM_SIZE, lens_bytes);
    assert_struct_span(&module, "Uniforms", lens_bytes);
    assert_struct_span(&module, "ChatPatch", 48);
    let uniforms = module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some("Uniforms")).unwrap().1;
    let naga::TypeInner::Struct { members, .. } = &uniforms.inner else { unreachable!() };
    let patches = members.last().unwrap();
    assert_eq!(patches.name.as_deref(), Some("chat_patches"));
    assert_eq!(patches.offset as usize, size_of::<GpuUniforms>());
    assert!(matches!(module.types[patches.ty].inner,
        naga::TypeInner::Array { stride: 48, size: naga::ArraySize::Constant(count), .. }
        if count.get() == 64));
    let lens_entry = module.entry_points.iter().find(|entry| entry.name == "lens_main").unwrap();
    assert_eq!(lens_entry.stage, naga::ShaderStage::Compute);
    let (_, cache) = module.global_variables.iter().find(|(_, v)| v.name.as_deref() == Some("lamp_cache")).unwrap();
    assert_eq!(cache.binding, Some(naga::ResourceBinding { group: 0, binding: 19 }));
    assert_eq!(cache.space, naga::AddressSpace::Storage {
        access: naga::StorageAccess::LOAD | naga::StorageAccess::STORE,
    });
    let naga::TypeInner::Array { base, size: naga::ArraySize::Dynamic, stride: 4 } = module.types[cache.ty].inner else {
        panic!("lamp cache must be a runtime array of u32 words");
    };
    assert_eq!(module.types[base].inner, naga::TypeInner::Scalar(naga::Scalar::U32));

    let resolve = validate_shader("resolve", &resolve);
    assert_struct_span(&resolve, "Uniforms", lens_bytes);
    assert_struct_span(&resolve, "ChatPatch", 48);
    assert_float_lane(&resolve, "Uniforms", "glass_optics", offset_of!(GpuUniforms, glass_optics));
    assert_struct_span(&resolve, "UiStyle", size_of::<GpuUiStyle>());
    let mut bindings: Vec<_> = resolve.global_variables.iter().filter_map(|(_, var)| {
        var.binding.as_ref().map(|slot| (slot.group, slot.binding, var.name.as_deref().unwrap()))
    }).collect();
    bindings.sort_unstable();
    assert_eq!(bindings, [(0, 0, "u"), (0, 1, "hdr"), (0, 2, "guide"),
        (0, 3, "reflection"), (0, 4, "primitives"), (0, 5, "materials"), (0, 14, "lens_source"),
        (0, 15, "ui_material"), (0, 17, "ui_lights"), (0, 18, "ui_style")]);
    assert_lens_input(&module, 14);
    assert_lens_input(&resolve, 14);
    validate_shader("panel", include_str!("shaders/panel.wgsl"));
    let frost = validate_shader("lens frost", include_str!("shaders/lens_frost.wgsl"));
    assert_struct_span(&frost, "FrostUniforms", size_of::<GpuUniforms>());
    assert_float_lane(&frost, "FrostUniforms", "glass_optics", offset_of!(GpuUniforms, glass_optics));
    assert_lens_input(&frost, 1);
    use naga::{ImageClass, ImageDimension, ScalarKind, StorageAccess, StorageFormat, TypeInner};
    let sampled = ImageClass::Sampled { kind: ScalarKind::Float, multi: false };
    let storage = ImageClass::Storage { format: StorageFormat::Rgba16Float, access: StorageAccess::STORE };
    for (shader, binding, arrayed, class) in [(&module, 7, true, sampled), (&module, 8, false, sampled),
        (&module, 10, true, sampled), (&frost, 3, true, storage), (&frost, 4, false, sampled), (&frost, 5, true, sampled)] {
        let var = shader.global_variables.iter().find_map(|(_, var)| {
            var.binding.as_ref().filter(|b| b.group == 0 && b.binding == binding).map(|_| var)
        }).unwrap();
        assert_eq!(shader.types[var.ty].inner, TypeInner::Image { dim: ImageDimension::D2, arrayed, class }, "binding {binding}");
    }
}

fn assert_lens_input(module: &naga::Module, binding: u32) {
    use naga::{AddressSpace, Scalar, ScalarKind, TypeInner, VectorSize};
    let input = module.global_variables.iter().find_map(|(_, var)| {
        var.binding.as_ref().filter(|b| b.group == 0 && b.binding == binding).map(|_| var)
    }).unwrap();
    assert_eq!(input.space, AddressSpace::Uniform);
    let TypeInner::Struct { members, span } = &module.types[input.ty].inner else {
        panic!("lens input must be a struct");
    };
    assert_eq!(*span, 48);
    assert_eq!(members.len(), 3);
    for (member, (name, offset)) in members.iter().zip([("base", 0), ("crop", 16), ("topbar_crop", 32)]) {
        assert_eq!(member.name.as_deref(), Some(name));
        assert_eq!(member.offset, offset);
        assert_eq!(module.types[member.ty].inner, TypeInner::Vector {
            size: VectorSize::Quad, scalar: Scalar { kind: ScalarKind::Uint, width: 4 },
        });
    }
}

#[test]
fn lamp_cache_keeps_both_f32_insertion_points() {
    let optics = include_str!("shaders/lens_optics.wgsl");
    let main = optics.split_once("fn lens_main(").unwrap().1;
    let mut suffix = main;
    for step in [
        "if (LENS_GLASS_REFLECTIONS) { cache_entry = lens_lamp_cache_entry(tile.xy); }",
        "let evaluate_lamp = LENS_GLASS_REFLECTIONS && !cache_read;",
        "let prepare_lamp_mask = has_mask && !cache_read;",
        "if (has_chat || has_mask) {",
        "if (evaluate_lamp && scoped_lamp_near) {",
        "let t = lens_transmit(",
        "chat_lamp += weight * lens_lamp_chat(point, sample_chat);",
        "reflected = lens_lamp_cache_load_rgb(cache_word);",
        "lens_lamp_cache_store_rgb(cache_word, reflected);",
        "reflected += lens_rear_footprint(",
        "if (cache_read) {\n            chat_lamp = lens_lamp_cache_load_rgb(cache_word + 3u);\n        } else {",
        "lens_lamp_cache_store_rgb(cache_word + 3u, chat_lamp);",
        "reflected += chat_lamp;",
        "reflected += chat_rear(chat,",
        "reflected += chat_rear(mounted,",
        "var reflection = lens_hdr(reflected);",
    ] {
        suffix = suffix.split_once(step).unwrap_or_else(|| panic!("missing or reordered: {step}")).1;
    }
    // Even two positive half-ULP lamp terms can vanish individually on
    // either side of W0, yet survive if merged into a single cached RGB.
    let r0 = f32::EPSILON / 2.0;
    let r1 = r0;
    let w0 = 1.0f32;
    let w1 = f32::EPSILON / 4.0;
    let baseline = ((r0 + w0) + r1) + w1;
    let from_cache = |word| f32::from_bits(word);
    assert_eq!(baseline.to_bits(), (((from_cache(r0.to_bits()) + w0) + from_cache(r1.to_bits())) + w1).to_bits());
    assert_ne!(baseline.to_bits(), (((r0 + r1) + w0) + w1).to_bits());
}

#[test]
fn coarse_chat_facet_requires_single_paint_owner_and_keeps_clip_mass() {
    let optics = include_str!("shaders/lens_optics.wgsl");
    let main = optics.split_once("fn lens_main(").unwrap().1.lines().map(|line| line.split("//").next().unwrap())
        .flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ");
    assert!(main.contains("let pixel_lo = xy - half_pixel; let pixel_hi = xy + half_pixel;"));
    assert!(main.contains("let chat_only = coverage_overlap == 0u && chat.id != 0u; var check_chat_roll = chat_only && !split;"));
    assert!(main.contains("let coarse_chat = evaluate_lamp && LENS_REFLECTION_QUALITY == LENS_QUALITY_COARSE && \
        !has_mounted && chat_only && !seam_pixel && chat_strength > 0.0 && chat.shape.edge > 0.0; \
        check_chat_roll = check_chat_roll || coarse_chat; var chat_roll_pixel = false; if (check_chat_roll) { \
        let center = chat.surface.center.xy; let far = max(abs(pixel_lo - center), abs(pixel_hi - center)); \
        chat_roll_pixel = lens_side(far, chat.shape) > -chat.shape.edge; }"));
    let route = main.split_once("var chat_facet_done = false; ").unwrap().1.split_once(" let card_lamp_roll").unwrap().0;
    assert!(route.starts_with("if (coarse_chat && chat_roll_pixel) {"));
    // A sliver of 63 painted over a full 31 retains a bit in each word;
    // even if the center selects 31, its one-hot mask cannot certify the pixel.
    assert!(route.contains("let patch_index = chat.id - CHAT_GUIDE_BASE; var owner_mask = vec2u(0u); \
        owner_mask[patch_index / 32u] = 1u << (patch_index % 32u); if (all(chat.mask == owner_mask)) {"));
    // A lone subpixel clip can miss the center. Pass world bounds and let
    // the helper integrate against the whole pixel (no second coverage weight).
    assert!(!route.contains("chat.face.covered"));
    assert!(route.contains("lens_lamp_filtered_facet(xy, 1.0 / size.y, chat.surface.center.xy, chat.surface.center.z, \
        chat.shape, optical.xy, CHAT_SLOT, indices, max(pixel_lo, chat.surface.clip.xy), min(pixel_hi, chat.surface.clip.zw))"));
    // (black,1) is final too. On failure keep the original split/steep taps or full center.
    assert!(route.ends_with("if (facet.w == 1.0) { chat_lamp = facet.xyz; chat_facet_done = true; } } }"));
    assert!(main.contains("let tap_chat_lamp = !chat_facet_done && evaluate_lamp && !has_mounted && (split || card_lamp_roll);"));
    assert!(main.contains("if (tap_chat_lamp && sample_chat.face.covered) { chat_lamp += weight * lens_lamp_chat(point, sample_chat);"));
    assert!(main.contains("if (!chat_facet_done && !has_mounted && !split && !card_lamp_roll && chat.face.covered) { chat_lamp = lens_lamp_chat(xy, chat);"));

    // Independent sharp-mirror (rough=0) witness, in physical pixels. Capsule
    // (9,0)..(0,9), r=.9. Reflection stays in the meridian: the tangent
    // coordinate varies by <=1/sqrt(2), well inside its ±9/sqrt(2) ends.
    use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};
    let (center, edge, height, radius) = (6.72299, 4.0, 800.0, 0.9);
    let depth = (2.0*center - 9.0)*FRAC_1_SQRT_2;
    let (shallow, deep) = (depth - FRAC_1_SQRT_2, depth + FRAC_1_SQRT_2);
    assert!((depth - 3.14378).abs() < 0.00001 && shallow > 0.20*edge && deep < edge);
    // L4 normal has tan(theta)=(q/v)^3. Intersect the reflected ray at
    // 2*theta with the actual lamp plane; signed distance to the capsule
    // axis increases with depth as both the tilt and the plane gap shrink.
    let miss = |d: f64| {
        let q = 1.0 - d/edge;
        let v = (1.0 - q.powi(4)).sqrt().sqrt();
        let t = (q/v).powi(3);
        d - ((0.495 - 0.295)*height + edge*(1.0-v))*2.0*t/(1.0-t*t)
    };
    assert!(miss(depth).abs() < 0.001*radius); // center sees unit radiance
    assert!(miss(shallow) < -radius && miss(deep) > radius);
    let boundary = |offset| {
        let (mut lo, mut hi) = (shallow, deep);
        for _ in 0..48 {
            let mid = (lo+hi)*0.5;
            if miss(mid) < offset { lo = mid; } else { hi = mid; }
        }
        (lo+hi)*0.5
    };
    let (d0, d1) = (boundary(-radius), boundary(radius));
    let lit_area = |clip_y: f64| {
        let h = (clip_y - (center-0.5)).clamp(0.0,1.0);
        // Intersect x+y<s with the 1 by h rectangle by subtracting triangles.
        let triangle = |x: f64| 0.5*x.max(0.0).powi(2);
        let below = |d| {
            let s = (d-shallow)*SQRT_2;
            triangle(s) - triangle(s-1.0) - triangle(s-h) + triangle(s-1.0-h)
        };
        below(d1)-below(d0) // unit *full* pixel area, no renormalization
    };
    for eps in [1.0/64.0, 1.0/1024.0, 1.0/16384.0] {
        let full = lit_area(center+0.5+eps);
        let cut = lit_area(center+0.5-eps);
        assert!(full > 0.1 && full < 0.3); // the old center rule returns 1 here
        assert!(cut < full && full-cut <= eps, "eps={eps}: {cut} vs {full}");
    }
}

#[test]
fn composer_crop_follows_only_visible_transmission_taps() {
    let optics = include_str!("shaders/lens_optics.wgsl");
    let sharp = optics.split_once("fn lens_background_texel(").unwrap().1
        .split_once("fn lens_background(p:").unwrap().0;
    assert!(sharp.contains("select(lens_source.crop, lens_source.topbar_crop, topbar)"));
    assert!(sharp.contains("all(q >= vec2i(0)) && all(q < vec2i(crop.zw))"));
    assert!(sharp.contains("return textureLoad(raster_background, p, 0).rgb;"));
    assert_eq!(sharp.matches("lens_background_texel(").count(), 4);
    assert!(sharp.contains("return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);"));

    let tap = optics.split_once("var band = SOURCE_WALL;").unwrap().1;
    assert!(tap.contains("let chat_front = chat_in_front(sample_chat, z_max);"));
    assert!(tap.contains("let composer_front = owner == 0u && !chat_front;"));
    assert!(tap.contains("if ((composer_source && composer_front) || use_stacked || use_foreground) { band = SOURCE_LOWER; }"));
    assert!(tap.contains("let use_bar = bar_source && owner == 3u && !chat_front;"));
    assert!(tap.contains("size, indices, faces, depths, sample_chat, base, band);"));
    assert!(tap.contains("128.0 + display_key, display_key > 0.0"));
    assert!(tap.contains("select(full_bar_key, -0.75, other_t)"));
    assert!(tap.contains("guide.w += 0.5 * clamp(foreground_weight, 0.0, 1.0);"));
    assert!(tap.contains("display_key = COMPOSER_MIX - clamp(composer_weight, 0.0, 1.0);"));
    assert!(tap.contains("reflection.a = clamp(transient_weight, 0.0, 1.0);"));
    let rear = optics.split_once("fn lens_rear_prefilter(").unwrap().1.split_once("\n}").unwrap().0;
    assert!(rear.contains("lens_background(sharp_position)"));
    assert!(rear.contains("textureSampleLevel(frost_scene,"));
}

#[test]
fn transcript_scope_precedes_paint_ownership_and_clips_finite_light_paths() {
    let shared = include_str!("shaders/chat_geometry.wgsl");
    let composer = shared.split_once("fn chat_composer_clip(").unwrap().1.split_once("fn chat_composer_coverage(").unwrap().0;
    assert!(composer.contains("lens_source.base.x") && composer.contains("lens_registered(p, 0u)") &&
        composer.contains("lens_shape(p)"));
    let chat = include_str!("shaders/chat_glass.wgsl");
    let hit = chat.split_once("fn chat_lens_hit(").unwrap().1.split_once("fn chat_sample_hit(").unwrap().0;
    assert!(hit.find("if (hidden) { continue; }").unwrap() < hit.find("hit.mask[group]").unwrap());
    assert!(hit.contains("let full = authored_full && scope_bits == 0u;") && hit.contains("chat_face(slab, shape, xy)"));
    assert!(shared.contains("lens_registered(p, 3u)") && shared.contains("CHAT_BODY_TRANSCRIPT_RAISED"));
    assert!(chat.contains("chat_visible_spans(pane, span, a.xy, delta.xy)"));
    let direct = include_str!("shaders/lens_direct_visibility.wgsl");
    assert!(direct.contains("var clip = chat_scope(scope);") && direct.contains("if (!partial && kind == 2u"));
    assert!(direct.contains("direct_clear_scopes(lamp,gap,spill)"));
}

#[test]
fn replay_frost_seeds_and_samples_each_band_in_its_own_layer() {
    let frost = include_str!("shaders/lens_frost.wgsl");
    assert!(frost.contains("texture_storage_2d_array<rgba16float, write>"));
    assert!(frost.contains("let topbar = mask == 2u || group.z == 1u"));
    assert!(frost.contains("let crop = select(lower, bar, topbar)"));
    assert!(frost.contains("textureStore(out_scene, gid.xy, gid.z"));
    assert!(frost.contains("frost_input(low, gid.z)"));
    let shader = include_str!("shaders/lens_optics.wgsl");
    assert!(shader.contains("band == SOURCE_TOPBAR && (mask & SOURCE_LOWER) != 0u"));
    assert!(shader.contains("lens_t_sample(composer_frost, layer"));
    let host = include_str!("renderer_transcript.rs");
    assert!(host.contains("(true, true) => Self::Both"));
    assert!(host.contains("checked_mul(u64::from(self.layers()))"));
}

#[test]
fn oneiron_topbar_omits_only_the_lower_straight_rear_wall_band() {
    use naga::{BinaryOperator as B, Expression as E, Literal as L, Statement, UnaryOperator as U};
    let source = include_str!("shaders/lens_optics.wgsl");
    let helper = source.split_once("fn lens_rear_straight_side_kept(").unwrap().1.split_once("\n}").unwrap().0;
    let module = validate_shader("topbar-rear-side", &format!("fn kept({helper}\n}}"));
    let function = &module.functions.iter().next().unwrap().1;
    let result = function.body.iter().find_map(|s| match s {
        Statement::Return { value } => *value, _ => None,
    }).unwrap();
    fn eval(h: naga::Handle<E>, expressions: &naga::Arena<E>, args: &[u32; 4]) -> u32 {
        match expressions[h] {
            E::FunctionArgument(i) => args[i as usize],
            E::Literal(L::U32(v)) => v,
            E::Literal(L::Bool(v)) => u32::from(v),
            E::Unary { op: U::LogicalNot, expr } => u32::from(eval(expr, expressions, args) == 0),
            E::Binary { op: B::Equal, left, right } => u32::from(eval(left, expressions, args) == eval(right, expressions, args)),
            E::Relational { fun: naga::RelationalFunction::All, argument } => {
                let E::Compose { ref components, .. } = expressions[argument] else { panic!("expected side predicate vector") };
                u32::from(components.iter().all(|h| eval(*h, expressions, args) != 0))
            },
            ref other => panic!("unexpected topbar rear-side expression: {other:?}"),
        }
    }
    for id in 3000..=3004 {
        for oneiron in 0..=1 {
            for axis in 0..=1 {
                for side in 0..=1 {
                    let args = [id, oneiron, axis, side];
                    let keep = !(id == 3003 && oneiron == 1 && axis == 1 && side == 0);
                    assert_eq!(eval(result, &function.expressions, &args) != 0, keep, "{args:?}");
                }
            }
        }
    }
    let rear = source.split_once("fn lens_rear_footprint(").unwrap().1.split_once("// @lens:end").unwrap().0;
    assert!(rear.contains("lens_rear_straight_side_kept(p.data.w, ui_style.appearances[0].extra.z == 1.0, axis, i)"));
    let transmission = include_str!(concat!(env!("OUT_DIR"), "/lens_transmission.wgsl"));
    assert!(!transmission.contains("lens_rear_straight_side_kept"));
}

#[test]
fn oneiron_chamfer_is_an_opt_in_finite_octagonal_lens() {
    let geometry = include_str!("shaders/lens_geometry.wgsl");
    assert!(geometry.contains("p.data.w == 3000u && ui_style.appearances[0].extra.z == 1.0"));
    assert!(geometry.contains("(q.x + q.y + shape.corner) * inverseSqrt(2.0)"));
    assert!(geometry.contains("lens_side_gradient(abs(p), shape)"));
    let source = include_str!("shaders/lens_optics.wgsl");
    assert!(source.contains("let gradient = lens_signed_gradient(pos.xy, shape)"));
    assert!(source.contains("lens_clipped_next_cut(w.center, w.shape, w.lo, w.hi"));
    assert!(source.contains("return lens_clipped_rear(ctx, softness, shape, half_pixel)"));
    let lamps = include_str!("shaders/lens_bevel_lamp.wgsl");
    assert!(lamps.contains("size.x + size.y - corner - sqrt(2.0) * inset - abs(t)"));
    assert!(lamps.contains("if (ctx.shape.clipped) { return lens_lamp_clipped_pixel(ctx); }"));
    let chat_geometry = include_str!("shaders/chat_geometry.wgsl");
    assert!(chat_geometry.contains("let chamfered = slab.half.w == CHAT_SESSION_CARD"));
    assert!(chat_geometry.contains("corner, roll, -slab.half.x, chamfered"));
    let chat = include_str!("shaders/chat_glass.wgsl");
    assert!(chat.contains("if (hit.shape.clipped) { radial = lens_signed_gradient(local, hit.shape); }"));
    assert!(lamps.contains("hit.face.height), hit.face.normal, optical.xy, slot"));
    assert!(source.contains("let chat_strength = bitcast<f32>(u.reserved0[1].x);"));
    assert!(source.contains("let card_lamp_roll = !has_mounted && steep && chat.shape.clipped && chat.face.covered && chat_strength > 0.0;"));
    assert!(source.contains("sample_chat.face = lens_face(point - chat.surface.center.xy, chat.shape);"));

    use crate::glass_surface::session_card_cut;
    assert_eq!(session_card_cut(200.0, 60.0), 9.0);
    assert_eq!(session_card_cut(200.0, 30.0), 6.0);
    assert_eq!(session_card_cut(16.0, 60.0), 3.2);
    let (hx, hy, chamfer) = (100.0_f64, 30.0_f64, f64::from(session_card_cut(200.0, 60.0)));
    let side = |x: f64, y: f64| {
        let q = [x.abs() - hx, y.abs() - hy];
        q[0].max(q[1]).max((q[0] + q[1] + chamfer) / 2.0_f64.sqrt())
    };
    // The complete diagonal is straight, including all four signed corners.
    for sign_x in [-1.0, 1.0] {
        for sign_y in [-1.0, 1.0] {
            for t in [0.0, 0.125, 0.5, 0.875, 1.0] {
                let x = sign_x * (hx - chamfer * t);
                let y = sign_y * (hy - chamfer * (1.0 - t));
                assert!(side(x, y).abs() < 1e-12);
                assert!(side(x * 0.999, y * 0.999) < 0.0);
                assert!(side(x * 1.001, y * 1.001) > 0.0);
            }
        }
    }
    // Exact affine chord integration: box minus four half-square triangles.
    let chord = |y: f64| 2.0 * hx.min(hx + hy - chamfer - y.abs());
    let events = [-hy, -hy + chamfer, 0.0, hy - chamfer, hy];
    let area: f64 = events.windows(2).map(|band| {
        (band[1] - band[0]) * chord(0.5 * (band[0] + band[1]))
    }).sum();
    assert!((area - (4.0 * hx * hy - 2.0 * chamfer * chamfer)).abs() < 1e-12);
    // An inward-offset diagonal moves by the same physical distance as a side.
    for depth in [0.0, 0.01, 0.1] {
        let x = hx - 0.5 * chamfer - depth / 2.0_f64.sqrt();
        let y = hy - 0.5 * chamfer - depth / 2.0_f64.sqrt();
        assert!((side(x, y) + depth).abs() < 1e-12);
    }
}

// CPU oracle for the original endpoint scan and the source-only ordered merge.
// Keep strict > comparisons: coincident cuts (including signed zero) form one band.
#[test]
fn graded_source_cut_merge_preserves_boundary_bands() {
    let bands = |source: &[f32], dynamic: [f32; 2], mut y: f32, end: f32, ordered: bool| {
        let mut cuts = source.to_vec();
        if ordered {
            for i in 1..cuts.len() {
                let value = cuts[i];
                let mut j = i;
                while j > 0 && cuts[j-1] > value { cuts[j] = cuts[j-1]; j -= 1; }
                cuts[j] = value;
            }
            cuts.dedup_by(|a, b| !(*a > *b));
        }
        let mut cursor = 0;
        let mut result = Vec::new();
        for _ in 0..=source.len()+2 {
            if y >= end { break; }
            let mut next = end;
            if ordered {
                while cursor < cuts.len() {
                    if cuts[cursor] > y { next = next.min(cuts[cursor]); break; }
                    cursor += 1;
                }
                for cut in dynamic { if cut > y { next = next.min(cut); } }
            } else {
                for &cut in cuts[..2].iter().chain(dynamic.iter()).chain(cuts[2..].iter()) {
                    if cut > y { next = next.min(cut); }
                }
            }
            assert!(next > y);
            result.push((y, next));
            y = next;
        }
        assert!(y >= end);
        result
    };
    let near = f32::from_bits(1.0f32.to_bits()-1);
    for (source, dynamic, start, end) in [
        (vec![0.0, 1.0, 0.5, 0.5, 1.0], [0.5, 1.0], -0.1, 1.1),
        (vec![0.0, 1.0, -0.0, 0.5], [-0.0, 0.0], -0.1, 1.1),
        (vec![-0.0, 0.0], [0.0, -0.0], -0.1, 0.1),
        (vec![0.0, 1.0, near, near], [near, 1.0], near, 1.0),
        (vec![0.0, 1.0, near], [1.0, near], 1.0, near), // Empty crop.
    ] {
        let old = bands(&source, dynamic, start, end, false);
        let merged = bands(&source, dynamic, start, end, true);
        assert_eq!(old, merged); // Signed zero has the same strict-order boundary.
    }
    let shader = include_str!("shaders/lens_area.wgsl");
    assert!(shader.contains("if (!(span > 0.0 && a > 0.0)) { return 0.0; }"));
    assert!(shader.contains("if (cuts[i] > cuts[unique-1u])"));
    assert!(shader.contains("if (src.cuts[cursor] > y0)"));
}

#[test]
fn graded_source_invariants_keep_near_parallel_clip_fallback() {
    for side in [0.0f32, -0.0, 1.0e-20, -1.0e-20, 1.0e-19, -1.0e-19, 1.0, -1.0] {
        let fast = side.abs() >= 1.0e-19;
        let inv = 1.0 / if fast { side } else { 1.0 };
        assert!(inv.is_finite()); // Zero-span/parallel preparations stay unused by the guard.
        if side == 0.0 { continue; }
        // A near-edge sliver retains subtraction before reciprocal/division.
        let bounds = [1.0f32, f32::from_bits(1.0f32.to_bits()+1)];
        let ordered = if side < 0.0 { [bounds[1], bounds[0]] } else { bounds };
        let extent = ordered.map(|b| {
            let delta = b - 1.0;
            if fast { delta * inv } else { delta / side }
        });
        assert!(extent.iter().all(|v| v.is_finite()));
        assert!(extent[0] <= extent[1]);
        if !fast { assert_eq!(extent.map(f32::to_bits), ordered.map(|b| ((b-1.0)/side).to_bits())); }
    }
    let shader = include_str!("shaders/lens_area.wgsl");
    assert!(shader.contains("if (!fast_side.x) { extent = b/side.x; }"));
    assert!(shader.contains("if (!fast_side.y) { extent = b/side.y; }"));
}

fn luma(c: [f32; 3]) -> f32 { c[0]*0.2126 + c[1]*0.7152 + c[2]*0.0722 }
// Mirrors the display-space shader; neighbors are raw tone-mapped samples.
fn sharpen(center: [f32; 3], original: [f32; 3], neighbors: [[f32; 3]; 4], amount: f32) -> [f32; 3] {
    let amount = amount.clamp(0.0, 10.0);
    if !(amount > 0.0) { return center; }
    let light = luma(center);
    if !(light > 1.0e-7) { return center; }
    let source = luma(original);
    let values = neighbors.map(luma);
    let detail = source - values.iter().sum::<f32>() * 0.25;
    let low = values.iter().copied().fold(source, f32::min);
    let high = values.iter().copied().fold(source, f32::max);
    let peak = center[0].max(center[1]).max(center[2]);
    let room = if detail > 0.0 { (light * (1.0 - peak).max(0.0) / peak.max(1.0e-7)).min(0.5 * (high - low)) } else { light * 0.2 };
    if !(room > 0.0) || !(detail.abs() > 0.0) { return center; }
    let magnitude = amount * detail.abs();
    let change = detail.signum() * room * magnitude / (room + magnitude);
    center.map(|v| (v * (1.0 + change / light)).clamp(0.0, 1.0))
}

#[test]
fn peaks_valleys_and_skin_hue_are_continuous_bounded() {
    for (center, neighbors) in [([0.5; 3], [[0.2; 3]; 4]), ([0.1; 3], [[0.8; 3]; 4]),
        ([0.7, 0.45, 0.3], [[0.3, 0.2, 0.1]; 4]), ([0.02, 0.01, 0.005], [[0.9; 3]; 4])] {
        let mut previous = center;
        for amount in [0.0, 0.1, 1.0, 2.0, 5.0, 10.0] {
            let result = sharpen(center, center, neighbors, amount);
            for i in 0..3 {
                assert!(result[i].is_finite() && result[i] >= center[i]*0.8 - 1e-7 && result[i] <= 1.0);
                assert!((result[i]-center[i]).abs()+1e-7 >= (previous[i]-center[i]).abs());
                assert!(result[i] > 0.0);
                assert!((result[i]/center[i] - result[0]/center[0]).abs() < 1e-5);
            }
            previous = result;
        }
        let two = sharpen(center, center, neighbors, 2.0);
        let ten = sharpen(center, center, neighbors, 10.0);
        assert!((two[0]-center[0]).abs() > 1e-4);
        assert!((ten[0]-center[0]).abs() > (two[0]-center[0]).abs());
    }
}

#[test]
fn exact_bypass_flat_and_clipped_white() {
    let c = [0.125, 0.5, 0.875];
    assert_eq!(sharpen(c, c, [[0.8; 3]; 4], 0.0).map(f32::to_bits), c.map(f32::to_bits));
    assert_eq!(sharpen(c, c, [c; 4], 10.0), c);
    assert_eq!(sharpen([1.0; 3], [1.0; 3], [[0.1; 3]; 4], 10.0), [1.0; 3]);
    assert_eq!(sharpen([0.0; 3], [0.6; 3], [[0.1; 3]; 4], 10.0), [0.0; 3]);
    assert_eq!(sharpen(c, c, [[0.8; 3]; 4], f32::NAN), c);
    assert_eq!(sharpen(c, [f32::NAN; 3], [[0.8; 3]; 4], 2.0), c);
    // A saturated AA channel exhausts same-scale RGB brightening headroom.
    let saturated = [1.0, 0.4, 0.2];
    assert_eq!(sharpen(saturated, [0.8; 3], [[0.1; 3]; 4], 10.0), saturated);
}

#[test]
fn shader_applies_display_sharpen_before_coating_and_encoding() {
    let shader = include_str!("shaders/resolve.wgsl");
    let sharp = shader.split("fn sharpened(").nth(1).unwrap().split("\nfn ").next().unwrap();
    assert!(sharp.contains("let amount = clamp(u.quality.z,0.0,10.0)"));
    assert!(sharp.contains("if (!(amount > 0.0)) { return center; }"));
    assert!(sharp.contains("let detail = source_light-(ln+ls+le+lw)*0.25"));
    assert!(sharp.contains("0.5*local_range"));
    assert!(sharp.contains("room*magnitude/(room+magnitude)"));
    assert!(sharp.contains("light*0.2"));
    let fragment = shader.split("@fragment fn fs_main").nth(1).unwrap();
    assert!(fragment.find("antialias(").unwrap() < fragment.find("sharpened(").unwrap());
    assert!(fragment.find("sharpened(").unwrap() < fragment.find("coat(").unwrap());
    assert!(fragment.find("coat(").unwrap() < fragment.find("srgb(mapped)").unwrap());
}
