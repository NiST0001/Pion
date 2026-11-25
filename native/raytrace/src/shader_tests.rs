// SPDX-License-Identifier: MIT

#[test]
fn dot_matrix_is_a_compact_linear_background_pass() {
    let source = include_str!("shaders/dot_matrix.wgsl");
    let module = validate_shader("dot-matrix", source);
    assert_struct_span(&module, "Params", 32);
    assert_eq!(module.entry_points.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["vs", "fs"]);
    assert!(source.contains("let columns = 100.0"));
    assert!(source.contains("textureLoad(mask"));
    assert!(!source.contains("textureStore"));
    assert!(!source.contains("exp("));
    // Alpha and time feed radiance only; all cells share a fixed core support.
    assert!(source.contains("let cell_center = cell + vec2<f32>(0.5)"));
    assert!(source.contains("let local = position.xy / spacing - cell_center"));
    assert!(source.contains("let radius = 0.155"));
    // The unlit floor is 35x dimmer; fully covered text keeps its original 1.635 energy.
    assert!(source.contains("let energy = mix(0.001, 1.635, ink) * energy_field * p.brightness"));
    assert!(source.contains("-> f32 {\n    switch mode"));
    assert!(!source.contains("scatter"));
    assert!(!source.contains("offset"));
    assert!(!source.contains("var radius"));
    assert!(!source.contains("let soft"));
    assert!(source.contains("/ min(size.x, size.y)"));
    assert!(source.contains("vec2<f32>(cos(p.direction), sin(p.direction))"));
    assert!(source.contains("dot(pos, direction) * 3.5 - t * 0.19634954 * p.color_phase_enabled"));
    assert!(source.contains("let t = select(p.time, 0.0, p.mode == 5u)"));
    let renderer = include_str!("renderer.rs");
    assert!(renderer.contains("self.write_uniforms(image_background || dots_active"));
    assert!(renderer.contains("let procedural = !image_background && !dots_active"));
    assert!(renderer.contains("let frost_dirty = background_dirty || !self.frame.frost_valid"));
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
fn fog_prefix_transport_and_background_composition() {
    let prefix = include_str!("shaders/fog_prefix.wgsl");
    let background = include_str!("shaders/background.wgsl");
    assert!(prefix.contains("textureSampleLevel(field, field_sampler, vec3f(xy, z), 0.0)"));
    assert!(prefix.contains("let step_t = exp(-max(voxel.w, 0.0) * max(u.fog_min.w, 0.0) * ds)"));
    assert!(prefix.contains("light += trans * (1.0 - step_t)"));
    assert!(prefix.contains("trans *= step_t"));
    assert!(background.contains("alpha * (max(in.emission.xyz,vec3f(0.0))*f.w + f.xyz)"));
    let integrate = |density: f64, j: f64, n: u32| {
        let t = (-density*6.0/n as f64).exp();
        let (mut l, mut through) = (0.0, 1.0);
        for _ in 0..n { l += through*(1.0-t)*0.9*j; through *= t; }
        (l, through)
    };
    let whole = integrate(0.2, 3.0, 1);
    let split = integrate(0.2, 3.0, 24);
    assert!((whole.0-split.0).abs() < 1e-12 && (whole.1-split.1).abs() < 1e-12);
    assert_eq!(integrate(0.0, 3.0, 5), (0.0, 1.0));
    assert_eq!(integrate(0.2, 0.0, 5).0, 0.0);
    assert!((integrate(0.2, 1.0, 5).0+integrate(0.2, 2.0, 5).0-integrate(0.2, 3.0, 5).0).abs() < 1e-12);
}

#[test]
fn fog_flow_shader_and_density_contract() {
    let source = include_str!("shaders/fog_flow.wgsl");
    let module = validate_shader("fog-flow", source);
    let uniform = module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some("FlowUniform")).unwrap().1;
    assert!(matches!(uniform.inner, naga::TypeInner::Struct { span: 64, .. }));
    assert_eq!(module.entry_points.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["advect", "compose"]);
    let compose = source.split("fn compose(").nth(1).unwrap();
    assert!(compose.contains("textureLoad(source, vec3i(id), 0).rgb"));
    assert!(compose.contains("vec4f(light, fog)"));
    let advect = source.split("fn advect(").nth(1).unwrap().split("fn compose(").next().unwrap();
    assert!(advect.find("if (u.timing.z > 0.5)").unwrap() < advect.find("textureSampleLevel(density").unwrap());
    assert!(advect.contains("65504.0"));
}

fn validate_shader(name: &str, source: &str) -> naga::Module {
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|error| panic!("{name}: {}", error.emit_to_string(source)));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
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

#[test]
fn active_shaders_parse_and_validate() {
    use std::mem::size_of;
    use crate::{gpu_types::GpuUniforms, ui_material::{GpuUiLight, GpuUiMaterial}, ui_style::GpuUiStyle};

    let (lens, resolve) = crate::renderer::material_shader_sources();
    let module = validate_shader("lens", &lens);
    assert_struct_span(&module, "UiMaterial", size_of::<GpuUiMaterial>());
    assert_struct_span(&module, "UiLight", size_of::<GpuUiLight>());
    assert_struct_span(&module, "UiAppearance", 48);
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

    for (name, source) in [
        ("resolve", resolve.as_str()),
        ("raster background", include_str!("shaders/background.wgsl")),
        ("fog prefix", include_str!("shaders/fog_prefix.wgsl")),
    ] {
        let module = validate_shader(name, source);
        assert_struct_span(&module, "Uniforms", size_of::<GpuUniforms>());
        if name == "resolve" {
            assert_struct_span(&module, "UiStyle", size_of::<GpuUiStyle>());
            let mut bindings: Vec<_> = module.global_variables.iter().filter_map(|(_, var)| {
                var.binding.as_ref().map(|slot| (slot.group, slot.binding, var.name.as_deref().unwrap()))
            }).collect();
            bindings.sort_unstable();
            assert_eq!(bindings, [(0, 0, "u"), (0, 1, "hdr"), (0, 2, "guide"),
                (0, 3, "reflection"), (0, 15, "ui_material"), (0, 17, "ui_lights"), (0, 18, "ui_style")]);
        }
    }
    validate_shader("panel", include_str!("shaders/panel.wgsl"));
    validate_shader("lens frost", include_str!("shaders/lens_frost.wgsl"));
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
