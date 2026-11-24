//! Deterministic CPU-only reference scene and flat BVH for the experimental renderer.
use crate::gpu_types::{GpuBvhNode, GpuLight, GpuMaterial, GpuPrimitive, BVH_STACK, CAPSULE, ELLIPSE_GLASS, ROUNDED_BOX, SPHERE};
use crate::ramps::{RampTarget, SceneRamps};
use pion_ui::{color::srgb_to_linear, effects::{particle::{ParticleKind, ParticleMotion}, scene::LayerContent, tidal::TidalPreset}, ScalarRamp};

#[path = "glass_shape.rs"]
pub(crate) mod glass_shape;

pub const GLASS_REFLECTANCE_DEFAULT: f32 = 0.4;
pub const GLASS_REFLECTANCE_MIN: f32 = 0.0;
pub const GLASS_REFLECTANCE_MAX: f32 = 4.0;
pub const GLASS_ROUGHNESS_DEFAULT: f32 = 0.1;
pub const GLASS_ROUGHNESS_MIN: f32 = 0.0;
pub const GLASS_ROUGHNESS_MAX: f32 = 0.35;
pub const GLASS_FULL_THICKNESS: f32 = 0.15;
pub const GLASS_FRONT_Z: f32 = 0.295;
pub const GLASS_EDGE_WIDTH_DEFAULT: f32 = glass_shape::GLASS_EDGE_WIDTH;
pub const GLASS_EDGE_WIDTH_MIN: f32 = 0.004;
pub const GLASS_EDGE_WIDTH_MAX: f32 = 0.070;
const CURVE_RADIANCE: f32 = 64.0;
const DUST_RADIANCE: f32 = 16.0;
const SPARKLE_RADIANCE: f32 = 140.0;
const DEFOCUSED_RADIANCE: f32 = 8.0;

const GLASS_BASE_RGB: [f32; 3] = [0.94, 0.98, 1.0];
const GLASS_ABSORPTION_RGB: [f32; 3] = [0.24, 0.09, 0.04];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneParameters {
    pub curve_brightness: f32,
    pub curve_width: f32,
    pub curve_saturation: f32,
    pub particle_brightness: f32,
    pub particle_size: f32,
    pub particle_saturation: f32,
    pub motion_speed: f32,
}

impl Default for SceneParameters {
    fn default() -> Self {
        Self { curve_brightness: 1.0, curve_width: 1.0, curve_saturation: 1.0,
            particle_brightness: 1.0, particle_size: 1.0, particle_saturation: 1.0, motion_speed: 1.0 }
    }
}

pub struct Scene {
    pub primitives: Vec<GpuPrimitive>,
    /// CPU BVH used for validated bounds and stable refits.
    pub nodes: Vec<GpuBvhNode>,
    pub materials: Vec<GpuMaterial>,
    /// CPU emitter records linked to the reordered primitives.
    pub lights: Vec<GpuLight>,
    pub fog: Vec<crate::volume::FogDensity>,
    pub background: [f32; 4],
    rest_primitives: Vec<GpuPrimitive>,
    baseline_primitives: Vec<GpuPrimitive>,
    baseline_materials: Vec<GpuMaterial>,
    ui_materials: [usize; 4],
    particle_curves: std::collections::BTreeMap<u32, u32>,
    radius_ranges: [[f32; 2]; 2],
    pub parameters: SceneParameters,
    pub ramps: SceneRamps,
    #[cfg(test)]
    last_pose_displacement: f32,
    last_pose_affects_fog: bool,
    last_pose_affects_background: bool,
}

fn rgb(color: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| srgb_to_linear(((color >> shift) & 255) as f32 / 255.0))
}
fn material(color: [f32; 3], emission: f32) -> GpuMaterial {
    GpuMaterial { base: [color[0], color[1], color[2], 0.5],
        emission: [color[0]*emission, color[1]*emission, color[2]*emission, 0.0],
        optical: [0.0, 0.0, 1.5, 0.0], absorption: [0.0; 4] }
}
pub(crate) fn is_particle_object(id: u32) -> bool {
    (1000..2000).contains(&id) || (10000..20000).contains(&id)
}

fn particle_radiance(kind: ParticleKind) -> f32 {
    match kind {
        ParticleKind::Dust => DUST_RADIANCE,
        ParticleKind::Sparkle => SPARKLE_RADIANCE,
        ParticleKind::Defocused => DEFOCUSED_RADIANCE,
    }
}

fn point(x: f32, y: f32, z: f32) -> [f32; 3] { [(x-800.0)/1000.0, (500.0-y)/1000.0, z] }
fn sphere(pos: [f32; 3], radius: f32, material: u32, emitter: bool) -> GpuPrimitive {
    GpuPrimitive { a: [pos[0], pos[1], pos[2], radius], b: [0.0; 4], data: [SPHERE, material, emitter as u32, 0] }
}
fn bounds(p: &GpuPrimitive) -> ([f32; 3], [f32; 3]) {
    let mut lo = [0.0; 3]; let mut hi = [0.0; 3];
    for i in 0..3 {
        let (a, b, r) = match p.data[0] {
            SPHERE => (p.a[i], p.a[i], p.a[3]),
            CAPSULE => (p.a[i].min(p.b[i]), p.a[i].max(p.b[i]), p.a[3]),
            _ => (p.a[i], p.a[i], p.b[i]),
        };
        lo[i] = a-r; hi[i] = b+r;
    }
    (lo, hi)
}
fn empty_node() -> GpuBvhNode { GpuBvhNode { min: [0.0; 4], max: [0.0; 4], meta: [0; 4] } }

fn baseline_radius_ranges(primitives: &[GpuPrimitive]) -> [[f32; 2]; 2] {
    let mut ranges = [[f32::INFINITY, f32::NEG_INFINITY]; 2];
    for p in primitives {
        let group = match (p.data[0], p.data[3]) {
            (CAPSULE, 1..=999) => 0,
            (SPHERE, id) if is_particle_object(id) => 1,
            _ => continue,
        };
        ranges[group][0] = ranges[group][0].min(p.a[3]);
        ranges[group][1] = ranges[group][1].max(p.a[3]);
    }
    for range in &mut ranges {
        if !range[0].is_finite() { *range = [0.0, 1.0]; continue; }
        if range[1] - range[0] <= f32::EPSILON * range[1].abs().max(f32::MIN_POSITIVE) {
            let radius = range[0];
            *range = [0.25 * radius, 1.75 * radius];
        }
    }
    ranges
}

fn remap_radius(radius: f32, range: [f32; 2], ramp: &ScalarRamp) -> f32 {
    if *ramp == ScalarRamp::linear() { return radius; }
    let span = range[1] - range[0];
    let x = ((radius - range[0]) / span).clamp(0.0, 1.0);
    (range[0] + span * ramp.evaluate(x)).clamp(range[0], range[1])
}

// Explicit work stack: stable median partition and contiguous reordered leaves.
fn build_bvh(primitives: &mut [GpuPrimitive]) -> Vec<GpuBvhNode> {
    let mut nodes = vec![empty_node()];
    let mut work = vec![(0usize, 0usize, primitives.len())];
    while let Some((index, first, end)) = work.pop() {
        let mut lo = [f32::INFINITY; 3]; let mut hi = [f32::NEG_INFINITY; 3];
        let mut center_lo = lo; let mut center_hi = hi;
        for p in &primitives[first..end] {
            let (a, b) = bounds(p);
            for axis in 0..3 {
                lo[axis] = lo[axis].min(a[axis]); hi[axis] = hi[axis].max(b[axis]);
                let c = (a[axis]+b[axis])*0.5;
                center_lo[axis] = center_lo[axis].min(c); center_hi[axis] = center_hi[axis].max(c);
            }
        }
        nodes[index].min = [lo[0], lo[1], lo[2], 0.0];
        nodes[index].max = [hi[0], hi[1], hi[2], 0.0];
        if end-first <= 4 {
            nodes[index].meta = [0, 0, first as u32, (end-first) as u32];
        } else {
            let mut axis = 0;
            for i in 1..3 { if center_hi[i]-center_lo[i] > center_hi[axis]-center_lo[axis] { axis = i; } }
            primitives[first..end].sort_by(|a, b| {
                let (al, ah) = bounds(a); let (bl, bh) = bounds(b);
                (al[axis]+ah[axis]).total_cmp(&(bl[axis]+bh[axis]))
            });
            let mid = first+(end-first)/2;
            let left = nodes.len(); nodes.push(empty_node());
            let right = nodes.len(); nodes.push(empty_node());
            nodes[index].meta = [left as u32, right as u32, 0, 0];
            work.push((right, mid, end)); work.push((left, first, mid));
        }
    }
    nodes
}

impl Scene {
    pub fn reference(glass_enabled: bool) -> Self {
        let source = TidalPreset::default().build();
        let background_rgb = rgb(source.backdrop.color).map(|v| v * 0.35);
        let mut primitives = Vec::new(); let mut materials = Vec::new();
        let mut fog = Vec::new();
        // Collect tracks before particles so layer ordering has no effect on ownership.
        let curve_tracks: Vec<_> = source.layers.iter().filter_map(|layer| match &layer.content {
            LayerContent::Curves(curves) => Some(curves.curves.iter().enumerate()),
            _ => None,
        }).flatten().map(|(index, curve)| (&curve.track, index as u32 + 1)).collect();
        let mut particle_curves = std::collections::BTreeMap::new();
        for layer in &source.layers {
            match &layer.content {
                LayerContent::Curves(curves) => for (index, curve) in curves.curves.iter().enumerate() {
                    let color = rgb(source.appearances()[curve.appearance.index()].color);
                    let samples: Vec<_> = curve.samples(37.0).collect();
                    for step in 0..samples.len()-1 {
                        let a = samples[step]; let b = samples[step+1];
                        let energy = (a.energy+b.energy)*0.5 * curve.intensity;
                        let id = materials.len() as u32;
                        let mut mat = material(color, energy * CURVE_RADIANCE);
                        mat.emission[3] = (a.opacity + b.opacity) * 0.5;
                        materials.push(mat);
                        let z = -0.0008 + index as f32 * 0.00001;
                        let a = point(a.position.x, a.position.y, z);
                        let b = point(b.position.x, b.position.y, z);
                        primitives.push(GpuPrimitive { a: [a[0], a[1], a[2], (curve.width/2000.0).max(0.00025)],
                            b: [b[0], b[1], b[2], 1.0], data: [CAPSULE, id, 0, index as u32 + 1] });
                    }
                },
                LayerContent::Particles(particles) => for (ordinal, particle) in particles.particles.iter().enumerate() {
                    let sample = particle.sample(37.0);
                    let color = rgb(source.appearances()[particle.appearance.index()].color);
                    let id = materials.len() as u32;
                    let particle_material = material(color, particle_radiance(particle.kind)*sample.opacity);
                    let particle_id = if ordinal < 1000 { 1000 + ordinal as u32 } else { 10000 + (ordinal - 1000) as u32 };
                    if let ParticleMotion::AlongCurve { track, .. } = &particle.motion {
                        if let Some((_, curve_id)) = curve_tracks.iter().find(|(candidate, _)| std::sync::Arc::ptr_eq(candidate, track)) {
                            particle_curves.insert(particle_id, *curve_id);
                        }
                    }
                    let emitter = particle_material.emission[..3].iter().any(|value| *value > 0.0);
                    materials.push(particle_material);
                    let mut p = sphere(point(sample.position.x, sample.position.y, 0.015), (sample.radius/1000.0).max(0.00012), id, emitter);
                    p.data[3] = particle_id; primitives.push(p);
                },
                LayerContent::Fog(layer_fog) => for patch in &layer_fog.patches {
                    let (center, density) = patch.sample(37.0);
                    let radius = patch.radius / 1000.0;
                    fog.push(crate::volume::FogDensity {
                        // Keep the scattering layer close to the actual curve/particle emitters.
                        center: point(center.x, center.y, 0.02), radius: [radius, radius, 0.030], density,
                    });
                },
                LayerContent::Lights(_) => {},
            }
        }
        let first_ui_material = materials.len();
        {
            let mut glass = material(GLASS_BASE_RGB, 0.0);
            glass.base[3] = GLASS_ROUGHNESS_DEFAULT; glass.optical = [0.0, 1.0, 1.5, GLASS_REFLECTANCE_DEFAULT];
            glass.absorption = [GLASS_ABSORPTION_RGB[0], GLASS_ABSORPTION_RGB[1], GLASS_ABSORPTION_RGB[2], 0.0];
            for _ in 0..4 { materials.push(glass); }
        }
        let ui_materials = std::array::from_fn(|i| first_ui_material + i);
        if glass_enabled {
            primitives.push(GpuPrimitive { a: [0.30, 0.02, GLASS_FRONT_Z - GLASS_FULL_THICKNESS * 0.5, glass_shape::GLASS_CORNER_RADIUS], b: [0.16, 0.12, GLASS_FULL_THICKNESS * 0.5, GLASS_EDGE_WIDTH_DEFAULT], data: [ROUNDED_BOX, first_ui_material as u32, 0, 3000] });
        }
        let nodes = build_bvh(&mut primitives);
        let lights = primitives.iter().enumerate().filter(|(_, p)| p.data[2] == 1).map(|(index, p)| GpuLight {
            position_radius: p.a, emission: materials[p.data[1] as usize].emission, meta: [index as u32, 0, 0, 0],
        }).collect();
        let rest_primitives = primitives.clone();
        let baseline_primitives = primitives.clone();
        let baseline_materials = materials.clone();
        let radius_ranges = baseline_radius_ranges(&baseline_primitives);
        Self { primitives, nodes, materials, lights, fog, background: [background_rgb[0], background_rgb[1], background_rgb[2], 1.0], rest_primitives, baseline_primitives, baseline_materials, ui_materials, particle_curves, radius_ranges, parameters: SceneParameters::default(), ramps: SceneRamps::default(), #[cfg(test)] last_pose_displacement: 0.0, last_pose_affects_fog: false, last_pose_affects_background: false }
    }

    /// Applies global scene controls from immutable reference data, preserving the current pose.
    pub fn set_parameters(&mut self, mut params: SceneParameters) -> bool {
        if ![params.curve_brightness, params.curve_width, params.curve_saturation,
            params.particle_brightness, params.particle_size, params.particle_saturation,
            params.motion_speed].iter().all(|v| v.is_finite()) { return false; }
        params.curve_brightness = params.curve_brightness.clamp(0.0, 4.0);
        params.curve_width = params.curve_width.clamp(0.25, 4.0);
        params.curve_saturation = params.curve_saturation.clamp(0.0, 2.0);
        params.particle_brightness = params.particle_brightness.clamp(0.0, 6.0);
        params.particle_size = params.particle_size.clamp(0.25, 4.0);
        params.particle_saturation = params.particle_saturation.clamp(0.0, 2.0);
        params.motion_speed = params.motion_speed.clamp(0.0, 3.0);
        if params == self.parameters { return false; }
        self.parameters = params;
        self.apply_scene_controls();
        true
    }

    /// Applies valid distribution ramps from the immutable baseline, preserving pose and glass.
    pub fn set_ramps(&mut self, ramps: SceneRamps) -> bool {
        if !ramps.validate() || ramps == self.ramps { return false; }
        self.ramps = ramps;
        self.apply_scene_controls();
        true
    }

    fn apply_scene_controls(&mut self) {
        let params = self.parameters;
        for i in 0..self.primitives.len() {
            let baseline = self.baseline_primitives[i];
            let id = baseline.data[3];
            let (brightness, size, saturation) = match id {
                1..=999 if baseline.data[0] == CAPSULE => (
                    params.curve_brightness * RampTarget::CurveBrightness.sample(&self.ramps.curve_brightness, id),
                    params.curve_width * remap_radius(baseline.a[3], self.radius_ranges[0], &self.ramps.curve_width),
                    (params.curve_saturation * RampTarget::CurveSaturation.sample(&self.ramps.curve_saturation, id)).clamp(0.0, 2.0),
                ),
                id if is_particle_object(id) && baseline.data[0] == SPHERE => (
                    params.particle_brightness * RampTarget::ParticleBrightness.sample(&self.ramps.particle_brightness, id),
                    params.particle_size * remap_radius(baseline.a[3], self.radius_ranges[1], &self.ramps.particle_size),
                    (params.particle_saturation * RampTarget::ParticleSaturation.sample(&self.ramps.particle_saturation, id)).clamp(0.0, 2.0),
                ),
                _ => continue,
            };
            let source = self.baseline_materials[baseline.data[1] as usize];
            let mut result = source;
            if saturation != 1.0 {
                let luminance = source.base[0] * 0.2126 + source.base[1] * 0.7152 + source.base[2] * 0.0722;
                let channel = (0..3).max_by(|&a, &b| source.base[a].total_cmp(&source.base[b])).unwrap();
                let intensity = if source.base[channel] > 0.0 { source.emission[channel] / source.base[channel] } else { 0.0 };
                for c in 0..3 {
                    result.base[c] = (luminance + (source.base[c] - luminance) * saturation).clamp(0.0, 1.0);
                    result.emission[c] = result.base[c] * intensity;
                }
            }
            for c in 0..3 { result.emission[c] *= brightness; }
            self.materials[baseline.data[1] as usize] = result;
            let emitter = baseline.data[2] == 1 && result.emission[..3].iter().any(|v| *v > 0.0);
            self.primitives[i].a[3] = size;
            self.rest_primitives[i].a[3] = size;
            self.primitives[i].data[2] = emitter as u32;
            self.rest_primitives[i].data[2] = emitter as u32;
        }
        self.refit_bvh();
        self.lights = self.primitives.iter().enumerate().filter(|(_, p)| p.data[2] == 1).map(|(index, p)| GpuLight {
            position_radius: p.a, emission: self.materials[p.data[1] as usize].emission, meta: [index as u32, 0, 0, 0],
        }).collect();
    }

    /// Maps one UI surface onto the existing glass object. `edge_width` is the current
    /// F12 world-space setting; it is limited to the surface half extents.
    pub fn set_glass_surface(&mut self, surface: crate::glass_surface::GlassSurface, edge_width: f32) -> Result<bool, String> {
        let (center, half, corner) = surface.world_geometry().map_err(str::to_owned)?;
        if !edge_width.is_finite() { return Err("invalid glass edge width".into()); }
        let index = self.primitives.iter().position(|p| p.data[0] == ROUNDED_BOX && p.data[3] == 3000)
            .ok_or("glass object unavailable")?;
        if self.rest_primitives.get(index).is_none_or(|p| p.data[0] != ROUNDED_BOX || p.data[3] != 3000)
            || self.baseline_primitives.get(index).is_none_or(|p| p.data[0] != ROUNDED_BOX || p.data[3] != 3000) {
            return Err("glass object ownership mismatch".into());
        }
        let edge = edge_width.clamp(GLASS_EDGE_WIDTH_MIN, GLASS_EDGE_WIDTH_MAX)
            .min(half[0]).min(half[1]).min(GLASS_FULL_THICKNESS * 0.5);
        let mut changed = false;
        for p in [&mut self.primitives[index], &mut self.rest_primitives[index], &mut self.baseline_primitives[index]] {
            let a = [center[0], center[1], p.a[2], corner];
            let b = [half[0], half[1], p.b[2], edge];
            changed |= p.a != a || p.b != b;
            p.a = a;
            p.b = b;
        }
        if changed { self.refit_bvh(); }
        Ok(changed)
    }

    /// Adds, updates or removes the elliptical UI button using its own glass material.
    pub fn set_ui_glass(&mut self, surface: Option<crate::glass_surface::GlassSurface>, edge_width: f32) -> Result<bool, String> {
        self.set_extra_glass(surface, edge_width, 3001, ELLIPSE_GLASS)
    }

    /// Maps the sidebar to an independent rounded glass surface.
    pub fn set_sidebar_glass(&mut self, surface: Option<crate::glass_surface::GlassSurface>, edge_width: f32) -> Result<bool, String> {
        self.set_extra_glass(surface, edge_width, 3002, ROUNDED_BOX)
    }

    /// Maps the top bar to an independent rounded glass surface.
    pub fn set_topbar_glass(&mut self, surface: Option<crate::glass_surface::GlassSurface>, edge_width: f32) -> Result<bool, String> {
        self.set_extra_glass(surface, edge_width, 3003, ROUNDED_BOX)
    }

    fn set_extra_glass(&mut self, surface: Option<crate::glass_surface::GlassSurface>, edge_width: f32, id: u32, shape: u32) -> Result<bool, String> {
        if !edge_width.is_finite() { return Err("invalid glass edge width".into()); }
        let geometry = surface.map(|s| s.world_geometry().map_err(str::to_owned)).transpose()?;
        let main = self.primitives.iter().find(|p| p.data[0] == ROUNDED_BOX && p.data[3] == 3000).copied();
        if geometry.is_some() && main.is_none() { return Err("glass object unavailable".into()); }
        let index = self.primitives.iter().position(|p| p.data[3] == id);
        if let Some(i) = index {
            if self.primitives[i].data[0] != shape || self.rest_primitives.get(i).is_none_or(|p| p.data[3] != id || p.data[0] != shape)
                || self.baseline_primitives.get(i).is_none_or(|p| p.data[3] != id || p.data[0] != shape) {
                return Err("glass object ownership mismatch".into());
            }
        }
        if let Some((center, half, surface_corner)) = geometry {
            let corner = if shape == ELLIPSE_GLASS { half[0].min(half[1]) } else { surface_corner };
            let z = if shape == ELLIPSE_GLASS { GLASS_FRONT_Z + 0.03 + GLASS_FULL_THICKNESS * 0.5 } else { GLASS_FRONT_Z - GLASS_FULL_THICKNESS * 0.5 };
            let glass = GpuPrimitive {
                a: [center[0], center[1], z, corner],
                b: [half[0], half[1], GLASS_FULL_THICKNESS * 0.5,
                    edge_width.clamp(GLASS_EDGE_WIDTH_MIN, GLASS_EDGE_WIDTH_MAX).min(half[0]).min(half[1]).min(GLASS_FULL_THICKNESS * 0.5)],
                data: [shape, self.ui_materials[(id - 3000) as usize] as u32, 0, id],
            };
            if let Some(i) = index {
                let changed = [&self.primitives[i], &self.rest_primitives[i], &self.baseline_primitives[i]]
                    .iter().any(|p| p.a != glass.a || p.b != glass.b || p.data != glass.data);
                if changed {
                    self.primitives[i] = glass; self.rest_primitives[i] = glass; self.baseline_primitives[i] = glass;
                    self.refit_bvh();
                }
                return Ok(changed);
            }
            self.primitives.push(glass); self.rest_primitives.push(glass); self.baseline_primitives.push(glass);
        } else if let Some(i) = index {
            self.primitives.remove(i); self.rest_primitives.remove(i); self.baseline_primitives.remove(i);
        } else { return Ok(false); }
        self.rebuild_bvh_ordered();
        Ok(true)
    }

    // The BVH sorts by geometry. Carry original indices through its otherwise unused ID
    // field, then apply exactly the same permutation to both private snapshots.
    fn rebuild_bvh_ordered(&mut self) {
        let mut ordered = self.primitives.clone();
        for (i, p) in ordered.iter_mut().enumerate() { p.data[3] = i as u32; }
        self.nodes = build_bvh(&mut ordered);
        let indices: Vec<_> = ordered.iter().map(|p| p.data[3] as usize).collect();
        self.primitives = indices.iter().map(|&i| self.primitives[i]).collect();
        self.rest_primitives = indices.iter().map(|&i| self.rest_primitives[i]).collect();
        self.baseline_primitives = indices.iter().map(|&i| self.baseline_primitives[i]).collect();
        self.refit_bvh();
        self.lights = self.primitives.iter().enumerate().filter(|(_, p)| p.data[2] == 1).map(|(index, p)| GpuLight {
            position_radius: p.a, emission: self.materials[p.data[1] as usize].emission, meta: [index as u32, 0, 0, 0],
        }).collect();
    }

    /// Sets the actual front/side transition width while preserving the current pose.
    pub fn set_glass_edge_width(&mut self, value: f32) -> bool {
        if !value.is_finite() { return false; }
        let value = value.clamp(GLASS_EDGE_WIDTH_MIN, GLASS_EDGE_WIDTH_MAX);
        let mut changed = false;
        for ((p, rest), baseline) in self.primitives.iter_mut().zip(&mut self.rest_primitives).zip(&mut self.baseline_primitives) {
            let value = value.min(rest.b[0]).min(rest.b[1]).min(rest.b[2]);
            if matches!(rest.data[0], ROUNDED_BOX | ELLIPSE_GLASS) && matches!(rest.data[3], 3000 | 3001 | 3002 | 3003)
                && (p.b[3] != value || rest.b[3] != value || baseline.b[3] != value) {
                p.b[3] = value;
                rest.b[3] = value;
                baseline.b[3] = value;
                changed = true;
            }
        }
        if changed { self.refit_bvh(); }
        changed
    }

    /// Updates one UI surface and its dedicated material, including absent surfaces.
    pub fn set_ui_appearance(&mut self, id: u32, edge: f32, roughness: f32, strength: f32) -> Result<(bool, bool), String> {
        if !(3000..=3003).contains(&id) || !edge.is_finite() || !(GLASS_EDGE_WIDTH_MIN..=GLASS_EDGE_WIDTH_MAX).contains(&edge)
            || !roughness.is_finite() || !(GLASS_ROUGHNESS_MIN..=GLASS_ROUGHNESS_MAX).contains(&roughness)
            || !strength.is_finite() || !(GLASS_REFLECTANCE_MIN..=GLASS_REFLECTANCE_MAX).contains(&strength) {
            return Err("invalid UI glass appearance".into());
        }
        let slot = self.ui_materials[(id - 3000) as usize];
        if slot >= self.materials.len() { return Err("glass material unavailable".into()); }
        let index = self.primitives.iter().position(|p| p.data[3] == id);
        if let Some(i) = index {
            let p = &self.primitives[i];
            let same = |q: &GpuPrimitive| q.data == p.data && q.a[2..] == p.a[2..] && q.b == p.b;
            let shape = if id == 3001 { ELLIPSE_GLASS } else { ROUNDED_BOX };
            if p.data[0] != shape || p.data[1] as usize != slot
                || !self.rest_primitives.get(i).is_some_and(same) || !self.baseline_primitives.get(i).is_some_and(same) {
                return Err("glass object ownership mismatch".into());
            }
        }
        let mut geometry_changed = false;
        if let Some(i) = index {
            let half = self.rest_primitives[i].b;
            let value = edge.min(half[0]).min(half[1]).min(half[2]);
            for p in [&mut self.primitives[i], &mut self.rest_primitives[i], &mut self.baseline_primitives[i]] {
                geometry_changed |= p.b[3] != value;
                p.b[3] = value;
            }
            if geometry_changed { self.refit_bvh(); }
        }
        let material = &mut self.materials[slot];
        let material_changed = material.base[3] != roughness || material.optical[3] != strength;
        material.base[3] = roughness;
        material.optical[3] = strength;
        Ok((geometry_changed, material_changed))
    }

    /// Sets the glass material's artistic reflection strength.
    pub fn set_glass_reflectance(&mut self, value: f32) -> bool {
        if !value.is_finite() || !self.primitives.iter().any(|p| p.data[3] == 3000) { return false; }
        let value = value.clamp(GLASS_REFLECTANCE_MIN, GLASS_REFLECTANCE_MAX);
        let mut changed = false;
        for &slot in &self.ui_materials {
            if let Some(material) = self.materials.get_mut(slot) {
                if material.optical[3] != value {
                    material.optical[3] = value;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Sets the reflection roughness of the glass object's material.
    pub fn set_glass_roughness(&mut self, value: f32) -> bool {
        if !value.is_finite() || !self.primitives.iter().any(|p| p.data[3] == 3000) { return false; }
        let value = value.clamp(GLASS_ROUGHNESS_MIN, GLASS_ROUGHNESS_MAX);
        let mut changed = false;
        for &slot in &self.ui_materials {
            if let Some(material) = self.materials.get_mut(slot) {
                if material.base[3] != value {
                    material.base[3] = value;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Pose regression diagnostic; no longer needed for frame history.
    #[cfg(test)]
    fn last_pose_displacement(&self) -> f32 { self.last_pose_displacement }
    pub(crate) fn last_pose_affects_fog(&self) -> bool { self.last_pose_affects_fog }
    pub(crate) fn last_pose_affects_background(&self) -> bool { self.last_pose_affects_background }

    /// Applies world-space offsets to the fixed rest pose. Non-finite time leaves the pose intact;
    /// non-finite offset components are ignored, and finite components are limited to +/-4.
    pub fn set_pose(&mut self, seconds: f64, offsets: &std::collections::BTreeMap<u32, [f32; 2]>) -> bool {
        #[cfg(test)]
        { self.last_pose_displacement = 0.0; }
        self.last_pose_affects_fog = false;
        self.last_pose_affects_background = false;
        if !seconds.is_finite() { return false; }
        let mut changed = false;
        // BVH ordering may interleave segments; cache by real object and motion owner,
        // with a short fast path for adjacent segments. The caches belong to this pose only.
        let mut motions = std::collections::HashMap::<u32, [f32; 2]>::new();
        let mut transforms = std::collections::HashMap::<u32, [f32; 2]>::new();
        let mut previous: Option<(u32, [f32; 2])> = None;
        for (p, rest) in self.primitives.iter_mut().zip(&self.rest_primitives) {
            let id = rest.data[3];
            if (id == 3001 && rest.data[0] == ELLIPSE_GLASS) || (matches!(id, 3002 | 3003) && rest.data[0] == ROUNDED_BOX) { continue; }
            let delta = if let Some((_, delta)) = previous.filter(|(last, _)| *last == id) {
                delta
            } else {
                let delta = *transforms.entry(id).or_insert_with(|| {
                    let parent = self.particle_curves.get(&id).copied();
                    let motion_id = parent.unwrap_or(id);
                    let motion = if id == 3000 { [0.0, 0.0] } else {
                        *motions.entry(motion_id).or_insert_with(|| {
                            let phase = (motion_id as f64 * 0.61803398875) % std::f64::consts::TAU;
                            let period = 20.0 + (motion_id % 61) as f64;
                            let angle = (seconds % period) * std::f64::consts::TAU / period;
                            [(0.018 * ((angle + phase).sin() - phase.sin())) as f32,
                             (0.012 * ((angle + phase + 1.1).sin() - (phase + 1.1).sin())) as f32]
                        })
                    };
                    let offset = offsets.get(&id).copied().unwrap_or([0.0; 2]);
                    let parent_offset = parent.and_then(|owner| offsets.get(&owner)).copied().unwrap_or([0.0; 2]);
                    let clean = |value: f32| if value.is_finite() { value.clamp(-4.0, 4.0) } else { 0.0 };
                    [motion[0] + clean(offset[0]) + clean(parent_offset[0]),
                     motion[1] + clean(offset[1]) + clean(parent_offset[1])]
                });
                previous = Some((id, delta));
                delta
            };
            let mut next = *rest;
            for axis in 0..2 {
                let delta = delta[axis];
                next.a[axis] = rest.a[axis] + delta;
                if rest.data[0] == CAPSULE { next.b[axis] = rest.b[axis] + delta; }
            }
            if p.a != next.a || p.b != next.b {
                changed = true;
                self.last_pose_affects_background |= !(p.data[3] == 3000 && p.data[0] == ROUNDED_BOX);
                if matches!(p.data[0], SPHERE | CAPSULE) {
                    let emission = self.materials[p.data[1] as usize].emission;
                    self.last_pose_affects_fog |= emission[..3].iter().any(|v| *v > 0.0)
                        && (p.data[0] != CAPSULE || p.b[3] != 1.0 || emission[3] > 0.0);
                }
                #[cfg(test)]
                {
                    let displacement = (p.a[0] - next.a[0]).hypot(p.a[1] - next.a[1]);
                    self.last_pose_displacement = self.last_pose_displacement.max(displacement);
                }
            }
            *p = next;
        }
        if !changed { return false; }
        self.refit_bvh();
        for light in &mut self.lights { light.position_radius = self.primitives[light.meta[0] as usize].a; }
        true
    }

    /// Same measured butt plane as WGSL lens_join. Use it for picking, BVH
    /// bounds and optical cache keys; a panel in flight can overlap without mating.
    pub(crate) fn panels_mate(rail: &GpuPrimitive, bar: &GpuPrimitive) -> bool {
        let seam = rail.a[0] + rail.b[0];
        let left = bar.a[0] - bar.b[0];
        let eps = 4.0 * f32::EPSILON * (rail.a[0].abs() + rail.b[0] + bar.a[0].abs() + bar.b[0]).max(1.0);
        rail.a[3] == 0.0 && (left - seam).abs() <= eps
            && bar.a[1] + bar.b[1] <= rail.a[1] + rail.b[1] + eps
            && bar.a[1] - bar.b[1] >= rail.a[1] - rail.b[1] - eps
    }

    // Keep uploaded primitives measured and unjoined: enablement lives in
    // the optical style uniform. lens_join derives this same effective pair.
    fn joined_panels(&self) -> Option<[GpuPrimitive; 2]> {
        let rail = *self.primitives.iter().find(|p| p.data[3] == 3002)?;
        let mut bar = *self.primitives.iter().find(|p| p.data[3] == 3003)?;
        if !Self::panels_mate(&rail, &bar) { return None; }
        // Seat the secondary slab at the rail lip. Keep the rail fixed in Z:
        // translating it moves all wall and lamp reflections, even off this join.
        let lip = rail.a[2] + (rail.b[2] - rail.b[3]);
        bar.a[2] = bar.a[2].min(lip - bar.b[2] - 2.0e-7);
        Some([rail, bar])
    }

    fn panel_bounds(p: &GpuPrimitive, joined: Option<&[GpuPrimitive; 2]>) -> ([f32; 3], [f32; 3]) {
        let (mut lo, mut hi) = bounds(p);
        // The BVH also serves disabled/standalone rendering, so store the union.
        if let Some(pair) = joined.filter(|_| matches!(p.data[3], 3002 | 3003)) {
            let (mut a, b) = bounds(&pair[(p.data[3] - 3002) as usize]);
            if p.data[3] == 3003 { a[0] = pair[0].a[0] + pair[0].b[0]; }
            for axis in 0..3 { lo[axis] = lo[axis].min(a[axis]); hi[axis] = hi[axis].max(b[axis]); }
        }
        (lo, hi)
    }

    fn refit_bvh(&mut self) {
        let joined = self.joined_panels();
        // The builder always allocates both children after their parent.
        for index in (0..self.nodes.len()).rev() {
            let meta = self.nodes[index].meta;
            let mut lo = [f32::INFINITY; 3]; let mut hi = [f32::NEG_INFINITY; 3];
            if meta[3] > 0 {
                for p in &self.primitives[meta[2] as usize..(meta[2] + meta[3]) as usize] {
                    let (a, b) = Self::panel_bounds(p, joined.as_ref());
                    for axis in 0..3 { lo[axis] = lo[axis].min(a[axis]); hi[axis] = hi[axis].max(b[axis]); }
                }
            } else {
                for &child in &meta[..2] {
                    let node = &self.nodes[child as usize];
                    for axis in 0..3 { lo[axis] = lo[axis].min(node.min[axis]); hi[axis] = hi[axis].max(node.max[axis]); }
                }
            }
            self.nodes[index].min = [lo[0], lo[1], lo[2], 0.0];
            self.nodes[index].max = [hi[0], hi[1], hi[2], 0.0];
        }
    }

    pub fn contains_object(&self, id: u32) -> bool {
        id != 0 && self.primitives.iter().any(|p| p.data[3] == id)
    }

    pub fn object_label(&self, id: u32) -> String {
        if !self.contains_object(id) { return format!("Object {id}"); }
        match id {
            1..=999 => format!("Curve {id}"),
            id if is_particle_object(id) => format!("Particle {}", if id < 2000 { id - 1000 + 1 } else { id - 10000 + 1001 }),
            3000 => "Glass".to_owned(),
            _ => format!("Object {id}"),
        }
    }

    /// Orthographic world XY, with tolerance in world units. The frontmost projected
    /// surface wins; ties use distance from the actual silhouette and stable ID.
    pub fn pick(&self, world: [f32; 2], radius: f32) -> Option<u32> {
        self.pick_ui_filtered(world, radius, [true; 4])
    }

    /// Pick with independently enabled UI glass instances; other objects remain selectable.
    pub fn pick_ui_filtered(&self, world: [f32; 2], radius: f32, enabled: [bool; 4]) -> Option<u32> {
        if !world.iter().all(|v| v.is_finite()) || !radius.is_finite() || radius < 0.0 { return None; }
        let mut best: Option<(f32, f32, u32)> = None;
        let joined = if enabled[2] && enabled[3] { self.joined_panels() } else { None };
        for p in &self.primitives {
            if (3000..=3003).contains(&p.data[3]) && !enabled[(p.data[3] - 3000) as usize] { continue; }
            let p = joined.as_ref().filter(|_| matches!(p.data[3], 3002 | 3003))
                .map_or(p, |pair| &pair[(p.data[3] - 3002) as usize]);
            let (distance, front) = match p.data[0] {
                SPHERE | CAPSULE => {
                    if p.data[0] == CAPSULE && p.b[3] == 1.0
                        && self.materials.get(p.data[1] as usize).is_some_and(|m| m.emission[3] <= 0.0) { continue; }
                    let dx = p.b[0] - p.a[0]; let dy = p.b[1] - p.a[1];
                    let len2 = dx*dx + dy*dy;
                    let t = if p.data[0] == CAPSULE && len2 > 1.0e-20 {
                        (((world[0]-p.a[0])*dx + (world[1]-p.a[1])*dy)/len2).clamp(0.0, 1.0)
                    } else { 0.0 };
                    let x = world[0] - (p.a[0] + dx*t); let y = world[1] - (p.a[1] + dy*t);
                    let d = x.hypot(y); let r = p.a[3];
                    let z = p.a[2] + if p.data[0] == CAPSULE { (p.b[2]-p.a[2])*t } else { 0.0 };
                    let front = if p.data[0] == CAPSULE && p.b[3] == 1.0 { z }
                        else { z + (r*r - d.min(r).powi(2)).max(0.0).sqrt() };
                    ((d-r).max(0.0), front)
                },
                ELLIPSE_GLASS => {
                    let (distance, front) = glass_shape::ellipse_projected(
                        [world[0] - p.a[0], world[1] - p.a[1]],
                        [p.b[0], p.b[1], p.b[2]], p.b[3]);
                    (distance, p.a[2] + front)
                },
                ROUNDED_BOX => {
                    let cut = joined.as_ref().filter(|_| p.data[3] == 3003)
                        .map(|pair| (pair[0].a[0] + pair[0].b[0]) - p.a[0]);
                    let (distance, front) = glass_shape::projected_cut(
                        [world[0] - p.a[0], world[1] - p.a[1]],
                        [p.b[0], p.b[1], p.b[2]], p.a[3], p.b[3], cut);
                    (distance, p.a[2] + front)
                },
                _ => continue,
            };
            if distance > radius || !front.is_finite() || front >= 2.5 { continue; }
            let candidate = (front, distance, p.data[3]);
            let better = best.map_or(true, |old| {
                let actual = distance == 0.0; let old_actual = old.1 == 0.0;
                if actual != old_actual { actual }
                else if actual {
                    candidate.0 > old.0 || (candidate.0 == old.0 && candidate.2 < old.2)
                } else {
                    candidate.1 < old.1 || (candidate.1 == old.1 && (candidate.0 > old.0
                        || (candidate.0 == old.0 && candidate.2 < old.2)))
                }
            });
            if better { best = Some(candidate); }
        }
        best.map(|item| item.2)
    }

    /// Maximum depth of the validated CPU BVH, counting the root as one.
    #[cfg(test)]
    fn required_bvh_stack(&self) -> u32 {
        if self.nodes.is_empty() { return 0; }
        let mut max_depth = 0;
        let mut stack = vec![(0usize, 1u32)];
        while let Some((index, depth)) = stack.pop() {
            max_depth = max_depth.max(depth);
            let node = &self.nodes[index];
            if node.meta[3] == 0 {
                stack.push((node.meta[0] as usize, depth + 1));
                stack.push((node.meta[1] as usize, depth + 1));
            }
        }
        max_depth
    }

    pub fn validate(&self) -> Result<(), String> {
        let fail = |message: &str| Err(message.to_owned());
        if self.primitives.is_empty() || self.nodes.is_empty() { return fail("empty BVH"); }
        if !self.background.iter().all(|v| v.is_finite()) { return fail("invalid background"); }
        if !self.ramps.validate() { return fail("invalid scene ramps"); }
        if self.fog.iter().any(|f| !f.center.iter().all(|v| v.is_finite())
            || !f.radius.iter().all(|v| v.is_finite() && *v > 0.0)
            || !f.density.is_finite() || f.density < 0.0) { return fail("invalid fog density"); }
        let p = self.parameters;
        if !(0.0..=4.0).contains(&p.curve_brightness) || !(0.25..=4.0).contains(&p.curve_width)
            || !(0.0..=2.0).contains(&p.curve_saturation) || !(0.0..=6.0).contains(&p.particle_brightness)
            || !(0.25..=4.0).contains(&p.particle_size) || !(0.0..=2.0).contains(&p.particle_saturation)
            || !(0.0..=3.0).contains(&p.motion_speed) { return fail("invalid scene parameters"); }
        for (index, m) in self.materials.iter().enumerate() {
            let ui = self.ui_materials.contains(&index);
            let max = if ui { GLASS_REFLECTANCE_MAX } else { 1.0 };
            if !m.base.iter().chain(&m.emission).chain(&m.optical).chain(&m.absorption).all(|v| v.is_finite())
                || !(0.0..=max).contains(&m.optical[3])
                || (ui && !(GLASS_ROUGHNESS_MIN..=GLASS_ROUGHNESS_MAX).contains(&m.base[3])) { return fail("invalid material"); }
        }
        let baseline_emitters: std::collections::HashSet<_> = self.baseline_primitives.iter()
            .filter(|p| is_particle_object(p.data[3]) && p.data[0] == SPHERE && p.data[2] == 1)
            .map(|p| p.data[3]).collect();
        let particles: std::collections::HashSet<_> = self.primitives.iter()
            .filter(|p| p.data[0] == SPHERE && is_particle_object(p.data[3])).map(|p| p.data[3]).collect();
        let curves: std::collections::HashSet<_> = self.primitives.iter()
            .filter(|p| p.data[0] == CAPSULE && (1..=999).contains(&p.data[3])).map(|p| p.data[3]).collect();
        if self.particle_curves.iter().any(|(particle, curve)| !particles.contains(particle) || !curves.contains(curve)) {
            return fail("invalid particle curve ownership");
        }
        let mains: Vec<_> = self.primitives.iter().filter(|p| p.data[3] == 3000).collect();
        let ui: Vec<_> = self.primitives.iter().enumerate().filter(|(_, p)| p.data[3] == 3001).collect();
        let sidebar: Vec<_> = self.primitives.iter().enumerate().filter(|(_, p)| p.data[3] == 3002).collect();
        let topbar: Vec<_> = self.primitives.iter().enumerate().filter(|(_, p)| p.data[3] == 3003).collect();
        if self.ui_materials.iter().any(|&i| i >= self.materials.len())
            || self.primitives.iter().any(|p| {
                let index = p.data[1] as usize;
                if (3000..=3003).contains(&p.data[3]) { index != self.ui_materials[(p.data[3] - 3000) as usize] }
                else { self.ui_materials.contains(&index) }
            })
            || mains.len() > 1 || ui.len() > 1 || sidebar.len() > 1 || topbar.len() > 1 || mains.iter().any(|p| p.data[0] != ROUNDED_BOX) {
            return fail("invalid glass ownership");
        }
        if let Some((i, button)) = ui.first().copied() {
            let Some(main) = mains.first() else { return fail("glass object unavailable"); };
            let same = |p: &GpuPrimitive| p.a == button.a && p.b == button.b && p.data == button.data;
            if button.data[0] != ELLIPSE_GLASS || button.data[2] != 0
                || button.a[2] != GLASS_FRONT_Z + 0.03 + GLASS_FULL_THICKNESS * 0.5
                || button.b[2] != GLASS_FULL_THICKNESS * 0.5
                || main.a[2] + main.b[2] >= button.a[2] - button.b[2]
                || !self.rest_primitives.get(i).is_some_and(same)
                || !self.baseline_primitives.get(i).is_some_and(same) {
                return fail("invalid UI glass");
            }
        }
        for (i, panel) in sidebar.iter().chain(&topbar).copied() {
            if mains.is_empty() { return fail("glass object unavailable"); }
            let same = |p: &GpuPrimitive| p.a == panel.a && p.b == panel.b && p.data == panel.data;
            if panel.data[0] != ROUNDED_BOX || panel.data[2] != 0
                || panel.a[2] != GLASS_FRONT_Z - GLASS_FULL_THICKNESS * 0.5
                || panel.b[2] != GLASS_FULL_THICKNESS * 0.5
                || !self.rest_primitives.get(i).is_some_and(same)
                || !self.baseline_primitives.get(i).is_some_and(same) {
                return fail("invalid panel glass");
            }
        }
        let glass_back = self.primitives.iter()
            .filter(|p| p.data[0] == ROUNDED_BOX && p.data[3] == 3000)
            .map(|p| p.a[2] - p.b[2]).reduce(f32::min);
        let mut sheet_depths = std::collections::HashMap::new();
        for p in &self.primitives {
            if !p.a.iter().chain(&p.b).all(|v| v.is_finite()) || p.data[1] as usize >= self.materials.len()
                || p.data[2] > 1 || p.data[3] == 0 { return fail("invalid primitive"); }
            match p.data[0] {
                SPHERE if p.a[3] > 0.0 => {},
                CAPSULE if p.a[3] > 0.0 && (p.b[3] == 0.0 || p.b[3] == 1.0) => {
                    if p.b[3] == 1.0 && (p.a[2] != p.b[2] || p.data[2] != 0
                        || !(0.0..=1.0).contains(&self.materials[p.data[1] as usize].emission[3])) {
                        return fail("invalid curve sheet");
                    }
                    if p.b[3] == 1.0 {
                        if let Some(depth) = sheet_depths.insert(p.data[3], p.a[2]) {
                            if depth != p.a[2] { return fail("inconsistent curve sheet depth"); }
                        }
                    }
                },
                ROUNDED_BOX | ELLIPSE_GLASS if p.b[..3].iter().all(|v| *v > 0.0)
                    && p.a[3] >= 0.0 && p.a[3] <= p.b[0].min(p.b[1])
                    && p.b[3] >= 0.0 && p.b[3] <= p.b[0].min(p.b[1]).min(p.b[2])
                    && ((3000..=3003).contains(&p.data[3]) || p.b[3] <= p.a[3])
                    && (p.data[0] != ELLIPSE_GLASS || p.a[3] == p.b[0].min(p.b[1])) => {},
                _ => return fail("invalid shape"),
            }
            if p.data[2] == 1 && (p.data[0] != SPHERE || !self.materials[p.data[1] as usize].emission[..3].iter().any(|v| *v > 0.0)) { return fail("invalid emitter"); }
            if is_particle_object(p.data[3]) && p.data[0] == SPHERE {
                let baseline_emitter = baseline_emitters.contains(&p.data[3]);
                let emitting = self.materials[p.data[1] as usize].emission[..3].iter().any(|v| *v > 0.0);
                if (p.data[2] == 1) != (baseline_emitter && emitting) { return fail("emitter state mismatch"); }
            }
            let (lo, hi) = bounds(p);
            if !lo.iter().chain(&hi).all(|v| v.is_finite()) { return fail("invalid primitive bounds"); }
            if !(matches!(p.data[0], ROUNDED_BOX | ELLIPSE_GLASS) && matches!(p.data[3], 3000 | 3001 | 3002 | 3003))
                && glass_back.is_some_and(|back| hi[2] >= back) {
                return fail("hybrid background must be behind glass");
            }
        }
        let joined = self.joined_panels();
        let mut seen = vec![false; self.nodes.len()]; let mut covered = vec![false; self.primitives.len()];
        let mut stack = vec![(0usize, 1usize)];
        while let Some((index, depth)) = stack.pop() {
            if index >= self.nodes.len() || seen[index] { return fail("invalid node graph"); }
            if depth > BVH_STACK { return fail("BVH stack exceeded"); }
            seen[index] = true;
            let node = &self.nodes[index];
            if !node.min.iter().chain(&node.max).all(|v| v.is_finite()) || (0..3).any(|i| node.min[i] > node.max[i]) { return fail("invalid node bounds"); }
            let encloses = |lo: [f32; 3], hi: [f32; 3]| (0..3).all(|i| node.min[i] <= lo[i] && node.max[i] >= hi[i]);
            if node.meta[3] != 0 {
                let first = node.meta[2] as usize; let count = node.meta[3] as usize;
                let end = first.checked_add(count).ok_or("leaf range overflow")?;
                if count > 4 || end > self.primitives.len() || node.meta[0] != 0 || node.meta[1] != 0 { return fail("invalid leaf range"); }
                for i in first..end {
                    let (lo, hi) = Self::panel_bounds(&self.primitives[i], joined.as_ref());
                    if covered[i] || !encloses(lo, hi) { return fail("invalid leaf coverage"); }
                    covered[i] = true;
                }
            } else {
                if node.meta[2] != 0 { return fail("invalid internal node"); }
                for &child in &node.meta[..2] {
                    let child = child as usize;
                    if child >= self.nodes.len() { return fail("invalid child index"); }
                    let c = &self.nodes[child];
                    if !encloses([c.min[0], c.min[1], c.min[2]], [c.max[0], c.max[1], c.max[2]]) { return fail("child outside parent"); }
                    stack.push((child, depth+1));
                }
            }
        }
        if seen.iter().any(|v| !v) || covered.iter().any(|v| !v) { return fail("unreachable node or primitive"); }
        let mut light_seen = vec![false; self.primitives.len()];
        for light in &self.lights {
            let index = light.meta[0] as usize;
            if index >= self.primitives.len() || light_seen[index] { return fail("invalid light index"); }
            let p = &self.primitives[index];
            if p.data[0] != SPHERE || p.data[2] != 1 || light.position_radius != p.a
                || light.emission != self.materials[p.data[1] as usize].emission || light.meta[1..] != [0, 0, 0] { return fail("invalid light record"); }
            light_seen[index] = true;
        }
        if self.primitives.iter().enumerate().any(|(i,p)| (p.data[2] == 1) != light_seen[i]) { return fail("missing light"); }
        Ok(())
    }
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
