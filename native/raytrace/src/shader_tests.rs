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
    assert!(include_str!("renderer.rs").contains("needs_frost_dispatch("));
}

#[test]
fn landscape_uses_a_material_plate_and_the_host_clock() {
    let module = validate_shader("landscape", include_str!("shaders/landscape.wgsl"));
    assert_struct_span(&module, "Params", 16);
    assert_eq!(module.global_variables.iter().filter(|(_,v)| v.binding.is_some()).count(), 2);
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

#[test]
fn media_sample_exact_texels_match_four_read_reference() {
    // Simulated textureLoad results in linear straight RGBA, including colored
    // texels whose alpha is zero. The 3x3 source exercises odd-sized centers.
    let pixels: [[[f32; 4]; 3]; 3] = [
        [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]],
        [[0.0, 0.0, 1.0, 1.0], [0.0, 1.0, 0.0, 0.5], [1.0, 0.0, 0.0, 0.5]],
        [[1.0, 1.0, 0.0, 1.0], [0.0, 1.0, 1.0, 0.25], [1.0, 1.0, 1.0, 1.0]],
    ];
    let sample = |view: [f32; 2], position: [f32; 2], shortcut: bool| {
        let scale = (view[0] / 3.0).max(view[1] / 3.0);
        let bounded = [0, 1].map(|i| {
            (((position[i] + 0.5) - view[i] * 0.5) / scale + 1.5 - 0.5).clamp(0.0, 2.0)
        });
        let [x, y] = bounded.map(|p| p.floor() as usize);
        let [fx, fy] = bounded.map(f32::fract);
        let mut reads = 0;
        let mut load = |x: usize, y: usize| {
            reads += 1;
            pixels[y.min(2)][x.min(2)]
        };
        let a = load(x, y);
        let rgba = if shortcut && [fx, fy] == [0.0, 0.0] {
            a
        } else {
            let [b, c, d] = [load(x + 1, y), load(x, y + 1), load(x + 1, y + 1)];
            let mix = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
            std::array::from_fn(|i| mix(mix(a[i], b[i], fx), mix(c[i], d[i], fx), fy))
        };
        ([rgba[0] * rgba[3], rgba[1] * rgba[3], rgba[2] * rgba[3]], reads)
    };
    let tiny = 1.0 / 1_048_576.0;
    for (view, position, expected_rgb, expected_reads) in [
        ([3.0, 3.0], [0.0, 0.0], [0.0; 3], 1), // transparent red at its center
        ([3.0, 3.0], [1.0, 1.0], [0.0, 0.5, 0.0], 1),
        ([3.0, 3.0], [tiny, 0.0], [(1.0 - tiny) * tiny, tiny * tiny, 0.0], 4),
        ([6.0, 5.0], [5.0, 4.0], [1.0; 3], 1), // x clamps to the last texel, y lands exactly
        ([6.0, 4.0], [2.5, 1.5], [0.0, 0.5, 0.0], 1), // fractional raster position maps to a center
        ([6.0, 4.0], [0.0, 0.0], [0.1875, 0.0, 0.0625], 4), // x clamps, y remains fractional
        ([6.0, 4.0], [1.0, 0.0], [117.0, 52.0, 39.0].map(|v| v / 512.0), 4),
    ] {
        assert_eq!(sample(view, position, false), (expected_rgb, 4), "{view:?} {position:?}");
        assert_eq!(sample(view, position, true), (expected_rgb, expected_reads), "{view:?} {position:?}");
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
    assert!(module.functions.iter().any(|(_, f)| f.name.as_deref() == Some("media_sample_position")));
    let (_, raster) = module.global_variables.iter().find(|(_, v)| v.name.as_deref() == Some("raster_background")).unwrap();
    assert_eq!(raster.binding, Some(naga::ResourceBinding { group: 0, binding: 3 }));
    assert_struct_span(&module, "UiMaterial", size_of::<GpuUiMaterial>());
    assert_struct_span(&module, "UiLight", size_of::<GpuUiLight>());
    assert_struct_span(&module, "UiAppearance", size_of::<GpuUiAppearance>());
    assert_float_lane(&module, "UiAppearance", "extra", offset_of!(GpuUiAppearance, extra));
    assert_float_lane(&module, "Uniforms", "glass_optics", offset_of!(GpuUniforms, glass_optics));
    assert_struct_span(&module, "UiStyle", size_of::<GpuUiStyle>());
    // Optics appends the measured descriptors immediately after the shared header.
    let lens_bytes = size_of::<GpuUniforms>() + 256 * (48 + 4);
    assert_eq!(crate::renderer::LENS_UNIFORM_SIZE, lens_bytes);
    assert_struct_span(&module, "Uniforms", lens_bytes);
    assert_struct_span(&module, "ChatPatch", 48);
    let uniforms = module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some("Uniforms")).unwrap().1;
    let naga::TypeInner::Struct { members, .. } = &uniforms.inner else { unreachable!() };
    let poses = members.last().unwrap();
    assert_eq!(poses.name.as_deref(), Some("chat_poses"));
    assert_eq!(poses.offset as usize, size_of::<GpuUniforms>() + 256 * 48);
    let patches = &members[members.len() - 2];
    assert_eq!(patches.name.as_deref(), Some("chat_patches"));
    assert_eq!(patches.offset as usize, size_of::<GpuUniforms>());
    assert!(matches!(module.types[patches.ty].inner,
        naga::TypeInner::Array { stride: 48, size: naga::ArraySize::Constant(count), .. }
        if count.get() == 256));
    let lens_entry = module.entry_points.iter().find(|entry| entry.name == "lens_main").unwrap();
    assert_eq!(lens_entry.stage, naga::ShaderStage::Compute);
    assert!(!module.global_variables.iter().any(|(_, v)| v.name.as_deref() == Some("lamp_cache")));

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
    let frost = validate_shader("lens frost", include_str!("shaders/lens_frost.wgsl"));
    assert_struct_span(&frost, "FrostUniforms", size_of::<GpuUniforms>());
    assert_float_lane(&frost, "FrostUniforms", "glass_optics", offset_of!(GpuUniforms, glass_optics));
    assert_lens_input(&frost, 1);
    use naga::{ImageClass, ImageDimension, ScalarKind, StorageAccess, StorageFormat, TypeInner};
    let sampled = ImageClass::Sampled { kind: ScalarKind::Float, multi: false };
    let storage = ImageClass::Storage { format: StorageFormat::Rgba16Float, access: StorageAccess::STORE };
    for (shader, binding, arrayed, class) in [(&module, 3, false, sampled), (&module, 7, true, sampled), (&module, 8, false, sampled),
        (&module, 10, true, sampled), (&frost, 3, true, storage), (&frost, 4, false, sampled), (&frost, 5, true, sampled)] {
        let var = shader.global_variables.iter().find_map(|(_, var)| {
            var.binding.as_ref().filter(|b| b.group == 0 && b.binding == binding).map(|_| var)
        }).unwrap();
        assert_eq!(shader.types[var.ty].inner, TypeInner::Image { dim: ImageDimension::D2, arrayed, class }, "binding {binding}");
    }
}

pub(crate) fn assert_lens_input(module: &naga::Module, binding: u32) {
    use naga::{AddressSpace, Scalar, ScalarKind, TypeInner, VectorSize};
    let input = module.global_variables.iter().find_map(|(_, var)| {
        var.binding.as_ref().filter(|b| b.group == 0 && b.binding == binding).map(|_| var)
    }).unwrap();
    assert_eq!(input.space, AddressSpace::Uniform);
    let TypeInner::Struct { members, span } = &module.types[input.ty].inner else {
        panic!("lens input must be a struct");
    };
    assert_eq!(*span, 80);
    assert_eq!(members.len(), 5);
    for (member, (name, offset)) in members.iter().zip([("base", 0), ("crop", 16), ("topbar_crop", 32),
        ("foreground_crop", 48), ("composer_clip", 64)]) {
        assert_eq!(member.name.as_deref(), Some(name));
        assert_eq!(member.offset, offset);
        assert_eq!(module.types[member.ty].inner, TypeInner::Vector {
            size: VectorSize::Quad, scalar: Scalar { kind: if name == "composer_clip" { ScalarKind::Float } else { ScalarKind::Uint }, width: 4 },
        });
    }
}

#[test]
fn composer_crop_follows_only_visible_transmission_taps() {
    let shared = include_str!("shaders/lens_background.wgsl");
    let sharp = shared.split_once("fn lens_background_texel(").unwrap().1
        .split_once("fn lens_background(p:").unwrap().0;
    assert!(shared.contains("select(lens_source.crop, lens_source.topbar_crop, band == SOURCE_TOPBAR)"));
    assert!(shared.contains("if (band == SOURCE_FOREGROUND) { return lens_source.foreground_crop; }"));
    assert!(shared.contains("lens_source.crop.w + lens_source.topbar_crop.w"));
    assert!(shared.contains("return i32(countOneBits(mask & (band - 1u)))"));
    assert!(sharp.contains("all(q >= vec2i(0)) && all(q < vec2i(crop.zw))"));
    assert!(sharp.contains("return textureLoad(raster_background, p, 0).rgb;"));
    assert_eq!(sharp.matches("lens_background_texel(").count(), 4);
    assert!(sharp.contains("return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);"));
    let screen = include_str!("shaders/lens_screen.wgsl");
    assert!(screen.contains("fn screen_band("));
    assert!(screen.contains("hit.owner == 3003u && screen_inside_crop(pixel, lens_source.topbar_crop)"));
    assert!(screen.contains("guide.w += (lower_count + 5.0 * topbar_count + 25.0 * foreground_count) / 256.0"));
    assert!(screen.contains("key = round((COMPOSER_MIX - clamp(composer_weight"));
}


#[test]
fn transcript_scope_precedes_paint_ownership_and_clips_finite_light_paths() {
    let shared = include_str!("shaders/chat_geometry.wgsl");
    let composer = shared.split_once("fn chat_composer_clip(").unwrap().1.split_once("fn chat_composer_coverage(").unwrap().0;
    assert!(composer.contains("lens_source.base.x") && composer.contains("lens_registered(p, 0u)") &&
        composer.contains("lens_shape(p)"));
    let hit = include_str!("shaders/chat_hit.wgsl").split_once("fn chat_lens_hit(").unwrap().1.split_once("fn chat_sample_hit(").unwrap().0;
    assert!(hit.find("if (hidden) { continue; }").unwrap() < hit.find("hit.mask[group]").unwrap());
    assert!(hit.contains("let full = authored_full && scope_bits == 0u;") && hit.contains("chat_face(slab, shape, xy)"));
    assert!(shared.contains("lens_registered(p, 3u)") && shared.contains("CHAT_BODY_TRANSCRIPT_RAISED"));
    let direct = include_str!("shaders/lens_direct_visibility.wgsl");
    assert!(direct.contains("var clip = chat_scope(scope);") && direct.contains("if (!partial && kind == 2u"));
    assert!(direct.contains("direct_clear_scopes(lamp,gap,spill)"));
}

#[test]
fn replay_frost_seeds_and_samples_each_band_in_its_own_layer() {
    let frost = include_str!("shaders/lens_frost.wgsl");
    assert!(frost.contains("texture_storage_2d_array<rgba16float, write>"));
    assert!(frost.contains("override FROST_REPLAY_SOURCE: bool = false"));
    assert!(frost.contains("let use_atlas = FROST_REPLAY_SOURCE &&"));
    assert!(frost.contains("remaining &= remaining - 1u"));
    assert!(frost.contains("let band = remaining & (0u - remaining)"));
    assert!(frost.contains("lens_source.foreground_crop"));
    assert!(frost.contains("textureStore(out_scene, gid.xy, gid.z"));
    assert!(frost.contains("frost_input(low, gid.z)"));
    let shader = include_str!("shaders/lens_screen.wgsl");
    assert!(shader.contains("band != SOURCE_WALL && (mask & band) != 0u"));
    assert!(shader.contains("let layer = lens_band_layer(mask, band)"));
    assert!(shader.contains("screen_frost(composer_frost, layer"));
    let host = include_str!("renderer/transcript.rs");
    assert!(host.contains("FOREGROUND") && host.contains("count_ones()"));
    assert!(host.contains("checked_mul(u64::from(self.layers()))"));
}

#[test]
fn oneiron_topbar_omits_only_the_lower_straight_rear_wall_band() {
    let source = include_str!("shaders/lens_screen.wgsl");
    assert!(source.contains("hit.owner == 3003u && xy.y < hit.primitive.a.y"));
    assert!(source.contains("normal.y < 0.0 && abs(normal.x) < 1.0e-5"));
    assert!(source.contains("if (!lower_bar)"));
}


#[test]
fn oneiron_chamfer_is_an_opt_in_finite_octagonal_lens() {
    let geometry = include_str!("shaders/lens_geometry.wgsl");
    assert!(geometry.contains("p.data.w == 3000u && ui_style.appearances[0].extra.z == 1.0"));
    assert!(geometry.contains("(q.x + q.y + shape.corner) * inverseSqrt(2.0)"));
    assert!(geometry.contains("lens_side_gradient(abs(p), shape)"));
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
